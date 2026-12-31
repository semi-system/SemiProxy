//! Sends requests that were written by hand. They go out as they are, however wrong, and whatever comes back is shown.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, PoisonError};
use std::time::{Duration, Instant};

use semi_http::{
    BodyReader, Framing, message_parts, parse_head, remove_header, request_framing, response_framing, set_header, update_length,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt, split};
use tokio::time::timeout;

use crate::proxy::Connection;
use crate::proxy::connect::{Place, Server, connect};
use crate::proxy::upstream::{Forward, Route};
use crate::scope::Scope;
use crate::store::DEFAULT_BODY_LIMIT;
use crate::tls::{Offer, TlsInfo};

const MAX_REDIRECTS: u32 = 10;
const NOT_HTTP: &str = "The answer is not HTTP/1.1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// A name or an address without brackets.
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// The name in the TLS handshake, if it is not the host. Empty for none at all.
    pub sni: Option<String>,
}

impl Target {
    /// Where an address leads, and the path in it.
    pub fn from_url(url: &str) -> Option<(Target, String)> {
        let (place, path) = crate::proxy::http::parse_target(url.trim().as_bytes())?;
        let path = String::from_utf8(path).ok()?;
        let path = path.split('#').next().unwrap_or_default().to_owned();
        Some((Target { host: place.host, port: place.port, tls: place.tls, sni: None }, path))
    }

    pub fn url(&self, path: &str) -> String {
        crate::store::url(self.tls, &self.host, self.port, path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Redirects {
    Never,
    SameHost,
    InScope,
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendOptions {
    /// Makes `Content-Length` fit the body.
    pub update_length: bool,
    /// Asks the server to close the connection afterwards.
    pub close_connection: bool,
    pub redirects: Redirects,
    /// How long nothing may come.
    pub timeout: Duration,
    pub body_limit: u64,
    /// The way to the server.
    pub route: Route,
    /// Whether everything has to stay in what the scope names, see [`stays_inside`].
    pub confined: bool,
}

impl Default for SendOptions {
    fn default() -> SendOptions {
        SendOptions {
            update_length: true,
            close_connection: false,
            redirects: Redirects::Never,
            timeout: Duration::from_secs(60),
            body_limit: DEFAULT_BODY_LIMIT,
            route: None,
            confined: false,
        }
    }
}

/// What went out in the end, after all redirects, and what came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub request: Vec<u8>,
    pub target: Target,
    /// Empty if the answer was not HTTP.
    pub head: Vec<u8>,
    /// Without the framing, but still compressed.
    pub body: Vec<u8>,
    /// Whether there was more than is kept.
    pub cut: bool,
    pub ip: String,
    pub tls: Option<TlsInfo>,
    pub first_byte: Option<Duration>,
    pub total: Duration,
    /// What was wrong with the answer, although there is one.
    pub problem: Option<String>,
    pub redirects: u32,
}

/// Sends it, and follows redirects if that is wanted. Fails with the reason if there is nothing to show at all.
pub async fn send(target: &Target, raw: &[u8], options: &SendOptions, scope: &Scope) -> Result<Sent, String> {
    let mut target = target.clone();
    let mut request = prepare(raw, options);
    let mut redirects = 0;
    loop {
        let mut sent = send_once(&target, request, options).await?;
        sent.redirects = redirects;
        let Some((next, raw)) = follow(&sent, options, scope) else { return Ok(sent) };
        if redirects == MAX_REDIRECTS {
            sent.problem = Some(format!("It goes on after {MAX_REDIRECTS} redirects"));
            return Ok(sent);
        }
        redirects += 1;
        target = next;
        request = raw;
    }
}

/// What goes out for it.
pub fn prepare(raw: &[u8], options: &SendOptions) -> Vec<u8> {
    let raw = if options.update_length { update_length(raw) } else { raw.to_vec() };
    if options.close_connection { set_header(&raw, "Connection", b"close") } else { raw }
}

/// What is written in the first line decides.
pub(crate) fn offer(request: &[u8]) -> Offer {
    let line = request.split(|&byte| byte == b'\n').next().unwrap_or_default().trim_ascii_end();
    if line.ends_with(b" HTTP/2") { Offer::Http2 } else { Offer::Http1 }
}

async fn send_once(target: &Target, request: Vec<u8>, options: &SendOptions) -> Result<Sent, String> {
    let begun = Instant::now();
    let place = Place { host: target.host.clone(), port: target.port, tls: target.tls };
    let Server { mut connection, ip, tls, .. } = connect(&place, target.sni.as_deref(), offer(&request), &options.route, false).await?;
    let answer = exchange(&mut connection, &request, options, begun).await.map_err(|failure| failure.why)?;
    Ok(Sent {
        request,
        target: target.clone(),
        head: answer.head,
        body: answer.body,
        cut: answer.cut,
        ip,
        tls,
        first_byte: answer.first_byte,
        total: begun.elapsed(),
        problem: answer.problem,
        redirects: 0,
    })
}

#[derive(Debug, Default)]
pub(crate) struct Answer {
    pub head: Vec<u8>,
    pub body: Vec<u8>,
    pub cut: bool,
    /// All of the body, also what is not kept.
    pub length: u64,
    pub first_byte: Option<Duration>,
    pub problem: Option<String>,
    /// Whether the connection can take another request.
    pub keep: bool,
}

/// Whether a request that somebody else has written goes where the scope of the user says, and nowhere else. Fails with the reason.
pub fn stays_inside(scope: &Scope, target: &Target, request: &[u8]) -> Result<(), String> {
    let head = parse_head(request).ok().flatten().filter(|head| head.request().is_some());
    let head =
        head.ok_or("This is not a whole request: it needs a first line such as GET / HTTP/1.1, and an empty line after the headers")?;
    let (_, path, version) = head.request().unwrap_or_default();
    if !path.starts_with(b"/") {
        // A proxy on the way would go to whatever stands there.
        return Err("The path in the first line has to begin with /".into());
    }
    if version != b"HTTP/2" && !is_one_request(request) {
        return Err("There is more after the end of this request, and nobody could tell where that goes".into());
    }
    let address = target.url(&String::from_utf8_lossy(path));
    if !scope.names(&address) {
        return Err(format!(
            "{address} is not in scope, so nothing was sent. Ask the user to add it in Target, Scope. A scope that names nothing allows nothing here"
        ));
    }
    Ok(())
}

/// Why there is no answer.
#[derive(Debug)]
pub(crate) struct Failure {
    pub why: String,
    /// The connection was closed before anything came.
    pub gone: bool,
}

impl From<String> for Failure {
    fn from(why: String) -> Failure {
        Failure { why, gone: false }
    }
}

/// Whether a server is sure to take all of this for one request. Otherwise there may be more answers than one.
fn is_one_request(request: &[u8]) -> bool {
    let Ok(Some(head)) = parse_head(request) else { return false };
    if head.header("Transfer-Encoding").is_some() && head.header("Content-Length").is_some() {
        return false;
    }
    let body = &request[head.raw().len()..];
    let Ok(framing) = request_framing(&head) else { return false };
    framing == Framing::Empty && body.is_empty()
        || BodyReader::new(framing).feed(body, &mut Vec::new()).is_ok_and(|progress| progress.done && progress.consumed == body.len())
}

/// How far a request has gone out.
#[derive(Default)]
struct Sending {
    moved: AtomicUsize,
    /// When all of it was handed to the system, which may still have much of it to send.
    done: OnceLock<Instant>,
}

/// One request and its answer on a connection that is open.
pub(crate) async fn exchange(
    connection: &mut Connection,
    request: &[u8],
    options: &SendOptions,
    begun: Instant,
) -> Result<Answer, Failure> {
    let http2 = connection.http2.clone();
    let (head, body) = message_parts(request);
    let ready = connection.message(head, body);
    let upstream = connection.forward.as_ref().map(Forward::refusal);
    let one = http2.is_some() || is_one_request(request);
    let Connection { stream, buffer, .. } = connection;
    let sent = Sending::default();
    let (mut read, mut write) = split(stream);
    let sending = async {
        // A server that has seen enough may close its side already and still have an answer.
        for part in ready.chunks(64 * 1024) {
            if write.write_all(part).await.is_err() {
                break;
            }
            sent.moved.fetch_add(part.len(), Ordering::Relaxed);
        }
        let _ = write.flush().await;
        let _ = sent.done.set(Instant::now());
        std::future::pending::<()>().await;
    };
    let receiving = receive(&mut read, buffer, request, options, begun, http2.is_some(), &sent);
    let trouble = || http2.as_ref().and_then(|trouble| trouble.lock().unwrap_or_else(PoisonError::into_inner).why.clone());
    tokio::select! {
        answer = receiving => match answer {
            Ok(answer) if upstream.is_some() && answer.head.split(|&byte| byte == b' ').nth(1) == Some(b"407") => {
                Err(upstream.unwrap_or_default().into())
            }
            Ok(mut answer) => {
                answer.keep &= one;
                if answer.problem.is_some() && let Some(trouble) = trouble() {
                    answer.problem = Some(trouble);
                }
                Ok(answer)
            }
            Err(failure) => Err(trouble().map_or(failure, Failure::from)),
        },
        () = sending => Err(String::new().into()), // It never ends.
    }
}

async fn receive(
    read: &mut (impl AsyncReadExt + Unpin),
    buffer: &mut Vec<u8>,
    request: &[u8],
    options: &SendOptions,
    begun: Instant,
    http2: bool,
    sent: &Sending,
) -> Result<Answer, Failure> {
    let mut answer = Answer::default();
    // Even a slow line brings this much in a second.
    let on_its_way = Duration::from_secs((request.len().min(32 << 20) / 100_000) as u64);
    let mut before = 0;
    let mut more = async |buffer: &mut Vec<u8>, answered: bool| -> Option<usize> {
        buffer.reserve(64 * 1024);
        loop {
            // Whoever answers has seen the request. Until then it may still be on its way.
            let rest = match sent.done.get() {
                Some(done) if !answered => (options.timeout + on_its_way).saturating_sub(done.elapsed()),
                _ => options.timeout,
            };
            if let Ok(size) = timeout(rest, read.read_buf(buffer)).await {
                return Some(size.unwrap_or(0));
            }
            let moved = sent.moved.load(Ordering::Relaxed);
            let goes_on = match sent.done.get() {
                Some(done) => !answered && done.elapsed() < options.timeout + on_its_way,
                None => std::mem::replace(&mut before, moved) != moved,
            };
            if !goes_on {
                return None;
            }
        }
    };
    let seconds = options.timeout.as_secs_f32();
    let head = loop {
        match parse_head(buffer) {
            Ok(Some(head)) if head.status().is_some_and(|status| status < 200 && status != 101) => {
                buffer.drain(..head.raw().len());
                continue;
            }
            Ok(Some(head)) if head.status().is_some() => {
                buffer.drain(..head.raw().len());
                break head;
            }
            Ok(None) => {}
            // Whatever it is, it is what came back.
            _ => {
                while (buffer.len() as u64) < options.body_limit && matches!(more(buffer, answer.first_byte.is_some()).await, Some(1..)) {}
                answer.length = buffer.len() as u64;
                answer.body = std::mem::take(buffer);
                answer.problem = Some(NOT_HTTP.into());
                return Ok(answer);
            }
        }
        match more(buffer, answer.first_byte.is_some()).await {
            Some(0) if buffer.is_empty() => {
                return Err(Failure {
                    why: "The server closed the connection without an answer".into(),
                    gone: answer.first_byte.is_none(),
                });
            }
            Some(0) => {
                answer.body = std::mem::take(buffer);
                answer.length = answer.body.len() as u64;
                let started = answer.body.starts_with(b"HTTP/");
                let problem = if started { "The server closed the connection before the end of the headers" } else { NOT_HTTP };
                answer.problem = Some(problem.into());
                return Ok(answer);
            }
            Some(_) => {
                answer.first_byte.get_or_insert_with(|| begun.elapsed());
            }
            None => return Err(explain_silence(request, seconds).into()),
        }
    };
    answer.head = head.raw().to_vec();
    if head.status() == Some(101) {
        return Ok(answer);
    }
    let method = request.split(|&byte| byte == b' ').next().unwrap_or_default();
    let framing = if http2 { Ok(Framing::Chunked) } else { response_framing(&head, method) };
    let framing = framing.unwrap_or_else(|_| {
        answer.problem = Some("The length of the answer makes no sense".into());
        Framing::UntilClose
    });
    let endless = head.header("Content-Type").is_some_and(|kind| kind.to_ascii_lowercase().starts_with(b"text/event-stream"));
    let mut reader = BodyReader::new(framing);
    loop {
        let mut part = Vec::new();
        let (consumed, done) = match reader.feed(buffer, &mut part) {
            Ok(progress) => (progress.consumed, progress.done),
            Err(_) => {
                answer.problem = Some("The answer has a chunk that is not valid".into());
                part.extend(reader.unread(buffer));
                reader = BodyReader::new(Framing::UntilClose);
                (buffer.len(), false)
            }
        };
        buffer.drain(..consumed);
        answer.length += part.len() as u64;
        let room = usize::try_from(options.body_limit).unwrap_or(usize::MAX).saturating_sub(answer.body.len());
        answer.cut |= part.len() > room;
        answer.body.extend_from_slice(&part[..part.len().min(room)]);
        if done {
            let close = head.headers("Connection").any(|value| value.to_ascii_lowercase().windows(5).any(|word| word == b"close"));
            answer.keep = !close && answer.problem.is_none() && (http2 || head.raw().starts_with(b"HTTP/1.1")) && buffer.is_empty();
            return Ok(answer);
        }
        if answer.cut {
            // The rest is not wanted, and there may be no end to it.
            answer.problem.get_or_insert_with(|| "It is longer than what is kept, and was not read to its end".into());
            return Ok(answer);
        }
        if endless && begun.elapsed() > options.timeout {
            answer.problem = Some(format!("It goes on without an end. This is what came within {seconds} seconds"));
            return Ok(answer);
        }
        match more(buffer, true).await {
            Some(0) => {
                if reader.end().is_err() {
                    answer.problem = Some("The server closed the connection before the end".into());
                }
                return Ok(answer);
            }
            Some(_) => {}
            None => {
                answer.problem = Some(format!("There was nothing more for {seconds} seconds"));
                return Ok(answer);
            }
        }
    }
}

/// Mostly it is the request: the server still waits for the rest of it.
fn explain_silence(request: &[u8], seconds: f32) -> String {
    let (_, body) = message_parts(request);
    let hint = match parse_head(request) {
        Ok(None) => " The request has no empty line at the end of its headers, so the server may still be waiting for more.".to_owned(),
        Ok(Some(head)) => match head.header("Content-Length").and_then(|value| str::from_utf8(value).ok()?.parse::<usize>().ok()) {
            Some(length) if length > body.len() => {
                format!(
                    " The request says that its body has {length} bytes, but it has {}, so the server may still be waiting.",
                    body.len()
                )
            }
            _ => String::new(),
        },
        Err(_) => String::new(),
    };
    format!("No answer within {seconds} seconds.{hint}")
}

/// The next request, if this is a redirect that may be followed.
fn follow(sent: &Sent, options: &SendOptions, scope: &Scope) -> Option<(Target, Vec<u8>)> {
    let redirects = options.redirects;
    if redirects == Redirects::Never {
        return None;
    }
    let head = parse_head(&sent.head).ok()??;
    let status = head.status().filter(|status| matches!(status, 301 | 302 | 303 | 307 | 308))?;
    let location = str::from_utf8(head.header("Location")?).ok()?;
    let old = parse_head(&sent.request).ok()??;
    let (method, path, version) = old.request()?;
    let (target, path) = resolve(&sent.target, str::from_utf8(path).ok()?, location)?;
    let same = (target.host.eq_ignore_ascii_case(&sent.target.host), target.port, target.tls) == (true, sent.target.port, sent.target.tls);
    let allowed = match redirects {
        Redirects::Never => false,
        // For an AI another port, or the way without TLS, is somebody else: there may be hidden values in the request.
        Redirects::SameHost => same || (!options.confined && target.host.eq_ignore_ascii_case(&sent.target.host)),
        Redirects::InScope => scope.contains(&target.url(&path)),
        Redirects::Always => true,
    };
    if !allowed {
        return None;
    }
    let plain = matches!(status, 301..=303) && method != b"GET" && method != b"HEAD";
    // Nobody knows whether another server speaks it.
    let version = if version == b"HTTP/2" && !same { b"HTTP/1.1" } else { version };
    let line = [if plain { b"GET" } else { method }, b" ", path.as_bytes(), b" ", version].concat();
    let rest =
        sent.request.iter().position(|&byte| byte == b'\n').map(|end| end - usize::from(end > 0 && sent.request[end - 1] == b'\r'))?;
    let mut raw = [&line, &sent.request[rest..]].concat();
    if plain {
        let head = message_parts(&raw).0.len();
        raw.truncate(head);
        for name in ["Content-Length", "Content-Type", "Transfer-Encoding"] {
            raw = remove_header(&raw, name);
        }
    }
    if !same {
        // They were meant for somebody else.
        for name in ["Cookie", "Authorization"] {
            raw = remove_header(&raw, name);
        }
    }
    let address = target.url("/");
    let host = address.split('/').nth(2).unwrap_or_default().to_owned();
    let raw = set_header(&raw, "Host", host.as_bytes());
    if options.confined && stays_inside(scope, &target, &raw).is_err() {
        return None;
    }
    Some((target, raw))
}

/// Where a `Location` leads from here.
fn resolve(from: &Target, path: &str, location: &str) -> Option<(Target, String)> {
    let location = location.split('#').next().unwrap_or_default();
    let absolute = if location.starts_with("//") {
        Some(format!("{}:{location}", if from.tls { "https" } else { "http" }))
    } else {
        location
            .split_once("://")
            .filter(|(scheme, _)| scheme.bytes().all(|byte| byte.is_ascii_alphanumeric()))
            .map(|_| location.to_owned())
    };
    if let Some(address) = absolute {
        let (place, path) = crate::proxy::http::parse_target(address.as_bytes())?;
        let same = place.host.eq_ignore_ascii_case(&from.host);
        let sni = if same { from.sni.clone() } else { None };
        return Some((Target { host: place.host, port: place.port, tls: place.tls, sni }, String::from_utf8(path).ok()?));
    }
    let current = path.split('?').next().unwrap_or("/");
    let joined = match location.as_bytes().first() {
        None => path.to_owned(),
        Some(b'/') => location.to_owned(),
        Some(b'?') => format!("{current}{location}"),
        Some(_) => format!("{}{location}", current.rfind('/').map_or("/", |at| &current[..=at])),
    };
    let (path, query) = joined.split_at(joined.find('?').unwrap_or(joined.len()));
    let mut parts: Vec<&str> = Vec::new();
    let last = path.rsplit('/').next().unwrap_or_default();
    for part in path.split('/').skip(1) {
        match part {
            "." => {}
            ".." => drop(parts.pop()),
            _ => parts.push(part),
        }
    }
    if matches!(last, "." | "..") {
        parts.push("");
    }
    Some((from.clone(), format!("/{}{query}", parts.join("/"))))
}
