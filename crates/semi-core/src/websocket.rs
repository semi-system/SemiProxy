//! Reads along with the messages of a WebSocket. It never changes anything, and what it does not understand still goes through.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use flate2::{Decompress, FlushDecompress, Status};
use rusqlite::{OptionalExtension, params};

use crate::filter::Cancel;
use crate::store::{Store, StoreError, connect_reader, url};

/// More of a single message is not kept.
pub const LARGEST: usize = 16 << 20;
/// New messages are put into the table together.
const EVERY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

impl FrameKind {
    fn of(number: u8) -> Option<FrameKind> {
        Some(match number {
            1 => FrameKind::Text,
            2 => FrameKind::Binary,
            8 => FrameKind::Close,
            9 => FrameKind::Ping,
            10 => FrameKind::Pong,
            _ => return None,
        })
    }

    fn number(self) -> u8 {
        match self {
            FrameKind::Text => 1,
            FrameKind::Binary => 2,
            FrameKind::Close => 8,
            FrameKind::Ping => 9,
            FrameKind::Pong => 10,
        }
    }
}

/// A whole message, not compressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsMessage {
    pub kind: FrameKind,
    pub data: Vec<u8>,
    /// All of it, also what is not kept.
    pub length: u64,
}

/// Whether both sides have agreed to compress, by what the server has answered. The two values tell whether every message of the
/// client and of the server is compressed for itself.
pub(crate) fn compression(extensions: &[u8]) -> Option<(bool, bool)> {
    let text = String::from_utf8_lossy(extensions).to_ascii_lowercase();
    let chosen = text.split(',').find(|extension| extension.split(';').next().is_some_and(|name| name.trim() == "permessage-deflate"))?;
    let has = |name: &str| chosen.split(';').any(|part| part.trim() == name);
    Some((has("client_no_context_takeover"), has("server_no_context_takeover")))
}

/// Puts together what one side sends.
pub struct Reader {
    /// What is not a whole head of a frame yet.
    waiting: Vec<u8>,
    frame: Option<Frame>,
    message: Option<Growing>,
    control: Option<Growing>,
    inflate: Option<Decompress>,
    /// Whether every message is compressed for itself.
    alone: bool,
    /// Something came that is no WebSocket.
    lost: bool,
}

struct Frame {
    fin: bool,
    control: bool,
    left: u64,
    mask: Option<[u8; 4]>,
    /// How much of the mask was used.
    at: usize,
}

struct Growing {
    kind: FrameKind,
    data: Vec<u8>,
    length: u64,
    compressed: bool,
}

impl Growing {
    fn add(&mut self, part: &[u8]) {
        self.length += part.len() as u64;
        let room = LARGEST.saturating_sub(self.data.len());
        self.data.extend_from_slice(&part[..part.len().min(room)]);
    }
}

impl Reader {
    /// `compressed` tells whether messages can be, and whether each is for itself.
    pub fn new(compressed: Option<bool>) -> Reader {
        Reader {
            waiting: Vec::new(),
            frame: None,
            message: None,
            control: None,
            inflate: compressed.map(|_| Decompress::new(false)),
            alone: compressed.unwrap_or(false),
            lost: false,
        }
    }

    /// The messages that end in these bytes.
    pub fn feed(&mut self, mut bytes: &[u8]) -> Vec<WsMessage> {
        let mut messages = Vec::new();
        while !self.lost && !(bytes.is_empty() && self.frame.is_none()) {
            let Some(frame) = &mut self.frame else {
                self.waiting.push(bytes[0]);
                bytes = &bytes[1..];
                self.begin();
                continue;
            };
            let size = usize::try_from(frame.left).unwrap_or(usize::MAX).min(bytes.len());
            if size == 0 && frame.left > 0 {
                break;
            }
            let (part, rest) = bytes.split_at(size);
            bytes = rest;
            frame.left -= size as u64;
            let mut part = part.to_vec();
            if let Some(mask) = frame.mask {
                for byte in &mut part {
                    *byte ^= mask[frame.at % 4];
                    frame.at += 1;
                }
            }
            let (ended, fin, control) = (frame.left == 0, frame.fin, frame.control);
            self.add(&part, control);
            if ended {
                self.frame = None;
                if fin {
                    messages.extend(self.finish(control));
                }
            }
        }
        messages
    }

    /// Reads the head of a frame, once all of it is there.
    fn begin(&mut self) {
        let head = &self.waiting;
        let Some(&[first, second]) = head.first_chunk::<2>() else { return };
        let more = match second & 0x7f {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        let masked = second & 0x80 != 0;
        if head.len() < 2 + more + if masked { 4 } else { 0 } {
            return;
        }
        let left = match more {
            0 => u64::from(second & 0x7f),
            _ => head[2..2 + more].iter().fold(0, |value, byte| value << 8 | u64::from(*byte)),
        };
        let mask = head.get(2 + more..).and_then(|rest| rest.first_chunk::<4>()).copied().filter(|_| masked);
        let (fin, compressed, number) = (first & 0x80 != 0, first & 0x40 != 0, first & 0x0f);
        self.waiting.clear();
        let control = number >= 8;
        // Bits that nobody has agreed on, or a message in another one.
        let strange = first & 0x30 != 0
            || (compressed && self.inflate.is_none())
            || (number == 0) != self.message.is_some() && !control
            || (control && !fin);
        let kind = FrameKind::of(number);
        if strange || (number != 0 && kind.is_none()) {
            self.lost = true;
            return;
        }
        if let Some(kind) = kind {
            let growing = Some(Growing { kind, data: Vec::new(), length: 0, compressed });
            if control { self.control = growing } else { self.message = growing }
        }
        self.frame = Some(Frame { fin, control, left, mask, at: 0 });
    }

    fn add(&mut self, part: &[u8], control: bool) {
        let Some(message) = (if control { &mut self.control } else { &mut self.message }) else { return };
        match &mut self.inflate {
            Some(inflate) if message.compressed => self.lost |= !unpack(inflate, part, message),
            _ => message.add(part),
        }
    }

    fn finish(&mut self, control: bool) -> Option<WsMessage> {
        let mut message = if control { self.control.take() } else { self.message.take() }?;
        if let Some(inflate) = &mut self.inflate
            && message.compressed
        {
            // The sender leaves these away.
            self.lost |= !unpack(inflate, &[0, 0, 0xff, 0xff], &mut message);
            if self.alone {
                inflate.reset(false);
            }
        }
        Some(WsMessage { kind: message.kind, data: message.data, length: message.length })
    }
}

/// Tells whether it worked.
fn unpack(inflate: &mut Decompress, mut part: &[u8], message: &mut Growing) -> bool {
    loop {
        let mut out = Vec::with_capacity(64 * 1024);
        let before = inflate.total_in();
        let Ok(status) = inflate.decompress_vec(part, &mut out, FlushDecompress::Sync) else { return false };
        let used = usize::try_from(inflate.total_in() - before).unwrap_or(part.len());
        part = &part[used..];
        message.add(&out);
        if status == Status::StreamEnd {
            // Such a block ends the stream, but the next message goes on as if it had not.
            inflate.reset(false);
        }
        if part.is_empty() && out.len() < out.capacity() {
            return true;
        }
        if used == 0 && out.is_empty() {
            return part.is_empty();
        }
    }
}

/// A message as the table shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsRow {
    pub id: u64,
    pub exchange: u64,
    pub url: String,
    /// Whether the client has sent it.
    pub outgoing: bool,
    pub kind: FrameKind,
    pub length: u64,
    pub time_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WsFilter {
    /// Words that all have to be in the message or in its address. Upper and lower case are the same.
    pub text: String,
    pub in_scope: bool,
}

/// What has to be in the file for a message.
pub(crate) struct Frames {
    pub exchange: u64,
    pub outgoing: bool,
    pub time_ms: i64,
    pub messages: Vec<WsMessage>,
}

pub(crate) fn write(connection: &rusqlite::Connection, frames: Frames) -> Result<(), StoreError> {
    let mut statement = connection
        .prepare_cached("INSERT INTO ws_message(exchange, outgoing, kind, time_ms, length, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    for message in frames.messages {
        statement.execute(params![
            frames.exchange.cast_signed(),
            frames.outgoing,
            message.kind.number(),
            frames.time_ms,
            message.length.cast_signed(),
            message.data
        ])?;
    }
    Ok(())
}

pub(crate) fn rows(store: &Store, ids: &[u64]) -> Result<Vec<WsRow>, StoreError> {
    store.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT m.id, m.exchange, e.tls, e.host, e.port, e.target, m.outgoing, m.kind, m.length, m.time_ms
             FROM ws_message m JOIN exchange e ON e.id = m.exchange WHERE m.id = ?1",
        )?;
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            let row = statement.query_row([id.cast_signed()], |row| {
                Ok(WsRow {
                    id: row.get::<_, i64>(0)?.cast_unsigned(),
                    exchange: row.get::<_, i64>(1)?.cast_unsigned(),
                    url: url(row.get(2)?, row.get_ref(3)?.as_str()?, row.get(4)?, row.get_ref(5)?.as_str()?),
                    outgoing: row.get(6)?,
                    kind: FrameKind::of(row.get(7)?).unwrap_or(FrameKind::Binary),
                    length: row.get::<_, i64>(8)?.cast_unsigned(),
                    time_ms: row.get(9)?,
                })
            });
            rows.extend(row.optional()?);
        }
        Ok(rows)
    })
}

/// The newest ones before `before` that the filter lets through, the newest first.
pub(crate) fn search(store: &Store, filter: &WsFilter, exchange: Option<u64>, before: u64, count: usize) -> Result<Vec<u64>, StoreError> {
    let words: Vec<_> = filter.text.split_whitespace().map(str::to_lowercase).collect();
    let scope = filter.in_scope.then(|| store.scope());
    store.read(|connection| {
        let mut statement = connection.prepare(
            "SELECT m.id, e.tls, e.host, e.port, e.target, m.data FROM ws_message m JOIN exchange e ON e.id = m.exchange
             WHERE m.id < ?1 AND (?2 IS NULL OR m.exchange = ?2) ORDER BY m.id DESC",
        )?;
        let before = i64::try_from(before).unwrap_or(i64::MAX);
        let mut rows = statement.query(params![before, exchange.map(u64::cast_signed)])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            if found.len() == count {
                break;
            }
            let text = |at: usize| -> rusqlite::Result<&str> { Ok(row.get_ref(at)?.as_str()?) };
            let address = url(row.get(1)?, text(2)?, row.get(3)?, text(4)?);
            if scope.as_ref().is_some_and(|scope| !scope.contains(&address)) {
                continue;
            }
            let said = String::from_utf8_lossy(row.get_ref(5)?.as_bytes().map_err(rusqlite::Error::from)?).to_lowercase();
            let address = address.to_lowercase();
            if words.iter().all(|word| said.contains(word.as_str()) || address.contains(word.as_str())) {
                found.push(row.get::<_, i64>(0)?.cast_unsigned());
            }
        }
        Ok(found)
    })
}

/// What was said, and whether it is all of it.
pub(crate) fn content(store: &Store, id: u64) -> Result<Option<(Vec<u8>, bool)>, StoreError> {
    store.read(|connection| {
        let sql = "SELECT data, length FROM ws_message WHERE id = ?1";
        let found = connection.query_row(sql, [id.cast_signed()], |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, i64>(1)?)));
        Ok(found.optional()?.map(|(data, length)| {
            let whole = data.len() as u64 == length.cast_unsigned();
            (data, whole)
        }))
    })
}

pub(crate) enum WsWork {
    /// There are more in this project.
    More(u64),
    Project(u64, Arc<Store>),
    Filter(WsFilter, Cancel),
    Stop,
}

/// Keeps the numbers of the messages that are shown, on a thread of its own.
pub(crate) struct Keeper {
    pub shown: Arc<Mutex<Vec<u64>>>,
    pub project: u64,
    pub store: Arc<Store>,
    pub changed: Box<dyn Fn(u64) + Send>,
}

impl Keeper {
    pub fn run(mut self, queue: &Receiver<WsWork>) {
        let mut filter = WsFilter::default();
        let mut cancel = Cancel::default();
        let mut last = 0;
        let mut anew = true;
        let mut due = Some(Instant::now());
        loop {
            let work = match due {
                Some(at) => queue.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => queue.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match work {
                Ok(WsWork::More(project)) => {
                    if project == self.project {
                        due.get_or_insert(Instant::now() + EVERY);
                    }
                }
                Ok(WsWork::Project(project, store)) => {
                    (self.project, self.store) = (project, store);
                    anew = true;
                    due = Some(Instant::now());
                }
                Ok(WsWork::Filter(wanted, search)) => {
                    (filter, cancel) = (wanted, search);
                    anew = true;
                    due = Some(Instant::now());
                }
                Ok(WsWork::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    due = None;
                    if anew {
                        last = 0;
                    }
                    let Ok(found) = self.look(&filter, &mut last, &cancel) else { continue };
                    if cancel.is_cancelled() {
                        continue; // Another filter is waiting already, and this is only a part.
                    }
                    let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
                    let fresh = std::mem::take(&mut anew);
                    if fresh {
                        shown.clear();
                    } else if found.is_empty() {
                        continue;
                    }
                    shown.extend(found);
                    let count = shown.len() as u64;
                    drop(shown);
                    (self.changed)(count);
                }
            }
        }
    }

    /// Those after `last` that the filter lets through.
    fn look(&self, filter: &WsFilter, last: &mut u64, cancel: &Cancel) -> Result<Vec<u64>, StoreError> {
        let words: Vec<_> = filter.text.split_whitespace().map(str::to_lowercase).collect();
        let scope = filter.in_scope.then(|| self.store.scope());
        let connection = connect_reader(&self.store.path())?;
        // Reading what was said takes most of the time.
        let data = if words.is_empty() { "''" } else { "m.data" };
        let mut statement = connection.prepare(&format!(
            "SELECT m.id, e.tls, e.host, e.port, e.target, {data} FROM ws_message m JOIN exchange e ON e.id = m.exchange
             WHERE m.id > ?1 ORDER BY m.id"
        ))?;
        let mut rows = statement.query([last.cast_signed()])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            if cancel.is_cancelled() {
                break;
            }
            *last = row.get::<_, i64>(0)?.cast_unsigned();
            if !words.is_empty() || scope.is_some() {
                let text = |at: usize| -> rusqlite::Result<&str> { Ok(row.get_ref(at)?.as_str()?) };
                let address = url(row.get(1)?, text(2)?, row.get(3)?, text(4)?);
                if scope.as_ref().is_some_and(|scope| !scope.contains(&address)) {
                    continue;
                }
                if !words.is_empty() {
                    let said = String::from_utf8_lossy(row.get_ref(5)?.as_bytes().map_err(rusqlite::Error::from)?).to_lowercase();
                    let address = address.to_lowercase();
                    if !words.iter().all(|word| said.contains(word.as_str()) || address.contains(word.as_str())) {
                        continue;
                    }
                }
            }
            found.push(*last);
        }
        Ok(found)
    }
}
