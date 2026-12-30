//! Listens for browsers and hands on what they ask for, byte by byte, while the store keeps a copy.

pub(crate) mod connect;
pub(crate) mod http;
mod tunnel;

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, PoisonError, RwLock};

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};

use crate::ca::CertAuthority;
use crate::store::Store;

#[derive(Debug, Clone, Default)]
pub struct ProxyConfig {
    pub listen: Vec<SocketAddr>,
    /// Hosts whose TLS is not opened: a name, or `*.` and a name for everything below it.
    pub passthrough: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenResult {
    pub wanted: SocketAddr,
    /// Where it listens now, or why it does not.
    pub bound: Result<SocketAddr, String>,
}

pub struct Proxy {
    context: Arc<Context>,
    stop: watch::Sender<bool>,
    listeners: Vec<JoinHandle<()>>,
}

pub(crate) struct Context {
    store: Arc<Store>,
    ca: Arc<CertAuthority>,
    passthrough: RwLock<Vec<String>>,
}

pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// One end of the way, with what has been read from it and not been used yet.
pub(crate) struct Connection {
    pub(crate) stream: Box<dyn Stream>,
    pub(crate) buffer: Vec<u8>,
}

impl Connection {
    fn new(stream: impl Stream + 'static) -> Connection {
        Connection { stream: Box::new(stream), buffer: Vec::new() }
    }
}

impl Proxy {
    /// Starts everything that can be started. A port that is taken does not keep the others from working.
    pub async fn start(config: ProxyConfig, store: Arc<Store>, ca: Arc<CertAuthority>) -> (Proxy, Vec<ListenResult>) {
        let context = Arc::new(Context { store, ca, passthrough: RwLock::new(config.passthrough) });
        let (stop, stopped) = watch::channel(false);
        let mut listeners = Vec::new();
        let mut results = Vec::new();
        for wanted in config.listen {
            let bound = match TcpListener::bind(wanted).await.and_then(|listener| Ok((listener.local_addr()?, listener))) {
                Ok((addr, listener)) => {
                    listeners.push(tokio::spawn(accept(listener, context.clone(), stopped.clone())));
                    Ok(addr)
                }
                Err(error) => Err(why_not(wanted, &error)),
            };
            results.push(ListenResult { wanted, bound });
        }
        (Proxy { context, stop, listeners }, results)
    }

    /// For connections from now on.
    pub fn set_passthrough(&self, hosts: Vec<String>) {
        *self.context.passthrough.write().unwrap_or_else(PoisonError::into_inner) = hosts;
    }

    /// Ends every connection. What was running is kept as aborted.
    pub async fn stop(mut self) {
        let _ = self.stop.send(true);
        for listener in self.listeners.drain(..) {
            let _ = listener.await;
        }
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        for listener in &self.listeners {
            listener.abort();
        }
    }
}

fn why_not(wanted: SocketAddr, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::AddrInUse => format!("Port {} is already in use", wanted.port()),
        io::ErrorKind::AddrNotAvailable => format!("This computer does not have the address {}", wanted.ip()),
        _ => format!("Port {} cannot be used: {error}", wanted.port()),
    }
}

async fn accept(listener: TcpListener, context: Arc<Context>, mut stopped: watch::Receiver<bool>) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = stopped.changed() => break,
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let _ = stream.set_nodelay(true);
                    connections.spawn(http::serve(context.clone(), Connection::new(stream), http::Via::Proxy));
                }
                // Too many open files, for example. Asking again at once would only keep the computer busy.
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            },
        }
    }
    connections.shutdown().await;
}
