//! Requests and their responses, one after the other on the same connection.

use std::future::poll_fn;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use semi_http::{
    BodyError, BodyReader, Framing, Head, decode_body, fit_length, message_parts, parse_head, remove_header, request_framing,
    response_framing,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional, split};
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::connect::{Place, Server, Shared, connect};
use super::intercept::{Held, Interceptor, LARGEST, Question, Verdict};
use super::upstream::Forward;
use super::{Connection, Context, tunnel};
use crate::http2::{END, in_chunks};
use crate::store::{Finish, Side, Start, State, Store, kind_of};
use crate::tls::Offer;
use crate::websocket::{self, Frames, Reader};

/// How long a client may take to say what it wants.
const HEAD_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a client that has closed its side is still taken to be there, while nothing comes for it.
const AFTER_GOODBYE: Duration = Duration::from_secs(10);
/// What a client may send ahead while its last request is still being answered.
const MAX_AHEAD: usize = 64 * 1024;

/// How long to wait for all of a message that should be held.
const GATHER_WITHIN: Duration = Duration::from_secs(10);

const CLIENT_LEFT: &str = "The client closed the connection before the end";
const SERVER_LEFT: &str = "The server closed the connection before the end";
const NOT_HTTP: &str = "The server did not answer with HTTP/1.1";

/// How a client has come here.
pub(crate) enum Via {
    /// It knows that this is a proxy, and names the server in every request.
    Proxy,
    /// It believes to talk to this server.
    Tunnel(Place),
    /// The same, and this is one of its streams of HTTP/2.
    Stream(Arc<Shared>, Place),
}

/// Why an exchange did not come to its end.
enum Trouble {
    ClientLeft,
    /// `silent` if it had not said anything.
    ServerLeft {
        silent: bool,
    },
    NotHttp,
    /// Another proxy on the way does not let us through.
    Upstream,
    /// Somebody did not want the client to have the response.
    Dropped,
}

/// What goes to the server.
struct Outgoing {
    head: Head,
    /// The head as bytes, which differ from `head` if they were changed into something that is no head.
    raw: Vec<u8>,
    body: Body,
}

impl Outgoing {
    fn replace_head(&mut self, raw: Vec<u8>) {
        if let Ok(Some(head)) = parse_head(&raw) {
            self.head = head;
        }
        self.raw = raw;
    }
}

enum Body {
    /// It still has to be read from the client.
    Coming(Framing),
    /// It was read, changed and recorded already.
    Ready(Vec<u8>),
}

struct Answer {
    /// Whether both sides are ready for another request.
    keep: bool,
    /// If it is something else than HTTP from now on, how the server has said so.
    upgraded: Option<Head>,
    /// What was wrong with it, although all of it was passed on.
    fault: Option<String>,
}

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_millis()).unwrap_or(i64::MAX)
}

/// An exchange in the store. However it ends, the store gets to know.
pub(crate) struct Record {
    store: Arc<Store>,
    id: u64,
    begun: Instant,
    finish: Finish,
    ended: bool,
    /// What the user should know, although all went well.
    notes: Mutex<Vec<String>>,
}

impl Record {
    pub(crate) async fn begin(store: &Arc<Store>, place: &Place, head: &Head) -> Record {
        let (method, target, _) = head.request().unwrap_or_default();
        let start = Start {
            host: place.host.clone(),
            port: place.port,
            tls: place.tls,
            method: String::from_utf8_lossy(method).into_owned(),
            target: String::from_utf8_lossy(target).into_owned(),
            head: head.raw().to_vec(),
            started_ms: now_ms(),
        };
        let finish = Finish {
            state: State::Aborted,
            error: Some("SemiProxy stopped before the end".into()),
            ip: String::new(),
            tls_version: String::new(),
            verify_error: None,
            duration_ms: 0,
        };
        Record { store: store.clone(), id: store.begin(start).await, begun: Instant::now(), finish, ended: false, notes: Mutex::default() }
    }

    fn note(&self, text: String) {
        self.notes.lock().unwrap_or_else(PoisonError::into_inner).push(text);
    }

    fn notes(&self) -> Option<String> {
        let notes = self.notes.lock().unwrap_or_else(PoisonError::into_inner);
        (!notes.is_empty()).then(|| notes.join(". "))
    }

    fn found(&mut self, server: &Server) {
        self.finish.ip.clone_from(&server.ip);
        if let Some(tls) = &server.tls {
            self.finish.tls_version.clone_from(&tls.version);
            self.finish.verify_error.clone_from(&tls.verify_error);
        }
    }

    pub(crate) async fn end(mut self, state: State, error: Option<String>) {
        self.finish.state = state;
        self.finish.error = error;
        let finish = self.finished();
        self.store.finish(self.id, finish).await;
    }

    /// Hands on everything in both directions, and keeps what is said on a WebSocket.
    async fn listen(&self, head: &Head, client: &mut Connection, server: &mut Connection) {
        let compressed = head.header("Sec-WebSocket-Extensions").and_then(websocket::compression);
        let ahead = std::mem::take(&mut client.buffer);
        let behind = std::mem::take(&mut server.buffer);
        let (client_read, client_write) = split(&mut client.stream);
        let (server_read, server_write) = split(&mut server.stream);
        // When one side is lost there is nobody left to talk to, but one that has only finished may still listen.
        let _ = tokio::try_join!(
            self.one_way(client_read, server_write, ahead, Reader::new(compressed.map(|(client, _)| client)), true),
            self.one_way(server_read, client_write, behind, Reader::new(compressed.map(|(_, server)| server)), false),
        );
    }

    async fn one_way(
        &self,
        mut from: impl AsyncRead + Unpin,
        mut to: impl AsyncWrite + Unpin,
        mut buffer: Vec<u8>,
        mut reader: Reader,
        outgoing: bool,
    ) -> std::io::Result<()> {
        loop {
            if !buffer.is_empty() {
                to.write_all(&buffer).await?;
                to.flush().await?;
                let messages = reader.feed(&buffer);
                if !messages.is_empty() {
                    self.store.frames(Frames { exchange: self.id, outgoing, time_ms: now_ms(), messages }).await;
                }
                buffer.clear();
            }
            buffer.reserve(64 * 1024);
            if from.read_buf(&mut buffer).await? == 0 {
                return to.shutdown().await;
            }
        }
    }

    fn finished(&mut self) -> Finish {
        self.ended = true;
        self.finish.duration_ms = u32::try_from(self.begun.elapsed().as_millis()).unwrap_or(u32::MAX);
        self.finish.clone()
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        if !self.ended {
            let finish = self.finished();
            self.store.finish_now(self.id, finish);
        }
    }
}

/// Answers a client until one of the two has enough.
///
/// `first` is the server for its first request, if somebody has connected it already.
pub(crate) async fn serve(context: Arc<Context>, mut client: Connection, via: Via, first: Option<Server>) {
    // The last server stays connected, as most requests go to the one before.
    let mut last = first;
    loop {
        let head = match timeout(HEAD_TIMEOUT, read_head(&mut client.stream, &mut client.buffer)).await {
            Ok(Ok(Some(head))) if head.request().is_some() => head,
            Ok(Ok(Some(_)) | Err(HeadTrouble::NotHttp)) => {
                return refuse(client, "400 Bad Request", "This is not an HTTP request", "").await;
            }
            // It is gone, or has nothing to say.
            Ok(Ok(None) | Err(HeadTrouble::Left)) | Err(_) => return close(client).await,
        };
        let (method, target, _) = head.request().unwrap_or_default();
        if method == b"CONNECT" && matches!(via, Via::Proxy) {
            return tunnel::open(context, client, head).await;
        }
        let (place, head) = match &via {
            Via::Tunnel(place) | Via::Stream(_, place) => (place.clone(), head),
            Via::Proxy => match parse_target(target) {
                Some((place, path)) => {
                    // These are for the proxy, and one of them has a password.
                    let head = head.with_target(&path).without_header("Proxy-Connection").without_header("Proxy-Authorization");
                    (place, head)
                }
                None => {
                    let text = "SemiProxy is a proxy: a browser has to be told to send its requests through it.";
                    return refuse(client, "400 Bad Request", "This is not a request for a proxy", text).await;
                }
            },
        };

        let mut record = Record::begin(&context.store, &place, &head).await;
        let framing = match request_framing(&head) {
            // What the headers say about it does not matter there.
            _ if client.http2.is_some() => {
                let empty = client.buffer.starts_with(END);
                if empty {
                    client.buffer.drain(..END.len());
                }
                if empty { Framing::Empty } else { Framing::Chunked }
            }
            Ok(framing) => framing,
            Err(_) => {
                let text = "Nobody could tell where this request ends";
                record.end(State::Failed, Some(text.into())).await;
                return refuse(client, "400 Bad Request", text, "").await;
            }
        };

        let mut outgoing = Outgoing { raw: head.raw().to_vec(), head, body: Body::Coming(framing) };
        let url = place.url(outgoing.head.request().map_or(&b"/"[..], |(_, target, _)| target));
        let mut hold_response = false;
        match prepare_request(&context, &mut client, &record, &url, &mut outgoing, framing).await {
            Prepared::Ready { hold_response: wanted } => hold_response |= wanted,
            Prepared::Left => return record.end(State::Aborted, Some(CLIENT_LEFT.into())).await,
            Prepared::Dropped => {
                let text = "The request was dropped";
                record.end(State::Aborted, Some(text.into())).await;
                return refuse(client, "502 Bad Gateway", text, "It was held in Intercept, and somebody dropped it there.").await;
            }
        }
        let gate = Gate { interceptor: &context.interceptor, url: &url, forced: hold_response };

        let mut reused = true;
        let result = loop {
            // Something else than HTTP cannot go through a proxy that reads every request.
            let tunnel = outgoing.head.header("Upgrade").is_some();
            let mut waiting =
                last.take().filter(|server| reused && server.place == place && !(tunnel && server.connection.forward.is_some()));
            if let Some(server) = &mut waiting
                && !is_waiting(&mut server.connection).await
            {
                waiting = None;
            }
            let mut server = match (waiting, &via) {
                (Some(server), _) => server,
                (None, Via::Stream(shared, _)) => match shared.server(&context.route()).await {
                    Ok((server, was_there)) => {
                        // Once is enough: what is refused again will be refused the next time as well.
                        reused &= was_there;
                        server
                    }
                    Err(reason) => break Err((State::Failed, reason)),
                },
                (None, _) => {
                    reused = false;
                    match connect(&place, None, Offer::Http1, &context.route(), tunnel).await {
                        Ok(server) => server,
                        Err(reason) => break Err((State::Failed, reason)),
                    }
                }
            };
            record.found(&server);
            match relay(&mut client, &mut server.connection, &record, &outgoing, &gate).await {
                Ok(answer) => break Ok((answer, server)),
                // It has closed just now, and probably has not seen this one. Whatever could change something is only sent again if
                // the server says so.
                Err(Trouble::ServerLeft { silent: true })
                    if reused
                        && matches!(outgoing.body, Body::Ready(_) | Body::Coming(Framing::Empty))
                        && (server.connection.was_refused() || is_safe(&outgoing)) =>
                {
                    reused = false;
                }
                Err(Trouble::Upstream) => {
                    let why = server.connection.forward.as_ref().map(Forward::refusal).unwrap_or_default();
                    break Err((State::Failed, why));
                }
                Err(Trouble::Dropped) => {
                    let text = "The response was dropped";
                    record.end(State::Aborted, Some(text.into())).await;
                    return refuse(client, "502 Bad Gateway", text, "It was held in Intercept, and somebody dropped it there.").await;
                }
                Err(Trouble::ClientLeft) => {
                    record.end(State::Aborted, Some(CLIENT_LEFT.into())).await;
                    return;
                }
                Err(Trouble::ServerLeft { silent: true }) => {
                    let why = server.connection.trouble();
                    break Err((State::Failed, why.unwrap_or_else(|| "The server closed the connection without an answer".into())));
                }
                Err(Trouble::ServerLeft { silent: false }) => {
                    record.end(State::Aborted, Some(server.connection.trouble().unwrap_or_else(|| SERVER_LEFT.into()))).await;
                    return close(client).await;
                }
                Err(Trouble::NotHttp) => break Err((State::Failed, NOT_HTTP.into())),
            }
        };
        match result {
            Err((state, reason)) => {
                record.end(state, Some(reason.clone())).await;
                return refuse(client, "502 Bad Gateway", &format!("No answer from {}", place.host), &reason).await;
            }
            Ok((Answer { upgraded: Some(head), .. }, mut server)) => {
                if head.header("Upgrade").is_some_and(|name| name.eq_ignore_ascii_case(b"websocket")) {
                    record.listen(&head, &mut client, &mut server.connection).await;
                } else {
                    copy_both(&mut client, &mut server.connection).await;
                }
                record.end(State::Done, None).await;
                return;
            }
            Ok((answer, server)) => {
                let notes = record.notes();
                record.end(if answer.fault.is_some() { State::Failed } else { State::Done }, answer.fault.or(notes)).await;
                if !answer.keep {
                    return close(client).await;
                }
                last = Some(server);
            }
        }
    }
}

enum Prepared {
    Ready { hold_response: bool },
    Dropped,
    Left,
}

/// A request that only asks for something.
fn is_safe(outgoing: &Outgoing) -> bool {
    outgoing.head.request().is_some_and(|(method, ..)| matches!(method, b"GET" | b"HEAD" | b"OPTIONS"))
}

/// Applies the rules to a request, and lets it wait if somebody wants to see it. Its body is only read here if that is needed, and
/// what is not changed goes on exactly as it came.
async fn prepare_request(
    context: &Context,
    client: &mut Connection,
    record: &Record,
    url: &str,
    outgoing: &mut Outgoing,
    framing: Framing,
) -> Prepared {
    let rules = context.interceptor.rules_for(url);
    let waits = context.interceptor.wants(&Question { side: Side::Request, url, kind: "" });
    let mut raw = rules.head(Side::Request, outgoing.head.raw()).unwrap_or_else(|| outgoing.head.raw().to_vec());
    let mut whole = None;
    if waits || (rules.changes_bodies(Side::Request) && framing != Framing::Empty) {
        if outgoing.head.header("Expect").is_some() {
            // Otherwise the client would wait for the server, and the server would never get to see the request.
            let _ = client.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await;
            let _ = client.stream.flush().await;
        }
        match gather(&mut client.stream, &mut client.buffer, framing).await {
            Ok(gathered) => whole = Some(gathered),
            Err(why) => record.note(format!("The request was passed on without {}. {why}", missed(waits))),
        }
    }
    let Some(Gathered { size, body: original, .. }) = whole else {
        // Only its head can be different.
        if raw != outgoing.head.raw() {
            record.store.edited(record.id, Side::Request, raw.clone(), None).await;
            outgoing.replace_head(raw);
        }
        return Prepared::Ready { hold_response: false };
    };
    let (shown, packing) = open_body(&outgoing.head, &original);
    let changed = if packing == Packing::Closed { None } else { rules.body(Side::Request, &shown) };
    let mut fit = changed.is_some();
    let mut body = changed.unwrap_or(shown);
    let mut hold_response = false;
    if waits {
        let content = [raw.as_slice(), &body].concat();
        let (method, ..) = outgoing.head.request().unwrap_or_default();
        let held = held(record, Side::Request, method, url, None, body.len());
        let mut ticket = context.interceptor.hold(held, content.clone());
        let left = async {
            while client.buffer.len() < size + MAX_AHEAD {
                if read_more(&mut client.stream, &mut client.buffer).await == 0 {
                    return;
                }
            }
            std::future::pending::<()>().await;
        };
        let verdict = tokio::select! {
            biased;
            verdict = ticket.verdict() => verdict,
            () = left => return Prepared::Left,
        };
        match verdict {
            Verdict::Drop => {
                if !original.is_empty() {
                    record.store.body(record.id, Side::Request, original).await;
                }
                return Prepared::Dropped;
            }
            Verdict::Forward { edited, hold_response: wanted } => {
                hold_response = wanted;
                if let Some(edited) = edited.filter(|edited| *edited != content) {
                    let (head, rest) = message_parts(&edited);
                    (raw, body) = (head.to_vec(), rest.to_vec());
                    fit = true;
                }
            }
        }
    }
    if !fit {
        if raw != outgoing.head.raw() {
            record.store.edited(record.id, Side::Request, raw.clone(), None).await;
            outgoing.replace_head(raw);
        }
        return Prepared::Ready { hold_response };
    }
    client.buffer.drain(..size);
    if !original.is_empty() {
        record.store.body(record.id, Side::Request, original).await;
    }
    let message = [raw, body].concat();
    let message = fit_length(&if packing == Packing::Opened { remove_header(&message, "Content-Encoding") } else { message });
    let (raw, body) = message_parts(&message);
    record.store.edited(record.id, Side::Request, raw.to_vec(), Some(body.to_vec())).await;
    outgoing.replace_head(raw.to_vec());
    outgoing.body = Body::Ready(body.to_vec());
    Prepared::Ready { hold_response }
}

/// What did not happen to a message that could not be read in one piece.
fn missed(waits: bool) -> &'static str {
    if waits { "being held" } else { "the rules for bodies" }
}

fn held(record: &Record, side: Side, method: &[u8], url: &str, status: Option<u16>, length: usize) -> Held {
    Held {
        id: 0,
        exchange: record.id,
        side,
        method: String::from_utf8_lossy(method).into_owned(),
        url: url.to_owned(),
        status,
        length: length as u64,
        since_ms: 0,
    }
}

/// All of a body, while it still is in the buffer.
struct Gathered {
    /// How much of the buffer it is.
    size: usize,
    /// What it says without its framing.
    body: Vec<u8>,
    /// The lines that came after it.
    trailers: Vec<u8>,
}

/// Fails with the reason if it is too large, or does not end in time.
async fn gather(stream: &mut (impl AsyncRead + Unpin), buffer: &mut Vec<u8>, framing: Framing) -> Result<Gathered, String> {
    let too_large = || format!("It is larger than {} MB", LARGEST >> 20);
    if matches!(framing, Framing::Length(length) if length > LARGEST as u64) {
        return Err(too_large());
    }
    let read = async {
        let mut reader = BodyReader::new(framing);
        let mut body = Vec::new();
        let mut used = 0;
        loop {
            let progress = reader.feed(&buffer[used..], &mut body).map_err(describe)?;
            used += progress.consumed;
            if progress.done {
                return Ok(Gathered { size: used, body, trailers: reader.trailers().to_vec() });
            }
            if used > LARGEST {
                return Err(too_large());
            }
            if read_more(stream, buffer).await == 0 {
                return reader.end().map(|()| Gathered { size: used, body, trailers: Vec::new() }).map_err(describe);
            }
        }
    };
    let slow = |_| format!("It did not end within {} seconds", GATHER_WITHIN.as_secs());
    timeout(GATHER_WITHIN, read).await.map_err(slow).flatten()
}

/// A body as people can read it, and whether it was compressed. What cannot be opened stays as it is.
fn open_body(head: &Head, original: &[u8]) -> (Vec<u8>, Packing) {
    let Some(encoding) = head.header("Content-Encoding") else { return (original.to_vec(), Packing::None) };
    let decoded = decode_body(Some(encoding), original, LARGEST);
    if decoded.problem.is_none() { (decoded.bytes, Packing::Opened) } else { (original.to_vec(), Packing::Closed) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Packing {
    None,
    Opened,
    /// Nobody can tell what is in it, and any change would destroy it.
    Closed,
}

/// Decides what happens to a response on its way.
struct Gate<'a> {
    interceptor: &'a Arc<Interceptor>,
    url: &'a str,
    /// Because somebody wants to see just this one.
    forced: bool,
}

/// What goes to the client in place of what has come.
enum Changed {
    Nothing,
    /// The body is still the same, and can be passed on while it comes.
    Head(Vec<u8>),
    /// All of it, in place of so much of the buffer, and what came after the body.
    Message(usize, Vec<u8>, Vec<u8>),
}

impl Gate<'_> {
    /// Applies the rules to a response, and lets it wait if somebody wants to see it.
    async fn prepare(
        &self,
        server: &mut (impl AsyncRead + Unpin),
        buffer: &mut Vec<u8>,
        record: &Record,
        answer: &Head,
        method: &[u8],
        framing: Framing,
    ) -> Result<Changed, Trouble> {
        let rules = self.interceptor.rules_for(self.url);
        let head = rules.head(Side::Response, answer.raw());
        let kind = answer.header("Content-Type").map_or("", kind_of);
        let endless = answer.header("Content-Type").is_some_and(|kind| kind.to_ascii_lowercase().starts_with(b"text/event-stream"));
        let text = matches!(kind, "" | "HTML" | "JSON" | "XML" | "text" | "script" | "CSS");
        let waits = !endless && (self.forced || self.interceptor.wants(&Question { side: Side::Response, url: self.url, kind }));
        let rewrites = !endless && text && framing != Framing::Empty && rules.changes_bodies(Side::Response);
        let whole = if waits || rewrites { gather(server, buffer, framing).await.map(Some) } else { Ok(None) };
        let whole = whole.unwrap_or_else(|why| {
            record.note(format!("The response was passed on without {}. {why}", missed(waits)));
            None
        });
        let Some(Gathered { size, body: original, trailers }) = whole else {
            return Ok(head.map_or(Changed::Nothing, Changed::Head));
        };

        let (shown, packing) = open_body(answer, &original);
        let opened = packing == Packing::Opened;
        let rewritten = if rewrites && packing != Packing::Closed { rules.body(Side::Response, &shown) } else { None };
        let mut message = [head.as_deref().unwrap_or(answer.raw()), rewritten.as_ref().unwrap_or(&shown)].concat();
        let mut fit = rewritten.is_some();
        let mut dropped = false;
        if waits {
            let length = message_parts(&message).1.len();
            let held = held(record, Side::Response, method, self.url, answer.status(), length);
            match self.interceptor.hold(held, message.clone()).verdict().await {
                Verdict::Forward { edited: Some(edited), .. } if edited != message => {
                    message = edited;
                    fit = true;
                }
                Verdict::Forward { .. } => {}
                Verdict::Drop => dropped = true,
            }
        }
        if !fit && !dropped {
            return Ok(head.map_or(Changed::Nothing, Changed::Head));
        }
        record.store.response_head(record.id, answer.raw().to_vec()).await;
        record.store.body(record.id, Side::Response, original).await;
        if dropped {
            return Err(Trouble::Dropped);
        }
        let message = fit_length(&if opened { remove_header(&message, "Content-Encoding") } else { message });
        let (head, body) = message_parts(&message);
        record.store.edited(record.id, Side::Response, head.to_vec(), Some(body.to_vec())).await;
        Ok(Changed::Message(size, message, trailers))
    }
}

/// Whether the server is still there and has not said anything that nobody has asked for.
pub(crate) async fn is_waiting(server: &mut Connection) -> bool {
    let mut byte = [0; 1];
    let mut read = pin!(server.stream.read(&mut byte));
    // Asked once, without a timer: that would take a whole millisecond for every request.
    let silent = poll_fn(|task| Poll::Ready(read.as_mut().poll(task).is_pending())).await;
    silent && server.buffer.is_empty()
}

/// The server and the path in the target of a request to a proxy.
pub(crate) fn parse_target(target: &[u8]) -> Option<(Place, Vec<u8>)> {
    let strip =
        |scheme: &[u8]| target.get(..scheme.len()).filter(|start| start.eq_ignore_ascii_case(scheme)).map(|_| &target[scheme.len()..]);
    let (rest, tls) = strip(b"http://").map(|rest| (rest, false)).or_else(|| Some((strip(b"https://")?, true)))?;
    let end = rest.iter().position(|b| b"/?#".contains(b)).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let authority = authority.rsplit(|&b| b == b'@').next()?;
    let (host, port) = parse_authority(authority, if tls { 443 } else { 80 })?;
    let path = if path.starts_with(b"/") { path.to_vec() } else { [b"/", path].concat() };
    Some((Place { host, port, tls }, path))
}

/// `host`, `host:port` or `[address]:port`. The host comes back without brackets.
pub(crate) fn parse_authority(authority: &[u8], default_port: u16) -> Option<(String, u16)> {
    let authority = str::from_utf8(authority).ok()?;
    let (host, port) = match authority.strip_prefix('[') {
        Some(rest) => {
            let (host, port) = rest.split_once(']')?;
            (host, port.strip_prefix(':').or(port.is_empty().then_some(""))?)
        }
        None => authority.rsplit_once(':').unwrap_or((authority, "")),
    };
    let port = if port.is_empty() { default_port } else { port.parse().ok()? };
    let fine = !host.is_empty() && host.bytes().all(|b| b.is_ascii_graphic() || b >= 0x80);
    fine.then(|| (host.to_owned(), port))
}

enum HeadTrouble {
    Left,
    NotHttp,
}

/// The next head, or `None` if the other side has closed the connection before one began.
async fn read_head(stream: &mut (impl AsyncRead + Unpin), buffer: &mut Vec<u8>) -> Result<Option<Head>, HeadTrouble> {
    loop {
        if let Some(head) = parse_head(buffer).map_err(|_| HeadTrouble::NotHttp)? {
            buffer.drain(..head.raw().len());
            return Ok(Some(head));
        }
        match read_more(stream, buffer).await {
            0 if buffer.is_empty() => return Ok(None),
            0 => return Err(HeadTrouble::Left),
            _ => {}
        }
    }
}

/// How much was added to the buffer. 0 means that no more will come, for whatever reason.
pub(crate) async fn read_more(stream: &mut (impl AsyncRead + Unpin), buffer: &mut Vec<u8>) -> usize {
    buffer.reserve(64 * 1024);
    stream.read_buf(buffer).await.unwrap_or(0)
}

/// Sends the request and brings back the answer. Both at once, because a server may answer before it has seen everything.
async fn relay(
    client: &mut Connection,
    server: &mut Connection,
    record: &Record,
    outgoing: &Outgoing,
    gate: &Gate<'_>,
) -> Result<Answer, Trouble> {
    let method = outgoing.head.request().map_or(&b"GET"[..], |(method, ..)| method);
    let http2 = server.http2.is_some();
    let forwarded = server.forward.is_some();
    let first = match &outgoing.body {
        Body::Ready(body) => server.message(&outgoing.raw, body),
        Body::Coming(Framing::Empty) => server.message(&outgoing.raw, &[]),
        Body::Coming(_) => server.head(&outgoing.raw),
    };
    let to_client = client.http2.is_some();
    let (mut client_read, mut client_write) = split(&mut client.stream);
    let (mut server_read, mut server_write) = split(&mut server.stream);
    let sent = AtomicBool::new(false);
    let came = AtomicU64::new(0);

    let sending = async {
        let mut reader = BodyReader::new(match &outgoing.body {
            Body::Coming(framing) => *framing,
            Body::Ready(_) => Framing::Empty,
        });
        let mut part = first;
        let mut done = false;
        loop {
            // The client may leave while the server takes its time.
            match hand_over(&mut server_write, &part, &mut client_read, &mut client.buffer, &reader, done, &mut client.left).await {
                Handed::Fine => {}
                Handed::ServerLeft => break,
                Handed::ClientLeft => return,
            }
            if done {
                sent.store(true, Ordering::Relaxed);
                break;
            }
            part = loop {
                let mut body = Vec::new();
                let Ok(progress) = reader.feed(&client.buffer, &mut body) else { break Vec::new() };
                done = progress.done;
                if !body.is_empty() {
                    record.store.body(record.id, Side::Request, body).await;
                }
                if progress.consumed > 0 || done {
                    break client.buffer.drain(..progress.consumed).collect();
                }
                if read_more(&mut client_read, &mut client.buffer).await == 0 {
                    return;
                }
            };
            if part.is_empty() && !done {
                break; // It makes no sense any more.
            }
        }
        // Nothing is left to do but to notice when the client leaves. Some only have nothing more to say and want the answer. They
        // cannot be told from those that have left, but whoever has left does not get what comes for them.
        while client.buffer.len() < MAX_AHEAD {
            client.buffer.reserve(4096);
            match client_read.read_buf(&mut client.buffer).await {
                // A stream says for sure that nobody wants it any more.
                Ok(0) if sent.load(Ordering::Relaxed) && !to_client => {
                    let mut before = None;
                    while before != Some(came.load(Ordering::Relaxed)) {
                        before = Some(came.load(Ordering::Relaxed));
                        tokio::time::sleep(AFTER_GOODBYE).await;
                    }
                    return;
                }
                Ok(1..) => {}
                _ => return,
            }
        }
        std::future::pending::<()>().await;
    };

    let receiving = async {
        let mut silent = true;
        let answer = loop {
            match read_head(&mut server_read, &mut server.buffer).await {
                Ok(Some(answer)) if answer.status().is_some_and(|status| status != 101 && status < 200) => {
                    silent = false;
                    pass_on(&mut client_write, answer.raw()).await?;
                }
                Ok(Some(answer)) if answer.status().is_some() => break answer,
                Ok(None) => return Err(Trouble::ServerLeft { silent }),
                Err(HeadTrouble::Left) => return Err(Trouble::ServerLeft { silent: false }),
                Ok(Some(_)) | Err(HeadTrouble::NotHttp) => return Err(Trouble::NotHttp),
            }
        };
        let (framing, mut fault) = match response_framing(&answer, method) {
            _ if http2 => (Framing::Chunked, None),
            Ok(framing) => (framing, None),
            Err(error) => (Framing::UntilClose, Some(describe(error))),
        };
        if forwarded && answer.status() == Some(407) {
            return Err(Trouble::Upstream);
        }
        let open = framing != Framing::UntilClose && stays_open(&outgoing.head) && stays_open(&answer);
        let changed = if answer.status() == Some(101) {
            Changed::Nothing
        } else {
            gate.prepare(&mut server_read, &mut server.buffer, record, &answer, method, framing).await?
        };
        let head = match changed {
            Changed::Message(size, message, trailers) => {
                server.buffer.drain(..size);
                came.fetch_add(size as u64, Ordering::Relaxed);
                let (head, body) = message_parts(&message);
                let body = if to_client { in_chunks(body, &trailers) } else { body.to_vec() };
                pass_on(&mut client_write, &[head, &body].concat()).await?;
                return Ok(Answer { keep: open && fault.is_none(), upgraded: None, fault });
            }
            Changed::Head(head) => Some(head),
            Changed::Nothing => None,
        };
        pass_on(&mut client_write, head.as_deref().unwrap_or(answer.raw())).await?;
        record.store.response_head(record.id, answer.raw().to_vec()).await;
        if let Some(head) = head {
            record.store.edited(record.id, Side::Response, head, None).await;
        }
        if answer.status() == Some(101) {
            return Ok(Answer { keep: false, upgraded: Some(answer), fault: None });
        }
        let mut reader = BodyReader::new(framing);
        loop {
            let mut body = Vec::new();
            let (consumed, done) = match reader.feed(&server.buffer, &mut body) {
                Ok(progress) => (progress.consumed, progress.done),
                Err(error) => {
                    // The client gets all of it nevertheless, and may make more sense of it.
                    fault = Some(describe(error));
                    body.extend(reader.unread(&server.buffer));
                    reader = BodyReader::new(Framing::UntilClose);
                    (server.buffer.len(), false)
                }
            };
            came.fetch_add(consumed as u64, Ordering::Relaxed);
            pass_on(&mut client_write, &server.buffer[..consumed]).await?;
            server.buffer.drain(..consumed);
            if !body.is_empty() {
                record.store.body(record.id, Side::Response, body).await;
            }
            if done {
                let trailers = String::from_utf8_lossy(reader.trailers()).trim().replace("\r\n", ", ");
                if !trailers.is_empty() {
                    record.note(format!("After the body came: {trailers}"));
                }
                break;
            }
            if read_more(&mut server_read, &mut server.buffer).await == 0 {
                reader.end().map_err(|_| Trouble::ServerLeft { silent: false })?;
                break;
            }
        }
        Ok(Answer { keep: open && fault.is_none(), upgraded: None, fault })
    };

    tokio::select! {
        biased;
        result = receiving => result.map(|answer| Answer { keep: answer.keep && sent.load(Ordering::Relaxed), ..answer }),
        () = sending => Err(Trouble::ClientLeft),
    }
}

enum Handed {
    Fine,
    ServerLeft,
    ClientLeft,
}

/// Writes to a server, and watches the client meanwhile. What comes from it waits in `buffer`.
async fn hand_over(
    to: &mut (impl AsyncWrite + Unpin),
    part: &[u8],
    from: &mut (impl AsyncRead + Unpin),
    buffer: &mut Vec<u8>,
    reader: &BodyReader,
    done: bool,
    left: &mut Option<oneshot::Receiver<()>>,
) -> Handed {
    if part.is_empty() {
        return Handed::Fine;
    }
    let mut writing = pin!(async {
        to.write_all(part).await?;
        to.flush().await
    });
    let mut open = true;
    let mut leaving = pin!(async {
        match left {
            Some(left) => drop(left.await),
            None => std::future::pending().await,
        }
    });
    loop {
        tokio::select! {
            biased;
            () = &mut leaving => return Handed::ClientLeft,
            written = &mut writing => return if written.is_ok() { Handed::Fine } else { Handed::ServerLeft },
            size = read_more(from, buffer), if open && buffer.len() < MAX_AHEAD => {
                open = size > 0;
                // Some have only said all that they had to say.
                let complete = done || reader.clone().feed(buffer, &mut Vec::new()).is_ok_and(|progress| progress.done);
                if !open && !complete {
                    return Handed::ClientLeft;
                }
            }
        }
    }
}

async fn pass_on(client: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> Result<(), Trouble> {
    client.write_all(bytes).await.map_err(|_| Trouble::ClientLeft)?;
    client.flush().await.map_err(|_| Trouble::ClientLeft)
}

fn describe(error: BodyError) -> String {
    match error {
        BodyError::ConflictingLength => "The response has several lengths that differ",
        BodyError::BadLength => "The length of the response is not a number",
        BodyError::BadChunk => "The response has a chunk that is not valid",
        BodyError::UnexpectedEnd => SERVER_LEFT,
    }
    .into()
}

/// Whether another message may follow this one on the same connection.
fn stays_open(head: &Head) -> bool {
    let has = |word: &[u8]| {
        head.headers("Connection").flat_map(|value| value.split(|&b| b == b',')).any(|part| part.trim_ascii().eq_ignore_ascii_case(word))
    };
    if head.raw().starts_with(b"HTTP/1.0") || head.request().is_some_and(|(_, _, version)| version == b"HTTP/1.0") {
        has(b"keep-alive")
    } else {
        !has(b"close")
    }
}

/// Hands on everything in both directions until both sides are done.
pub(crate) async fn copy_both(client: &mut Connection, server: &mut Connection) {
    let ahead = std::mem::take(&mut client.buffer);
    let behind = std::mem::take(&mut server.buffer);
    if server.stream.write_all(&ahead).await.is_ok()
        && server.stream.flush().await.is_ok()
        && client.stream.write_all(&behind).await.is_ok()
        && client.stream.flush().await.is_ok()
    {
        let _ = copy_bidirectional(&mut client.stream, &mut server.stream).await;
    }
}

/// Answers in place of a server, and closes the connection.
pub(crate) async fn refuse(mut client: Connection, status: &str, title: &str, text: &str) {
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>{title}</title>\
         <body style=\"font:16px/1.5 system-ui,sans-serif;max-width:40em;margin:15vh auto;padding:0 1em\">\
         <h1 style=\"font-size:1.4em\">{title}</h1><p>{text}<p style=\"color:#777\">SemiProxy",
        title = escape(title),
        text = escape(text),
    );
    let head = format!(
        "HTTP/{version} {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        page.len(),
        version = if client.http2.is_some() { "2" } else { "1.1" },
    );
    let _ = client.stream.write_all(&client.message(head.as_bytes(), page.as_bytes())).await;
    close(client).await;
}

/// Lets the client read the end first: if something of it was not read, closing at once would throw away the answer.
async fn close(mut client: Connection) {
    let linger = async {
        let _ = client.stream.shutdown().await;
        while let Ok(1..) = client.stream.read(&mut [0; 4096]).await {}
    };
    let _ = timeout(Duration::from_secs(1), linger).await;
}
