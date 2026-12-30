//! HTTP/2 at both ends of the way. In between everything speaks one language: every stream looks like a connection of its own on
//! which messages go as in HTTP/1, with all bodies in chunks, whatever their headers say.

use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};

use bytes::{Bytes, BytesMut};
use h2::client::{ResponseFuture, SendRequest};
use h2::server::SendResponse;
use h2::{Reason, RecvStream, SendStream};
use http::uri::{Authority, PathAndQuery, Scheme};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri};
use semi_http::{Head, parse_head};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, duplex, split};
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::proxy::{Connection, Stream};

/// The end of a body in chunks. A body that has nothing before it is known to be empty at once.
pub(crate) const END: &[u8] = b"0\r\n\r\n";
/// How much may be on its way inside of this program for every message.
const INSIDE: usize = 256 * 1024;
/// How much a server or a client may send before it has to wait. Little would make large downloads slow.
const STREAM_WINDOW: u32 = 4 << 20;
const CONNECTION_WINDOW: u32 = 32 << 20;
const MAX_HEADERS: u32 = 1 << 20;
/// As most servers have it.
const MAX_STREAMS: u32 = 128;
/// These are about a connection of HTTP/1, and not allowed.
const OF_HTTP_1: [&str; 6] = ["connection", "keep-alive", "proxy-connection", "transfer-encoding", "upgrade", "http2-settings"];

/// Why a stream has ended, for those that only see its connection close.
pub(crate) type Trouble = Arc<Mutex<Fate>>;

#[derive(Debug, Default)]
pub(crate) struct Fate {
    pub why: Option<String>,
    /// The server says that it has not looked at the request.
    pub refused: bool,
}

/// A body as it goes inside, with the lines that come after it.
pub(crate) fn in_chunks(body: &[u8], trailers: &[u8]) -> Vec<u8> {
    let size = format!("{:x}\r\n", body.len());
    let body: &[&[u8]] = if body.is_empty() { &[] } else { &[size.as_bytes(), body, b"\r\n"] };
    [body, &[b"0\r\n", trailers, b"\r\n"]].concat().concat()
}

/// A connection to a server that takes many requests at once.
#[derive(Clone)]
pub(crate) struct Session {
    send: SendRequest<Bytes>,
    /// For requests that do not name one.
    authority: String,
    tls: bool,
}

impl Session {
    pub async fn begin(stream: impl Stream + 'static, authority: String, tls: bool) -> Result<Session, String> {
        let mut builder = h2::client::Builder::new();
        builder
            .initial_window_size(STREAM_WINDOW)
            .initial_connection_window_size(CONNECTION_WINDOW)
            .max_header_list_size(MAX_HEADERS)
            .enable_push(false);
        let (send, connection) = builder.handshake(stream).await.map_err(|error| format!("HTTP/2 cannot begin: {error}"))?;
        // It ends when nobody has the session any more.
        tokio::spawn(connection);
        Ok(Session { send, authority, tls })
    }

    /// Whether it still takes requests.
    pub async fn is_open(&self) -> bool {
        self.send.clone().ready().await.is_ok()
    }

    /// Something that looks like a connection for one request after the other.
    pub fn open(&self) -> Connection {
        let (near, far) = duplex(INSIDE);
        let trouble = Trouble::default();
        // Nobody has to read or to write to see that the other end is gone.
        let (here, gone) = oneshot::channel();
        tokio::spawn(run(self.clone(), far, trouble.clone(), gone));
        Connection { stream: Box::new(near), buffer: Vec::new(), http2: Some(trouble), forward: None, _here: Some(here), left: None }
    }
}

async fn run(session: Session, inside: DuplexStream, trouble: Trouble, mut gone: oneshot::Receiver<()>) {
    let (mut read, mut write) = split(inside);
    let mut wire = Wire::default();
    let tell = |text: String| trouble.lock().unwrap_or_else(PoisonError::into_inner).why = Some(text);
    while let Some(head) = wire.head(&mut read).await {
        let request = match to_request(&head, &session) {
            Ok(request) => request,
            Err(text) => return tell(text),
        };
        let empty = wire.is_empty();
        let Ok(mut send) = session.send.clone().ready().await else { return };
        let (response, out) = match send.send_request(request, empty) {
            Ok(both) => both,
            Err(error) => return tell(format!("The request cannot be sent with HTTP/2: {error}")),
        };
        let mut whole = empty;
        let sending = async {
            if !empty {
                whole = upload(&mut wire, &mut read, out).await;
            }
            // Nothing is left to do but to notice when nobody wants the answer any more.
            while wire.more(&mut read).await {}
        };
        let result = tokio::select! {
            biased;
            result = answer(response, &mut write) => result,
            () = sending => return,
            _ = &mut gone => return,
        };
        match result {
            Ok(()) if whole => {}
            Ok(()) => return,
            Err(error) if error.reason() == Some(Reason::REFUSED_STREAM) => {
                trouble.lock().unwrap_or_else(PoisonError::into_inner).refused = true;
                return;
            }
            Err(error) if error.is_go_away() || error.is_io() => return,
            Err(error) => return tell(format!("The server ended the stream: {error}")),
        }
    }
}

/// Tells whether all of it has gone out.
async fn upload(wire: &mut Wire, read: &mut (impl AsyncRead + Unpin), mut out: SendStream<Bytes>) -> bool {
    loop {
        match wire.piece(read).await {
            Some(Piece::Data(data)) => {
                if send_all(&mut out, data).await.is_none() {
                    return false;
                }
            }
            Some(Piece::End(trailers)) if trailers.is_empty() => return out.send_data(Bytes::new(), true).is_ok(),
            Some(Piece::End(trailers)) => return out.send_trailers(trailers).is_ok(),
            None => return false,
        }
    }
}

async fn send_all(out: &mut SendStream<Bytes>, mut data: Bytes) -> Option<()> {
    while !data.is_empty() {
        out.reserve_capacity(data.len());
        let room = poll_fn(|task| out.poll_capacity(task)).await?.ok()?;
        out.send_data(data.split_to(room.min(data.len())), false).ok()?;
    }
    Some(())
}

/// Hands on what the server says. What goes wrong inside only means that nobody listens any more.
async fn answer(response: ResponseFuture, inside: &mut (impl AsyncWrite + Unpin)) -> Result<(), h2::Error> {
    let (parts, body) = response.await?.into_parts();
    let status = parts.status;
    let mut text = format!("HTTP/2 {} {}\r\n", status.as_str(), status.canonical_reason().unwrap_or_default()).into_bytes();
    write_headers(&mut text, &parts.headers);
    text.extend(b"\r\n");
    download(text, body, inside).await
}

/// A head and the body that comes after it.
async fn download(mut text: Vec<u8>, mut body: RecvStream, inside: &mut (impl AsyncWrite + Unpin)) -> Result<(), h2::Error> {
    if body.is_end_stream() {
        text.extend(END);
        let _ = inside.write_all(&text).await;
        return Ok(());
    }
    let _ = inside.write_all(&text).await;
    while let Some(data) = body.data().await {
        let data = data?;
        if !data.is_empty() {
            let size = format!("{:x}\r\n", data.len());
            let _ = inside.write_all(&[size.as_bytes(), &data, b"\r\n"].concat()).await;
        }
        let _ = body.flow_control().release_capacity(data.len());
    }
    let mut end = b"0\r\n".to_vec();
    if let Some(trailers) = body.trailers().await? {
        write_headers(&mut end, &trailers);
    }
    end.extend(b"\r\n");
    let _ = inside.write_all(&end).await;
    Ok(())
}

fn write_headers(text: &mut Vec<u8>, headers: &HeaderMap) {
    let mut cookies = false;
    for (name, value) in headers {
        if name == http::header::COOKIE {
            // They come in pieces, to be packed better. Everybody else knows them as one.
            if !std::mem::replace(&mut cookies, true) {
                let all: Vec<_> = headers.get_all(name).iter().map(HeaderValue::as_bytes).collect();
                text.extend([b"cookie: ", all.join(&b"; "[..]).as_slice(), b"\r\n"].concat());
            }
            continue;
        }
        text.extend([name.as_str().as_bytes(), b": ", value.as_bytes(), b"\r\n"].concat());
    }
}

fn to_headers<'a>(fields: impl Iterator<Item = (&'a [u8], &'a [u8])>) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    for (name, value) in fields {
        let shown = String::from_utf8_lossy(name).into_owned();
        let name = HeaderName::from_bytes(name).map_err(|_| format!("HTTP/2 does not allow a header called {shown:?}"))?;
        if OF_HTTP_1.contains(&name.as_str()) || (name == "te" && !value.eq_ignore_ascii_case(b"trailers")) {
            continue;
        }
        let value = HeaderValue::from_bytes(value).map_err(|_| format!("HTTP/2 does not allow this value of {shown}"))?;
        headers.append(name, value);
    }
    Ok(headers)
}

fn to_request(head: &Head, session: &Session) -> Result<Request<()>, String> {
    let (method, target, _) = head.request().ok_or("This is not a request")?;
    let host = head.header("Host").map_or(session.authority.as_bytes(), |host| host);
    let mut uri = http::uri::Parts::default();
    uri.scheme = Some(if session.tls { Scheme::HTTPS } else { Scheme::HTTP });
    uri.authority = Some(Authority::try_from(host).map_err(|_| "HTTP/2 needs a valid host")?);
    uri.path_and_query = Some(PathAndQuery::try_from(target).map_err(|_| "HTTP/2 does not allow this path. Encode what is special in it")?);
    let mut request = Request::new(());
    *request.method_mut() = Method::from_bytes(method).map_err(|_| "HTTP/2 does not allow this method")?;
    *request.uri_mut() = Uri::from_parts(uri).map_err(|error| error.to_string())?;
    *request.version_mut() = http::Version::HTTP_2;
    *request.headers_mut() = to_headers(head.fields().filter(|(name, _)| !name.eq_ignore_ascii_case(b"host")))?;
    Ok(request)
}

/// Serves a client. `handle` gets every stream as a connection with one request.
pub(crate) async fn serve<Handler: Future<Output = ()> + Send + 'static>(stream: impl Stream, handle: impl Fn(Connection) -> Handler) {
    let mut builder = h2::server::Builder::new();
    builder
        .initial_window_size(STREAM_WINDOW)
        .initial_connection_window_size(CONNECTION_WINDOW)
        .max_header_list_size(MAX_HEADERS)
        .max_concurrent_streams(MAX_STREAMS);
    let Ok(mut connection) = builder.handshake::<_, Bytes>(stream).await else { return };
    let mut streams = JoinSet::new();
    loop {
        tokio::select! {
            next = connection.accept() => match next {
                Some(Ok((request, respond))) => {
                    let (near, far) = duplex(INSIDE);
                    let (here, left) = oneshot::channel();
                    let near = Connection { stream: Box::new(near), buffer: Vec::new(), http2: Some(Trouble::default()), forward: None, _here: None, left: Some(left) };
                    let handled = handle(near);
                    streams.spawn(async move {
                        let exchanged = async move {
                            exchange(request, respond, far).await;
                            drop(here);
                        };
                        tokio::join!(handled, exchanged);
                    });
                }
                _ => return,
            },
            Some(_) = streams.join_next() => {}
        }
    }
}

/// A request goes in, and its response comes out.
async fn exchange(request: Request<RecvStream>, mut respond: SendResponse<Bytes>, inside: DuplexStream) {
    let (mut read, mut write) = split(inside);
    let (parts, body) = request.into_parts();
    let target = parts.uri.path_and_query().map_or("/", PathAndQuery::as_str);
    let mut text = format!("{} {target} HTTP/2\r\n", parts.method).into_bytes();
    if let Some(authority) = parts.uri.authority() {
        text.extend(format!("host: {authority}\r\n").as_bytes());
    }
    write_headers(&mut text, &parts.headers);
    text.extend(b"\r\n");

    let mut wire = Wire::default();
    let sending = async {
        // Afterwards the other side has to stay open, or it would seem that the client has left.
        if download(text, body, &mut write).await.is_ok() {
            std::future::pending::<()>().await;
        }
    };
    let finished = {
        let receiving = reply(&mut wire, &mut read, &mut respond);
        tokio::select! {
            finished = receiving => finished,
            () = sending => return,
        }
    };
    if !finished {
        respond.send_reset(Reason::INTERNAL_ERROR);
    }
}

/// Tells whether the client got all of a response. Ends early when the client does not want it any more.
async fn reply(wire: &mut Wire, read: &mut (impl AsyncRead + Unpin), respond: &mut SendResponse<Bytes>) -> bool {
    let head = loop {
        let next = tokio::select! {
            head = wire.head(read) => head,
            _ = poll_fn(|task| respond.poll_reset(task)) => return true,
        };
        match next {
            Some(head) if head.status().is_some_and(|status| status < 200) => {}
            Some(head) => break head,
            None => return false,
        }
    };
    let mut response = Response::new(());
    // Somebody may have written something strange by hand.
    let (Some(Ok(status)), Ok(headers)) = (head.status().map(StatusCode::from_u16), to_headers(head.fields())) else { return false };
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    let empty = wire.is_empty();
    let Ok(mut out) = respond.send_response(response, empty) else { return false };
    if empty {
        return true;
    }
    loop {
        let piece = tokio::select! {
            piece = wire.piece(read) => piece,
            _ = poll_fn(|task| out.poll_reset(task)) => return true,
        };
        match piece {
            Some(Piece::Data(data)) => {
                if send_all(&mut out, data).await.is_none() {
                    return true; // It has left.
                }
            }
            Some(Piece::End(trailers)) if trailers.is_empty() => return out.send_data(Bytes::new(), true).is_ok(),
            Some(Piece::End(trailers)) => return out.send_trailers(trailers).is_ok(),
            None => {
                out.send_reset(Reason::INTERNAL_ERROR);
                return true;
            }
        }
    }
}

enum Piece {
    Data(Bytes),
    End(HeaderMap),
}

/// Reads what goes inside.
#[derive(Default)]
struct Wire {
    buffer: BytesMut,
    /// How much of the current chunk is still to come, with the line end after it.
    left: usize,
}

impl Wire {
    async fn more(&mut self, read: &mut (impl AsyncRead + Unpin)) -> bool {
        self.buffer.reserve(64 * 1024);
        matches!(read.read_buf(&mut self.buffer).await, Ok(1..))
    }

    async fn head(&mut self, read: &mut (impl AsyncRead + Unpin)) -> Option<Head> {
        loop {
            if let Some(head) = parse_head(&self.buffer).ok()? {
                let _ = self.buffer.split_to(head.raw().len());
                return Some(head);
            }
            if !self.more(read).await {
                return None;
            }
        }
    }

    /// Whether the body after a head is known to be empty.
    fn is_empty(&mut self) -> bool {
        let empty = self.buffer.starts_with(END);
        if empty {
            let _ = self.buffer.split_to(END.len());
        }
        empty
    }

    async fn line(&mut self, read: &mut (impl AsyncRead + Unpin)) -> Option<Bytes> {
        loop {
            if let Some(end) = self.buffer.iter().position(|&byte| byte == b'\n') {
                return Some(self.buffer.split_to(end + 1).freeze());
            }
            if !self.more(read).await {
                return None;
            }
        }
    }

    async fn piece(&mut self, read: &mut (impl AsyncRead + Unpin)) -> Option<Piece> {
        loop {
            if self.left > 2 {
                if self.buffer.is_empty() && !self.more(read).await {
                    return None;
                }
                let size = (self.left - 2).min(self.buffer.len());
                self.left -= size;
                return Some(Piece::Data(self.buffer.split_to(size).freeze()));
            }
            if self.left > 0 {
                self.line(read).await?;
                self.left = 0;
            }
            let line = self.line(read).await?;
            let size = usize::from_str_radix(str::from_utf8(line.trim_ascii()).ok()?, 16).ok()?;
            if size > 0 {
                self.left = size.checked_add(2)?;
                continue;
            }
            let mut fields = Vec::new();
            loop {
                let line = self.line(read).await?;
                if line.trim_ascii().is_empty() {
                    let split = |line: &Bytes| {
                        let colon = line.iter().position(|&byte| byte == b':')?;
                        Some((line.slice(..colon), line.slice_ref(line[colon + 1..].trim_ascii())))
                    };
                    let fields: Vec<_> = fields.iter().filter_map(split).collect();
                    let trailers = to_headers(fields.iter().map(|(name, value)| (&name[..], &value[..])));
                    return Some(Piece::End(trailers.unwrap_or_default()));
                }
                fields.push(line);
            }
        }
    }
}
