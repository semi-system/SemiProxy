//! Lets an AI on this computer read what the proxy has seen and, if the user wants that, send requests. It speaks the Model Context
//! Protocol, over HTTP or, for those that start a program instead, through [`bridge`].

pub mod bridge;
mod http;
mod protocol;
mod secrets;
mod tools;

use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use semi_core::engine::Engine;
use semi_core::filter::Cancel;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};

use protocol::Protocol;
use secrets::Secrets;
use tools::Tools;

/// More at once are not from one person.
const MOST_CONNECTIONS: usize = 64;
/// Tells [`bridge`] where to go. It is there as long as the server is.
const FILE: &str = "mcp.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rights {
    /// Whether it may send requests to what is in scope, and not only read.
    pub send: bool,
    /// Whether cookies, tokens and passwords are kept from it.
    pub hide: bool,
}

pub struct Server {
    port: u16,
    file: PathBuf,
    stop: watch::Sender<bool>,
    cancel: Cancel,
    task: Option<JoinHandle<()>>,
    handle: tokio::runtime::Handle,
}

/// A crash may have left it, and somebody else may have the port by now.
pub fn forget_place(folder: &Path) {
    let _ = std::fs::remove_file(folder.join(FILE));
}

/// Something that nobody can guess.
pub fn new_token() -> String {
    random::<24>().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Fails loudly: with zeros in its place everybody could guess what has to stay secret.
#[allow(clippy::expect_used)]
fn random<const SIZE: usize>() -> [u8; SIZE] {
    let mut bytes = [0; SIZE];
    openssl::rand::rand_bytes(&mut bytes).expect("random bytes");
    bytes
}

impl Server {
    /// Only programs on this computer reach it, and only with the token. `folder` is the one with the data of SemiProxy.
    pub fn start(engine: &Arc<Engine>, folder: &Path, port: u16, token: &str, rights: Rights) -> Result<Server, String> {
        if token.len() < 16 {
            return Err("The token is too short".into());
        }
        let handle = engine.handle();
        let listener = handle.block_on(TcpListener::bind((Ipv4Addr::LOCALHOST, port))).map_err(|error| match error.kind() {
            io::ErrorKind::AddrInUse => format!("Port {port} is already in use"),
            _ => format!("Port {port} cannot be used: {error}"),
        })?;
        let port = listener.local_addr().map_err(|error| error.to_string())?.port();
        let file = folder.join(FILE);
        bridge::write_place(&file, port, token).map_err(|error| format!("{} cannot be written: {error}", file.display()))?;
        let (stop, stopped) = watch::channel(false);
        let cancel = Cancel::default();
        let tools = Arc::new(Tools {
            engine: Arc::downgrade(engine),
            rights,
            secrets: Secrets::new(),
            stop: stopped.clone(),
            cancel: cancel.clone(),
            project: Mutex::default(),
        });
        let task = handle.spawn(accept(listener, port, token.into(), Arc::new(Protocol { tools }), stopped));
        Ok(Server { port, file, stop, cancel, task: Some(task), handle })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
        let _ = self.stop.send(true);
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            // Whatever is being done still uses the engine.
            let _ = self.handle.block_on(async { tokio::time::timeout(Duration::from_secs(5), task).await });
        }
    }
}

async fn accept(listener: TcpListener, port: u16, token: Arc<str>, protocol: Arc<Protocol>, mut stop: watch::Receiver<bool>) {
    let mut connections = JoinSet::new();
    let told = stop.clone();
    loop {
        tokio::select! {
            () = stopped(&mut stop) => break,
            Some(_) = connections.join_next() => {}
            accepted = listener.accept(), if connections.len() < MOST_CONNECTIONS => match accepted {
                Ok((stream, _)) => {
                    connections.spawn(http::serve(stream, port, token.clone(), protocol.clone(), told.clone()));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            },
        }
    }
    drop(listener);
    while connections.join_next().await.is_some() {}
}

/// Ends when the server is turned off.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}
