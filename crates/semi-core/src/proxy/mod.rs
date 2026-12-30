//! Listens for browsers and hands on what they ask for, byte by byte, while the store keeps a copy.

mod client_hello;
pub(crate) mod connect;
pub(crate) mod http;
pub mod intercept;
mod tunnel;
pub mod upstream;

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};

use self::intercept::Interceptor;
use self::upstream::{Forward, Route};
use crate::ca::CertAuthority;
use crate::http2::{Trouble, in_chunks};
use crate::store::Store;

#[derive(Debug, Clone)]
pub struct ProxyConfig {
    pub listen: Vec<SocketAddr>,
    /// Hosts whose TLS is not opened: a name, or `*.` and a name for everything below it.
    pub passthrough: Vec<String>,
    /// Whether HTTP/2 is spoken with those that can.
    pub http2: bool,
    /// Through this the servers are reached.
    pub upstream: Route,
}

impl Default for ProxyConfig {
    fn default() -> ProxyConfig {
        ProxyConfig { listen: Vec::new(), passthrough: Vec::new(), http2: true, upstream: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenResult {
    pub wanted: SocketAddr,
    /// Where it listens now, or why it does not.
    pub bound: Result<SocketAddr, String>,
}

pub struct Proxy {
    context: Arc<Context>,
    listeners: Vec<Listener>,
    /// Those that take nobody new any more, but still have connections.
    retired: Vec<Listener>,
}

struct Listener {
    result: ListenResult,
    phase: watch::Sender<Phase>,
    /// Whether it has let go of its port.
    released: watch::Receiver<bool>,
    task: JoinHandle<()>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    /// Nobody new, but whoever is there may stay.
    Closed,
    Stopped,
}

/// What the proxy works with, and others as well.
#[derive(Clone)]
pub struct Services {
    pub store: Arc<Store>,
    pub ca: Arc<CertAuthority>,
    pub interceptor: Arc<Interceptor>,
}

pub(crate) struct Context {
    store: Arc<Store>,
    ca: Arc<CertAuthority>,
    interceptor: Arc<Interceptor>,
    passthrough: RwLock<Vec<String>>,
    http2: AtomicBool,
    upstream: RwLock<Route>,
    /// When a client has last begun TLS with a host, and all went well.
    welcomed: Mutex<HashMap<String, Instant>>,
}

/// A browser may open a second connection and drop it when the first one works. After this long it was not meant like that.
const SPARE: Duration = Duration::from_secs(1);

impl Context {
    fn welcome(&self, host: &str) {
        let mut welcomed = self.welcomed.lock().unwrap_or_else(PoisonError::into_inner);
        if welcomed.len() > 10_000 {
            welcomed.clear();
        }
        welcomed.insert(host.to_owned(), Instant::now());
    }

    /// Whether others get on with this host, shortly before or after a connection was dropped without a word.
    async fn was_spare(&self, host: &str) -> bool {
        tokio::time::sleep(SPARE).await;
        let welcomed = self.welcomed.lock().unwrap_or_else(PoisonError::into_inner);
        welcomed.get(host).is_some_and(|last| last.elapsed() < Duration::from_secs(10))
    }

    fn route(&self) -> Route {
        self.upstream.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// One end of the way, with what has been read from it and not been used yet.
pub(crate) struct Connection {
    pub(crate) stream: Box<dyn Stream>,
    pub(crate) buffer: Vec<u8>,
    /// Set if it is a stream of HTTP/2, where bodies always are in chunks. What went wrong with it can be read here.
    pub(crate) http2: Option<Trouble>,
    /// Set if another proxy reads every request.
    pub(crate) forward: Option<Forward>,
    /// Whoever is at the other end of a stream sees it go.
    pub(crate) _here: Option<oneshot::Sender<()>>,
    /// The same for this end. Closing alone is not enough, because all that was sent before has to be read first.
    pub(crate) left: Option<oneshot::Receiver<()>>,
}

impl Connection {
    fn new(stream: impl Stream + 'static) -> Connection {
        Connection { stream: Box::new(stream), buffer: Vec::new(), http2: None, forward: None, _here: None, left: None }
    }

    /// Why it has closed, if that is known.
    pub(crate) fn trouble(&self) -> Option<String> {
        self.http2.as_ref()?.lock().unwrap_or_else(PoisonError::into_inner).why.clone()
    }

    /// Whether it is sure that the server has not looked at the request.
    pub(crate) fn was_refused(&self) -> bool {
        self.http2.as_ref().is_some_and(|fate| fate.lock().unwrap_or_else(PoisonError::into_inner).refused)
    }

    /// A head as it has to be written to it.
    pub(crate) fn head(&self, head: &[u8]) -> Vec<u8> {
        self.forward.as_ref().map_or_else(|| head.to_vec(), |forward| forward.dress(head))
    }

    /// The same for a whole message.
    pub(crate) fn message(&self, head: &[u8], body: &[u8]) -> Vec<u8> {
        let head = self.head(head);
        if self.http2.is_some() { [head, in_chunks(body, b"")].concat() } else { [&head, body].concat() }
    }
}

impl Proxy {
    /// Starts everything that can be started. A port that is taken does not keep the others from working.
    pub async fn start(config: ProxyConfig, services: Services) -> (Proxy, Vec<ListenResult>) {
        let Services { store, ca, interceptor } = services;
        let context = Arc::new(Context {
            store,
            ca,
            interceptor,
            passthrough: RwLock::new(config.passthrough),
            http2: AtomicBool::new(config.http2),
            upstream: RwLock::new(config.upstream),
            welcomed: Mutex::default(),
        });
        let mut proxy = Proxy { context, listeners: Vec::new(), retired: Vec::new() };
        let results = proxy.listen(config.listen).await;
        (proxy, results)
    }

    /// Listens there and nowhere else. Listeners that stay are not touched, and no connection ends.
    pub async fn listen(&mut self, addresses: Vec<SocketAddr>) -> Vec<ListenResult> {
        let mut there: Vec<Option<Listener>> = self.listeners.drain(..).map(Some).collect();
        let mut take =
            |fits: &dyn Fn(&ListenResult) -> bool| there.iter_mut().find_map(|slot| slot.take_if(|listener| fits(&listener.result)));
        // First those that are named exactly. Port 0 means any, and is satisfied with what is left.
        let mut kept: Vec<Option<Listener>> =
            addresses.iter().map(|address| take(&|result| result.bound.as_ref() == Ok(address))).collect();
        for (address, slot) in addresses.iter().zip(&mut kept) {
            if slot.is_none() && address.port() == 0 {
                *slot = take(&|result| result.wanted == *address);
            }
        }
        for mut listener in there.into_iter().flatten() {
            let _ = listener.phase.send(Phase::Closed);
            let _ = listener.released.wait_for(|released| *released).await;
            self.retired.push(listener);
        }
        self.retired.retain(|listener| !listener.task.is_finished());
        let mut results = Vec::new();
        for (wanted, listener) in addresses.into_iter().zip(kept) {
            if let Some(listener) = listener {
                results.push(ListenResult { wanted, bound: listener.result.bound.clone() });
                self.listeners.push(listener);
                continue;
            }
            let bound = match TcpListener::bind(wanted).await.and_then(|listener| Ok((listener.local_addr()?, listener))) {
                Ok((addr, listener)) => {
                    let (phase, changes) = watch::channel(Phase::Open);
                    let (release, released) = watch::channel(false);
                    let task = tokio::spawn(accept(listener, self.context.clone(), changes, release));
                    self.listeners.push(Listener { result: ListenResult { wanted, bound: Ok(addr) }, phase, released, task });
                    Ok(addr)
                }
                Err(error) => Err(why_not(wanted, &error)),
            };
            results.push(ListenResult { wanted, bound });
        }
        results
    }

    /// For connections from now on.
    pub fn set_passthrough(&self, hosts: Vec<String>) {
        *self.context.passthrough.write().unwrap_or_else(PoisonError::into_inner) = hosts;
    }

    pub fn set_http2(&self, on: bool) {
        self.context.http2.store(on, Ordering::Relaxed);
    }

    pub fn set_upstream(&self, route: Route) {
        *self.context.upstream.write().unwrap_or_else(PoisonError::into_inner) = route;
    }

    /// Ends every connection. What was running is kept as aborted.
    pub async fn stop(mut self) {
        let all: Vec<_> = self.listeners.drain(..).chain(self.retired.drain(..)).collect();
        for listener in &all {
            let _ = listener.phase.send(Phase::Stopped);
        }
        for listener in all {
            let _ = listener.task.await;
        }
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        for listener in self.listeners.iter().chain(&self.retired) {
            listener.task.abort();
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

async fn accept(listener: TcpListener, context: Arc<Context>, mut phase: watch::Receiver<Phase>, released: watch::Sender<bool>) {
    let mut connections = JoinSet::new();
    let mut listener = Some(listener);
    loop {
        let next = async {
            match &listener {
                Some(listener) => listener.accept().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            changed = phase.changed() => {
                if changed.is_err() || *phase.borrow() == Phase::Stopped {
                    break;
                }
                listener = None;
                released.send_replace(true);
            }
            Some(_) = connections.join_next() => {
                if listener.is_none() && connections.is_empty() {
                    return;
                }
            }
            accepted = next => match accepted {
                Ok((stream, _)) => {
                    let _ = stream.set_nodelay(true);
                    connections.spawn(http::serve(context.clone(), Connection::new(stream), http::Via::Proxy, None));
                }
                // Too many open files, for example. Asking again at once would only keep the computer busy.
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            },
        }
        if listener.is_none() && connections.is_empty() {
            return;
        }
    }
    connections.shutdown().await;
}
