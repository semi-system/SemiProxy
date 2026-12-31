//! The door: a small HTTP server for programs on this computer that know the token. No website gets in.

use std::sync::Arc;
use std::time::Duration;

use semi_http::{BodyReader, Head, parse_head, request_framing};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::time::timeout;

use crate::bridge;
use crate::protocol::{Answer, Protocol};
use crate::stopped;

/// Nobody has to say more than this at once.
const LARGEST: usize = 16 << 20;
/// How long a connection may be silent.
const PATIENCE: Duration = Duration::from_secs(120);

pub(crate) async fn serve(mut stream: TcpStream, port: u16, token: Arc<str>, protocol: Arc<Protocol>, mut stop: watch::Receiver<bool>) {
    let _ = stream.set_nodelay(true);
    let mut buffer = Vec::new();
    loop {
        let request = tokio::select! {
            request = timeout(PATIENCE, read(&mut stream, &mut buffer)) => request,
            () = stopped(&mut stop) => return,
        };
        let Ok(Some((head, body))) = request else { return };
        let (status, text) = match check(&head, port, &token) {
            Err((status @ "200 OK", proof)) => (status, proof),
            Err((status, why)) => (status, format!(r#"{{"error":"{why}"}}"#)),
            // Whatever has begun ends by itself soon after the server is told to stop. Until then it uses the engine.
            Ok(()) => match protocol.answer(&head, &body).await {
                Answer::Nothing => ("202 Accepted", String::new()),
                Answer::Fine(text) => ("200 OK", text),
                Answer::Wrong(status, text) => (status, text),
            },
        };
        let kind = if text.is_empty() { "" } else { "Content-Type: application/json\r\n" };
        let challenge = if status.starts_with("401") { "WWW-Authenticate: Bearer\r\n" } else { "" };
        let head = format!("HTTP/1.1 {status}\r\n{kind}{challenge}Content-Length: {}\r\nCache-Control: no-store\r\n\r\n", text.len());
        if stream.write_all(&[head.as_bytes(), text.as_bytes()].concat()).await.is_err() || stream.flush().await.is_err() {
            return;
        }
    }
}

async fn read(stream: &mut TcpStream, buffer: &mut Vec<u8>) -> Option<(Head, Vec<u8>)> {
    let head = loop {
        if let Some(head) = parse_head(buffer).ok()? {
            buffer.drain(..head.raw().len());
            break head;
        }
        buffer.reserve(16 * 1024);
        if stream.read_buf(buffer).await.ok()? == 0 {
            return None;
        }
    };
    if head.header("Expect").is_some() {
        stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await.ok()?;
    }
    let mut reader = BodyReader::new(request_framing(&head).ok()?);
    let mut body = Vec::new();
    loop {
        let progress = reader.feed(buffer, &mut body).ok()?;
        buffer.drain(..progress.consumed);
        if progress.done {
            return Some((head, body));
        }
        if body.len() > LARGEST || stream.read_buf(buffer).await.ok()? == 0 {
            return None;
        }
    }
}

/// A page in a browser can send requests to this computer as well, and with a trick under the name of its own site.
fn check(head: &Head, port: u16, token: &str) -> Result<(), (&'static str, String)> {
    let local = |authority: &str| {
        let host = authority.strip_suffix(&format!(":{port}")).unwrap_or(authority);
        matches!(host, "127.0.0.1" | "localhost" | "[::1]")
    };
    let text = |name| head.header(name).map(|value| String::from_utf8_lossy(value).to_ascii_lowercase());
    if text("Host").is_none_or(|host| !local(&host)) {
        return Err(("403 Forbidden", "This is only for programs on this computer".into()));
    }
    if let Some(origin) = text("Origin") {
        let host = origin.strip_prefix("http://").unwrap_or_default();
        // Tools with a page of their own run on this computer, on another port.
        let host = host.rsplit_once(':').map_or(host, |(host, _)| host);
        if !local(host) {
            return Err(("403 Forbidden", "Websites have no access".into()));
        }
    }
    let (method, target, _) = head.request().unwrap_or_default();
    if method == b"GET" && target == b"/proof" {
        return match text("X-Question").filter(|question| question.len() >= 32) {
            Some(question) => Err(("200 OK", bridge::proof(token, &question))),
            None => Err(("400 Bad Request", "A question is missing".into())),
        };
    }
    let given = head
        .header("Authorization")
        .and_then(|value| value.get(..7).filter(|kind| kind.eq_ignore_ascii_case(b"bearer ")).map(|_| &value[7..]));
    let fine = given.is_some_and(|given| {
        // As long for a token that is nearly right as for any other.
        given.len() == token.len() && openssl::memcmp::eq(given, token.as_bytes())
    });
    if !fine {
        return Err(("401 Unauthorized", "The token is missing or wrong. It is in the settings of SemiProxy".into()));
    }
    if target.split(|&byte| byte == b'?').next() != Some(b"/mcp") {
        return Err(("404 Not Found", "The address is /mcp".into()));
    }
    if method != b"POST" {
        return Err(("405 Method Not Allowed", "Only POST".into()));
    }
    Ok(())
}
