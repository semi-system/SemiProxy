//! The way to a server.

use std::io;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::Connection;
use crate::tls::{CONNECT_TIMEOUT, TlsInfo, connect_tls_as};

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

pub(crate) struct Server {
    pub connection: Connection,
    pub place: Place,
    pub ip: String,
    pub tls: Option<TlsInfo>,
}

pub(crate) async fn connect(place: &Place) -> Result<Server, String> {
    connect_as(place, None).await
}

/// `sni` is the name in the TLS handshake if it is not the host, or empty for none.
pub(crate) async fn connect_as(place: &Place, sni: Option<&str>) -> Result<Server, String> {
    let stream = connect_tcp(&place.host, place.port).await?;
    let ip = stream.peer_addr().map_or(String::new(), |addr| addr.ip().to_canonical().to_string());
    let (connection, tls) = if place.tls {
        let (stream, info) = connect_tls_as(stream, sni.unwrap_or(&place.host)).await.map_err(|error| error.to_string())?;
        (Connection::new(stream), Some(info))
    } else {
        (Connection::new(stream), None)
    };
    Ok(Server { connection, place: place.clone(), ip, tls })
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
