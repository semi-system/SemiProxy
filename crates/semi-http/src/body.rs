use crate::{Head, MAX_HEAD};

/// How the end of a body is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    Empty,
    Length(u64),
    Chunked,
    UntilClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyError {
    ConflictingLength,
    BadLength,
    BadChunk,
    UnexpectedEnd,
}

pub fn request_framing(head: &Head) -> Result<Framing, BodyError> {
    match transfer(head) {
        Some(true) => Ok(Framing::Chunked),
        // Nobody could tell where such a request ends.
        Some(false) => Err(BodyError::BadLength),
        None => Ok(length(head)?.map_or(Framing::Empty, Framing::Length)),
    }
}

/// `method` is the one of the request that is answered.
pub fn response_framing(head: &Head, method: &[u8]) -> Result<Framing, BodyError> {
    let status = head.status().unwrap_or(0);
    let tunnel = method == b"CONNECT" && (200..300).contains(&status);
    if method == b"HEAD" || tunnel || matches!(status, 100..=199 | 204 | 304) {
        return Ok(Framing::Empty);
    }
    match transfer(head) {
        Some(true) => Ok(Framing::Chunked),
        Some(false) => Ok(Framing::UntilClose),
        None => Ok(length(head)?.map_or(Framing::UntilClose, Framing::Length)),
    }
}

/// Whether the last of the transfer codings is `chunked`, if there is any.
fn transfer(head: &Head) -> Option<bool> {
    let last = head.headers("Transfer-Encoding").last()?;
    let coding = last.rsplit(|&b| b == b',').next()?.trim_ascii();
    Some(coding.eq_ignore_ascii_case(b"chunked"))
}

fn length(head: &Head) -> Result<Option<u64>, BodyError> {
    let mut found = None;
    for value in head.headers("Content-Length").flat_map(|value| value.split(|&b| b == b',')) {
        let digits = value.trim_ascii();
        if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
            return Err(BodyError::BadLength);
        }
        let length = str::from_utf8(digits).ok().and_then(|digits| digits.parse().ok()).ok_or(BodyError::BadLength)?;
        if found.is_some_and(|other| other != length) {
            return Err(BodyError::ConflictingLength);
        }
        found = Some(length);
    }
    Ok(found)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// How much of the input belongs to this body.
    pub consumed: usize,
    pub done: bool,
}

/// Takes a body out of its framing, in whatever pieces it arrives.
#[derive(Debug, Clone)]
pub struct BodyReader {
    state: State,
    /// Bytes since the last data that were not data. There is no end to extensions and trailers otherwise.
    overhead: usize,
    /// What came of the line that is being read. If it turns out to be wrong, it was not framing after all.
    line: Vec<u8>,
    /// How much of the last input was understood.
    understood: usize,
    /// The lines after the last chunk, without the empty one.
    trailers: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
enum State {
    Plain(u64),
    UntilClose,
    Size { value: u64, started: bool },
    Extension(u64),
    Data(u64),
    AfterData { carriage: bool },
    Trailer { line: usize },
    Done,
}

impl BodyReader {
    pub fn new(framing: Framing) -> BodyReader {
        let state = match framing {
            Framing::Empty | Framing::Length(0) => State::Done,
            Framing::Length(length) => State::Plain(length),
            Framing::Chunked => State::Size { value: 0, started: false },
            Framing::UntilClose => State::UntilClose,
        };
        BodyReader { state, overhead: 0, line: Vec::new(), understood: 0, trailers: Vec::new() }
    }

    /// Adds what is in `input` to `out`, without the framing.
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<Progress, BodyError> {
        let mut at = 0;
        let mut line_starts = 0;
        self.understood = 0;
        while at < input.len() {
            match self.state {
                State::Done => break,
                State::UntilClose => {
                    out.extend_from_slice(&input[at..]);
                    at = input.len();
                }
                State::Plain(left) | State::Data(left) => {
                    let size = usize::try_from(left).unwrap_or(usize::MAX).min(input.len() - at);
                    out.extend_from_slice(&input[at..at + size]);
                    at += size;
                    let left = left - size as u64;
                    self.overhead = 0;
                    self.state = match self.state {
                        State::Plain(_) if left == 0 => State::Done,
                        State::Plain(_) => State::Plain(left),
                        _ if left == 0 => State::AfterData { carriage: false },
                        _ => State::Data(left),
                    };
                }
                _ => {
                    self.overhead += 1;
                    if self.overhead > MAX_HEAD {
                        return Err(BodyError::BadChunk);
                    }
                    let before = std::mem::discriminant(&self.state);
                    let trailer = matches!(self.state, State::Trailer { .. });
                    self.state = self.framing_byte(input[at])?;
                    if trailer {
                        self.trailers.push(input[at]);
                    }
                    at += 1;
                    let ended = matches!(self.state, State::Data(_) | State::Done)
                        || (matches!(self.state, State::Size { started: false, .. }) && before != std::mem::discriminant(&self.state));
                    if ended {
                        self.line.clear();
                        line_starts = at;
                    }
                }
            }
            if matches!(self.state, State::AfterData { .. } | State::Data(_)) {
                line_starts = at;
            }
            self.understood = line_starts;
        }
        if matches!(self.state, State::Size { .. } | State::Extension(_) | State::Trailer { .. }) {
            self.line.extend_from_slice(&input[line_starts..at]);
        }
        Ok(Progress { consumed: at, done: matches!(self.state, State::Done) })
    }

    /// What came after the last chunk, with its line ends. Mostly that is nothing.
    pub fn trailers(&self) -> &[u8] {
        // The last line is the empty one.
        let text = self.trailers.strip_suffix(b"\n").unwrap_or(&self.trailers);
        text.strip_suffix(b"\r").unwrap_or(text)
    }

    /// After an error: everything of the input, and of the ones before, that was neither framing nor body.
    pub fn unread(&self, input: &[u8]) -> Vec<u8> {
        [&self.line, &input[self.understood..]].concat()
    }

    fn framing_byte(&self, byte: u8) -> Result<State, BodyError> {
        let after_size = |value| if value == 0 { State::Trailer { line: 0 } } else { State::Data(value) };
        Ok(match (self.state, byte) {
            (State::Size { value, .. }, b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F') => {
                let digit = (byte as char).to_digit(16).map_or(0, u64::from);
                let value = value.checked_mul(16).ok_or(BodyError::BadChunk)? + digit;
                State::Size { value, started: true }
            }
            (State::Size { value, started: true }, b'\n') | (State::Extension(value), b'\n') => after_size(value),
            (State::Size { value, started: true }, b';' | b' ' | b'\t' | b'\r') => State::Extension(value),
            (State::Extension(value), _) => State::Extension(value),
            (State::AfterData { carriage: false }, b'\r') => State::AfterData { carriage: true },
            (State::AfterData { .. }, b'\n') => State::Size { value: 0, started: false },
            (State::Trailer { line: 0 }, b'\n') => State::Done,
            (State::Trailer { .. }, b'\n') => State::Trailer { line: 0 },
            (State::Trailer { line }, b'\r') => State::Trailer { line },
            (State::Trailer { line }, _) => State::Trailer { line: line + 1 },
            _ => return Err(BodyError::BadChunk),
        })
    }

    /// The other side has closed the connection.
    pub fn end(&mut self) -> Result<(), BodyError> {
        match self.state {
            State::Done | State::UntilClose => Ok(()),
            _ => Err(BodyError::UnexpectedEnd),
        }
    }
}
