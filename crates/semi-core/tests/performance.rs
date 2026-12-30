//! How much the proxy costs. The numbers only mean something in a program that is optimized:
//! `cargo test --release -p semi-core --test performance -- --nocapture`

mod common;

use std::pin::Pin;
use std::time::{Duration, Instant};

use common::{Setup, expect, read};
use openssl::ssl::{SslConnector, SslMethod, SslVerifyMode};
use semi_core::store::State;
use semi_testserver::{Script, TestServer, TlsOptions};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_openssl::SslStream;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
const REQUEST: &[u8] = b"GET /fast HTTP/1.1\r\nHost: localhost\r\n\r\n";

async fn secure(stream: TcpStream) -> SslStream<TcpStream> {
    stream.set_nodelay(true).unwrap();
    let mut connector = SslConnector::builder(SslMethod::tls_client()).unwrap();
    connector.set_verify(SslVerifyMode::NONE);
    let ssl = connector.build().configure().unwrap().into_ssl("localhost").unwrap();
    let mut stream = SslStream::new(ssl, stream).unwrap();
    Pin::new(&mut stream).connect().await.unwrap();
    stream
}

async fn through(setup: &Setup, port: u16) -> SslStream<TcpStream> {
    let mut stream = setup.client().await;
    stream.write_all(format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
    read(&mut stream, b"HTTP/1.1 200 Connection established\r\n\r\n".len()).await;
    secure(stream).await
}

async fn median(stream: &mut SslStream<TcpStream>) -> Duration {
    let mut times = Vec::new();
    for _ in 0..2000 {
        let begun = Instant::now();
        expect(stream, REQUEST, OK).await;
        times.push(begun.elapsed());
    }
    times.sort_unstable();
    times[times.len() / 2]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_takes_little_longer_through_the_proxy() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let direct = median(&mut secure(TcpStream::connect(server.addr()).await.unwrap()).await).await;
    let proxied = median(&mut through(&setup, server.port()).await).await;
    println!("{direct:?} directly, {proxied:?} through the proxy");
    let allowed = if cfg!(debug_assertions) { 20 } else { 5 };
    assert!(proxied.saturating_sub(direct) < Duration::from_millis(allowed), "{direct:?} and {proxied:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn many_connections_at_once_lose_nothing() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let begun = Instant::now();
    let work = (0..200).map(async |_| {
        let mut stream = through(&setup, server.port()).await;
        for _ in 0..10 {
            expect(&mut stream, REQUEST, OK).await;
        }
    });
    let mut all: Vec<Pin<Box<dyn Future<Output = ()>>>> = work.map(|one| Box::pin(one) as _).collect();
    std::future::poll_fn(|task| {
        all.retain_mut(|one| one.as_mut().poll(task).is_pending());
        if all.is_empty() { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    })
    .await;
    println!("2000 requests on 200 connections in {:?}", begun.elapsed());
    assert_eq!(setup.store.count(), 2000);
    // The client has its answer a moment before the store does.
    for id in 1..=2000 {
        let row = setup.row_when(id, State::Done).await;
        assert_eq!((row.status, row.length), (Some(200), 2));
    }
}
