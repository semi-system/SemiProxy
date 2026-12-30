#![allow(dead_code)] // Not every test needs all of it.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use semi_core::ca::CertAuthority;
use semi_core::proxy::intercept::Interceptor;
use semi_core::proxy::{Proxy, ProxyConfig, Services};
use semi_core::store::{Message, Row, Side, State, Store};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub struct Setup {
    pub store: Arc<Store>,
    pub ca: Arc<CertAuthority>,
    pub proxy: Proxy,
    pub interceptor: Arc<Interceptor>,
    pub addr: SocketAddr,
    _folder: tempfile::TempDir,
}

impl Setup {
    pub async fn new() -> Setup {
        Setup::with(&[]).await
    }

    pub async fn with(passthrough: &[&str]) -> Setup {
        let folder = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::create_temp(folder.path()).unwrap());
        let ca = Arc::new(CertAuthority::load_or_create(folder.path()).unwrap());
        let config = ProxyConfig {
            listen: vec!["127.0.0.1:0".parse().unwrap()],
            passthrough: passthrough.iter().map(|host| (*host).to_owned()).collect(),
            ..ProxyConfig::default()
        };
        let interceptor = Arc::new(Interceptor::default());
        let services = Services { store: store.clone(), ca: ca.clone(), interceptor: interceptor.clone() };
        let (proxy, results) = Proxy::start(config, services).await;
        let addr = results[0].bound.clone().unwrap();
        Setup { store, ca, proxy, interceptor, addr, _folder: folder }
    }

    pub async fn client(&self) -> TcpStream {
        TcpStream::connect(self.addr).await.unwrap()
    }

    pub async fn row(&self, id: u64) -> Option<Row> {
        self.store.flush().await;
        self.store.rows(&[id]).unwrap().pop()
    }

    /// The row once it is in this state.
    pub async fn row_when(&self, id: u64, state: State) -> Row {
        for _ in 0..200 {
            if let Some(row) = self.row(id).await.filter(|row| row.state == state) {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("row {id} is {:?} and not {state:?}", self.row(id).await);
    }

    pub fn message(&self, id: u64, side: Side) -> Message {
        self.store.message(id, side).unwrap()
    }
}

/// Exactly so many bytes, or fails after some seconds.
pub async fn read(stream: &mut (impl AsyncRead + Unpin), size: usize) -> Vec<u8> {
    let mut out = vec![0; size];
    tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut out)).await.expect("in time").expect("all of it");
    out
}

pub async fn read_to_end(stream: &mut (impl AsyncRead + Unpin)) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut out)).await.expect("in time");
    out
}

/// Sends a request and expects exactly this answer.
pub async fn expect(stream: &mut (impl AsyncRead + tokio::io::AsyncWrite + Unpin), request: &[u8], answer: &[u8]) {
    stream.write_all(request).await.unwrap();
    assert_eq!(String::from_utf8_lossy(&read(stream, answer.len()).await), String::from_utf8_lossy(answer));
}
