//! What a browser does for HTTPS: it asks for a connection to a server, and then speaks through it as if the proxy were not there.

use std::io;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::task::{Context as Task, Poll};
use std::time::Duration;

use openssl::ssl::Ssl;
use semi_http::Head;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::time::timeout;
use tokio_openssl::SslStream;

use super::client_hello::{self, Hello};
use super::connect::{Place, Shared, connect, connect_tcp};
use super::http::{Record, Via, copy_both, parse_authority, read_more, refuse, serve};
use super::upstream::names;
use super::{Connection, Context, Stream};
use crate::http2;
use crate::store::State;
use crate::tls::{CONNECT_TIMEOUT, Offer, reason};

/// How long only the client is listened to. In some protocols the server is the first to speak, but nearly never.
const PATIENCE: Duration = Duration::from_millis(500);
/// The first byte of every TLS connection.
const HANDSHAKE: u8 = 0x16;

/// In a box, because serving opens a tunnel and that serves again: such a future would contain itself otherwise.
pub(crate) fn open(context: Arc<Context>, client: Connection, head: Head) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(run(context, client, head))
}

async fn run(context: Arc<Context>, mut client: Connection, head: Head) {
    let (_, target, _) = head.request().unwrap_or_default();
    // Without a port nobody knows what is meant.
    let Some((host, port)) = parse_authority(target, 0).filter(|(_, port)| *port != 0) else {
        return refuse(client, "400 Bad Request", "This is not a request for a proxy", "CONNECT needs a host and a port.").await;
    };
    let mut place = Place { host, port, tls: false };
    if is_passed_through(&context, &place.host) {
        // Before it is confirmed, so that the client learns if it does not work.
        match connect_tcp(&place.host, place.port, &context.route()).await {
            Ok(server) => {
                if confirm(&mut client).await {
                    copy_both(&mut client, &mut Connection::new(server)).await;
                }
            }
            Err(why) => {
                Record::begin(&context.store, &place, &head).await.end(State::Failed, Some(why.clone())).await;
                refuse(client, "502 Bad Gateway", &format!("No answer from {}", place.host), &why).await;
            }
        }
        return;
    }
    if !confirm(&mut client).await {
        return;
    }
    if client.buffer.is_empty() {
        match timeout(PATIENCE, read_more(&mut client.stream, &mut client.buffer)).await {
            Ok(0) => return, // It only wanted to be connected already, as browsers often do.
            Ok(_) => {}
            Err(_) => match first_to_speak(&context, &mut client, &place).await {
                Speaker::Client => {}
                Speaker::Nobody => return,
                Speaker::Server(mut server) => {
                    let record = Record::begin(&context.store, &place, &head).await;
                    copy_both(&mut client, &mut server).await;
                    return record.end(State::Done, None).await;
                }
            },
        }
    }
    match client.buffer.first() {
        Some(&HANDSHAKE) => {
            place.tls = true;
            // The client gets what the server speaks, so that both sides always speak the same.
            let http2 = context.http2.load(Ordering::Relaxed) && wants_http2(&mut client).await;
            // If it cannot be reached, the client is told once it has asked for something.
            let server = if http2 { connect(&place, None, Offer::Both, &context.route(), false).await.ok() } else { None };
            let http2 = server.as_ref().is_some_and(|server| server.session.is_some());
            match accept(&context, client, &place.host, http2).await {
                Ok((client, true)) if let Some(server) = server => {
                    let shared = Arc::new(Shared::new(server));
                    let handle = |stream| serve(context.clone(), stream, Via::Stream(shared.clone(), place.clone()), None);
                    http2::serve(client.stream, handle).await;
                }
                Ok((client, _)) => serve(context, client, Via::Tunnel(place), server.filter(|server| server.session.is_none())).await,
                Err(Refused { silent: true, .. }) if context.was_spare(&place.host).await => {}
                Err(Refused { why, .. }) => Record::begin(&context.store, &place, &head).await.end(State::Failed, Some(why)).await,
            }
        }
        Some(b'A'..=b'Z') => serve(context, client, Via::Tunnel(place), None).await,
        _ => {
            let record = Record::begin(&context.store, &place, &head).await;
            match connect_tcp(&place.host, place.port, &context.route()).await {
                Ok(server) => {
                    copy_both(&mut client, &mut Connection::new(server)).await;
                    record.end(State::Done, None).await;
                }
                Err(why) => record.end(State::Failed, Some(why)).await,
            }
        }
    }
}

/// Reads all of what the client says first, and leaves it in the buffer.
async fn wants_http2(client: &mut Connection) -> bool {
    let read = async {
        loop {
            match client_hello::read(&client.buffer) {
                Hello::Known { http2 } => return http2,
                Hello::Strange => return false,
                Hello::Unfinished if read_more(&mut client.stream, &mut client.buffer).await == 0 => return false,
                Hello::Unfinished => {}
            }
        }
    };
    timeout(CONNECT_TIMEOUT, read).await.unwrap_or(false)
}

enum Speaker {
    Client,
    Server(Connection),
    Nobody,
}

/// A client may just be slow, so its silence alone does not tell anything about the protocol.
async fn first_to_speak(context: &Context, client: &mut Connection, place: &Place) -> Speaker {
    // If the server cannot be reached, the client learns that once it has said what it wants.
    let mut server = connect_tcp(&place.host, place.port, &context.route()).await.ok().map(Connection::new);
    let answer = async {
        if let Some(server) = &mut server
            && read_more(&mut server.stream, &mut server.buffer).await > 0
        {
            return;
        }
        // It is not there, or did not want to wait any longer. There will be another connection when there is something to say.
        std::future::pending().await
    };
    let from_client = tokio::select! {
        biased;
        size = read_more(&mut client.stream, &mut client.buffer) => Some(size),
        () = answer => None,
    };
    match (from_client, server) {
        (Some(1..), _) => Speaker::Client,
        (None, Some(server)) => Speaker::Server(server),
        _ => Speaker::Nobody,
    }
}

fn is_passed_through(context: &Context, host: &str) -> bool {
    names(&context.passthrough.read().unwrap_or_else(PoisonError::into_inner), host)
}

async fn confirm(client: &mut Connection) -> bool {
    client.stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await.is_ok() && client.stream.flush().await.is_ok()
}

/// Why TLS with a client did not begin.
struct Refused {
    why: String,
    /// It has gone without saying anything.
    silent: bool,
}

impl From<String> for Refused {
    fn from(why: String) -> Refused {
        Refused { why, silent: false }
    }
}

/// Speaks TLS with the client in place of the host. Tells whether they have agreed on HTTP/2.
async fn accept(context: &Context, client: Connection, host: &str, http2: bool) -> Result<(Connection, bool), Refused> {
    let failed = |error: openssl::error::ErrorStack| Refused::from(format!("No certificate could be made for {host}: {error}"));
    let acceptor = context.ca.acceptor(host, http2).map_err(failed)?;
    let ssl = Ssl::new(acceptor.context()).map_err(failed)?;
    let mut stream = SslStream::new(ssl, Rewound { before: client.buffer, stream: client.stream }).map_err(failed)?;
    match timeout(CONNECT_TIMEOUT, Pin::new(&mut stream).accept()).await {
        Ok(Ok(())) => {
            let agreed = stream.ssl().selected_alpn_protocol() == Some(b"h2");
            context.welcome(host);
            Ok((Connection::new(stream), agreed))
        }
        // Some say nothing, and sometimes what they say is lost with the connection.
        Ok(Err(error)) if error.ssl_error().is_none() || reason(&error).contains("unexpected eof") => {
            let why = "The client closed the connection during the TLS handshake. Maybe it does not accept the certificate of SemiProxy";
            Err(Refused { why: why.into(), silent: true })
        }
        Ok(Err(error)) => {
            let why = reason(&error);
            let refused = why.contains("alert") && (why.contains("certificate") || why.contains("unknown ca"));
            let why = if refused {
                format!("The client did not accept the certificate of SemiProxy ({why})")
            } else {
                format!("The TLS handshake with the client failed: {why}")
            };
            Err(why.into())
        }
        Err(_) => Err("The TLS handshake with the client took too long".to_owned().into()),
    }
}

/// A stream that starts again with what has been read from it already.
struct Rewound {
    before: Vec<u8>,
    stream: Box<dyn Stream>,
}

impl AsyncRead for Rewound {
    fn poll_read(mut self: Pin<&mut Self>, task: &mut Task<'_>, out: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if self.before.is_empty() {
            return Pin::new(&mut self.stream).poll_read(task, out);
        }
        let size = self.before.len().min(out.remaining());
        out.put_slice(&self.before[..size]);
        self.before.drain(..size);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Rewound {
    fn poll_write(mut self: Pin<&mut Self>, task: &mut Task<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(task, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, task: &mut Task<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(task)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, task: &mut Task<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(task)
    }
}
