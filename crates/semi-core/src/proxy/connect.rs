//! The way to a server.

use std::io;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::{Connection, Stream};
use crate::http2::Session;
use crate::tls::{CONNECT_TIMEOUT, Offer, TlsError, TlsInfo, connect_tls_as};

/// How long an address may take before the next one is tried beside it.
const HEAD_START: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// A name or an address without brackets.
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

impl Place {
    pub fn url(&self, target: &[u8]) -> String {
        crate::store::url(self.tls, &self.host, self.port, &String::from_utf8_lossy(target))
    }
}

impl Place {
    /// As it stands in the address of a request, without a port that everybody knows.
    fn authority(&self) -> String {
        self.url(b"/").split('/').nth(2).unwrap_or_default().to_owned()
    }
}

pub(crate) struct Server {
    pub connection: Connection,
    pub place: Place,
    pub ip: String,
    pub tls: Option<TlsInfo>,
    /// For more requests at the same time, if it speaks HTTP/2.
    pub session: Option<Session>,
}

/// `sni` is the name in the TLS handshake if it is not the host, or empty for none.
pub(crate) async fn connect(place: &Place, sni: Option<&str>, offer: Offer) -> Result<Server, String> {
    let stream = connect_tcp(&place.host, place.port).await?;
    let ip = stream.peer_addr().map_or(String::new(), |addr| addr.ip().to_canonical().to_string());
    let (stream, tls): (Box<dyn Stream>, _) = if place.tls {
        let secured = connect_tls_as(stream, sni.unwrap_or(&place.host), offer).await;
        let (stream, info) = secured.map_err(|error| match error {
            TlsError::Handshake(why) if offer == Offer::Http2 && why.contains("no application protocol") => NO_HTTP2.into(),
            error => error.to_string(),
        })?;
        (Box::new(stream), Some(info))
    } else {
        (Box::new(stream), None)
    };
    // Without TLS nobody chooses, and both have to know before.
    let http2 = tls.as_ref().map_or(offer == Offer::Http2, |info| info.http2);
    if offer == Offer::Http2 && !http2 {
        return Err(NO_HTTP2.into());
    }
    let place = place.clone();
    if http2 {
        let session = Session::begin(stream, place.authority(), place.tls).await?;
        return Ok(Server { connection: session.open(), place, ip, tls, session: Some(session) });
    }
    Ok(Server { connection: Connection { stream, buffer: Vec::new(), http2: None }, place, ip, tls, session: None })
}

const NO_HTTP2: &str = "The server does not speak HTTP/2. Change HTTP/2 in the first line to HTTP/1.1 to send it with that";

/// The one connection to a server that all streams of a client share.
pub(crate) struct Shared {
    place: Place,
    server: Mutex<Option<Known>>,
}

struct Known {
    session: Session,
    ip: String,
    tls: Option<TlsInfo>,
}

impl Shared {
    pub fn new(server: Server) -> Shared {
        let Server { place, ip, tls, session, .. } = server;
        Shared { place, server: Mutex::new(session.map(|session| Known { session, ip, tls })) }
    }

    /// Something to send a request on, and whether it was there already. If it was closed, there is a new one.
    pub async fn server(&self) -> Result<(Server, bool), String> {
        let mut server = self.server.lock().await;
        let reused = match &*server {
            Some(known) => known.session.is_open().await,
            None => false,
        };
        if !reused {
            *server = None;
            let Server { ip, tls, session, .. } = connect(&self.place, None, Offer::Http2).await?;
            *server = session.map(|session| Known { session, ip, tls });
        }
        let Some(Known { session, ip, tls }) = &*server else { return Err(NO_HTTP2.into()) };
        let connection = session.open();
        Ok((Server { connection, place: self.place.clone(), ip: ip.clone(), tls: tls.clone(), session: None }, reused))
    }
}

pub(crate) async fn connect_tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    match timeout(CONNECT_TIMEOUT, first_that_answers(host, port)).await {
        Ok(Ok(stream)) => {
            let _ = stream.set_nodelay(true);
            Ok(stream)
        }
        Ok(Err(reason)) => Err(reason),
        Err(_) => Err(format!("No answer within {} seconds", CONNECT_TIMEOUT.as_secs())),
    }
}

/// Many hosts have addresses of both kinds, and often one of them does not work.
async fn first_that_answers(host: &str, port: u16) -> Result<TcpStream, String> {
    let unknown = |_| format!("The name {host} could not be resolved");
    let (six, four): (Vec<_>, Vec<_>) = tokio::net::lookup_host((host, port)).await.map_err(unknown)?.partition(|addr| addr.is_ipv6());
    let longest = six.len().max(four.len());
    let mut waiting = (0..longest).flat_map(|i| [six.get(i), four.get(i)]).flatten().copied().collect::<Vec<_>>().into_iter();

    let mut attempts = JoinSet::new();
    let mut last = format!("The name {host} has no address");
    loop {
        let more = if let Some(addr) = waiting.next() {
            attempts.spawn(TcpStream::connect(addr));
            waiting.len() > 0
        } else {
            false
        };
        let ended = if more {
            match timeout(HEAD_START, attempts.join_next()).await {
                Ok(ended) => ended,
                Err(_) => continue,
            }
        } else {
            attempts.join_next().await
        };
        match ended {
            Some(Ok(Ok(stream))) => return Ok(stream),
            Some(Ok(Err(error))) => last = explain(&error),
            Some(Err(_)) => {}
            None => return Err(last),
        }
    }
}

pub(crate) fn explain(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::ConnectionRefused => "The server refused the connection".into(),
        io::ErrorKind::TimedOut => "The server did not answer".into(),
        io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionAborted => {
            "The server closed the connection".into()
        }
        _ => error.to_string(),
    }
}
