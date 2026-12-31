mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Setup, expect, read, read_to_end};
use semi_core::proxy::{Proxy, ProxyConfig, Services};
use semi_core::store::{Side, State};
use semi_testserver::{Script, TestServer};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nserver:  Odd \r\nContent-Length: 2\r\n\r\nok";

#[tokio::test]
async fn origin_gets_the_same_bytes() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let host = server.addr();
    let rest = "X-A:  1 \r\nx-a: 2\r\nnot a header\r\nCookie: a=b\r\ncontent-length: 5\r\n";
    let request = format!("POST http://{host}/a?b=%20 HTTP/1.1\r\nhOsT: {host}\r\nProxy-Connection: keep-alive\r\n{rest}\r\nhello");
    expect(&mut setup.client().await, request.as_bytes(), OK).await;

    let expected = format!("POST /a?b=%20 HTTP/1.1\r\nhOsT: {host}\r\n{rest}\r\n");
    assert_eq!(server.received(), [format!("{expected}hello").into_bytes()]);
    let row = setup.row_when(1, State::Done).await;
    assert_eq!((row.host.as_str(), row.port, row.tls), ("127.0.0.1", host.port(), false));
    assert_eq!((row.method.as_str(), row.target.as_str(), row.status), ("POST", "/a?b=%20", Some(200)));
    assert_eq!((row.ip.as_str(), row.length, row.error), ("127.0.0.1", 2, None));
    let sent = setup.message(1, Side::Request);
    assert_eq!((sent.head, sent.body), (expected.into_bytes(), b"hello".to_vec()));
}

#[tokio::test]
async fn client_gets_the_same_bytes() {
    let setup = Setup::new().await;
    let head = b"HTTP/1.1 200  Fine\r\nX: 1\r\nx:2\r\nTransfer-Encoding: chunked\r\n\r\n";
    let answer = [&head[..], b"3;ext=1\r\nabc\r\n0a\r\n0123456789\r\n0\r\nTrailer: t\r\n\r\n"].concat();
    let server = TestServer::plain(Script::Reply(answer.clone())).await;
    let request = format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr());
    expect(&mut setup.client().await, request.as_bytes(), &answer).await;
    setup.row_when(1, State::Done).await;
    let got = setup.message(1, Side::Response);
    assert_eq!((got.head, got.body), (head.to_vec(), b"abc0123456789".to_vec()));
}

#[tokio::test]
async fn keeps_the_connection_for_the_next_request() {
    let setup = Setup::new().await;
    let one = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let two = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut client = setup.client().await;
    for server in [&one, &one, &two] {
        expect(&mut client, format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes(), OK).await;
    }
    assert_eq!((one.received().len(), two.received().len()), (1, 1));
    setup.row_when(3, State::Done).await;
}

#[tokio::test]
async fn requests_that_come_together_are_answered_in_order() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let request = format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr());
    expect(&mut setup.client().await, request.repeat(3).as_bytes(), &OK.repeat(3)).await;
    setup.row_when(3, State::Done).await;
}

#[tokio::test]
async fn a_server_that_has_closed_meanwhile_is_asked_again() {
    let setup = Setup::new().await;
    let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    let server = TestServer::plain(Script::CloseAfter(answer.to_vec())).await;
    let request = format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr());
    let mut client = setup.client().await;
    for _ in 0..3 {
        expect(&mut client, request.as_bytes(), answer).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(server.received().len(), 3);
}

#[tokio::test]
async fn expect_100_continue_works() {
    let setup = Setup::new().await;
    // It answers before it has the body, as a server does that agrees to get it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let head = format!("PUT / HTTP/1.1\r\nHost: {host}\r\nContent-Length: 4\r\nExpect: 100-continue\r\n\r\n");
        assert_eq!(read(&mut stream, head.len()).await, head.as_bytes());
        stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await.unwrap();
        assert_eq!(read(&mut stream, 4).await, b"body");
        stream.write_all(OK).await.unwrap();
    });
    let mut client = setup.client().await;
    let head = format!("PUT http://{host}/ HTTP/1.1\r\nHost: {host}\r\nContent-Length: 4\r\nExpect: 100-continue\r\n\r\n");
    expect(&mut client, head.as_bytes(), b"HTTP/1.1 100 Continue\r\n\r\n").await;
    expect(&mut client, b"body", OK).await;
    assert_eq!(setup.row_when(1, State::Done).await.status, Some(200));
}

fn endless() -> Script {
    let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n6\r\ndata 1\r\n".to_vec();
    Script::Chunks(vec![(Duration::ZERO, head), (Duration::from_secs(1), b"6\r\ndata 2\r\n".to_vec())])
}

#[tokio::test]
async fn an_endless_response_arrives_piece_by_piece() {
    let setup = Setup::new().await;
    let server = TestServer::plain(endless()).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    let begun = Instant::now();
    let Script::Chunks(pieces) = endless() else { unreachable!() };
    assert_eq!(read(&mut client, pieces[0].1.len()).await, pieces[0].1);
    assert!(begun.elapsed() < Duration::from_millis(500), "{:?}", begun.elapsed());
    let row = setup.row_when(1, State::Running).await;
    assert_eq!((row.status, row.duration_ms), (Some(200), None));
    assert_eq!(read(&mut client, pieces[1].1.len()).await, pieces[1].1);
}

#[tokio::test]
async fn a_client_that_leaves_keeps_the_row() {
    let setup = Setup::new().await;
    let Script::Chunks(mut pieces) = endless() else { unreachable!() };
    // It is noticed when something is sent that nobody takes.
    pieces.extend((0..10).map(|_| (Duration::from_millis(200), b"6\r\nafter.\r\n".to_vec())));
    let server = TestServer::plain(Script::Chunks(pieces)).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    read(&mut client, 91).await; // All of the first piece.
    drop(client);
    let row = setup.row_when(1, State::Aborted).await;
    assert!(row.error.unwrap().contains("client"));
    let kept = setup.message(1, Side::Response).body;
    assert!(kept.starts_with(b"data 1") && kept.len() < 30, "{}", String::from_utf8_lossy(&kept));
}

#[tokio::test]
async fn a_server_that_leaves_keeps_the_row() {
    let setup = Setup::new().await;
    let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabcd";
    let server = TestServer::plain(Script::CloseAfter(answer.to_vec())).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    assert_eq!(read_to_end(&mut client).await, answer);
    let row = setup.row_when(1, State::Aborted).await;
    assert!(row.error.unwrap().contains("server"));
}

#[tokio::test]
async fn a_response_without_length_ends_with_the_connection() {
    let setup = Setup::new().await;
    let answer = b"HTTP/1.0 200 OK\r\n\r\nall of it";
    let server = TestServer::plain(Script::CloseAfter(answer.to_vec())).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    assert_eq!(read_to_end(&mut client).await, answer);
    assert_eq!(setup.row_when(1, State::Done).await.length, 9);
}

/// An address where nobody listens.
async fn nobody() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap()
}

#[tokio::test]
async fn an_unreachable_host_is_a_row_and_a_502() {
    let setup = Setup::new().await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/<b> HTTP/1.1\r\n\r\n", nobody().await).as_bytes()).await.unwrap();
    let answer = String::from_utf8(read_to_end(&mut client).await).unwrap();
    assert!(answer.starts_with("HTTP/1.1 502 ") && answer.contains("127.0.0.1") && !answer.contains("<b>"), "{answer}");
    let row = setup.row_when(1, State::Failed).await;
    assert!(row.error.is_some_and(|error| !error.is_empty()) && row.status.is_none());

    let mut client = setup.client().await;
    client.write_all(b"GET http://does-not-exist.invalid/ HTTP/1.1\r\n\r\n").await.unwrap();
    assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 502 "));
}

#[tokio::test]
async fn an_answer_that_is_not_http_is_a_row_and_a_502() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::CloseAfter(b"SSH-2.0-x\r\n\r\n".to_vec())).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 502 "));
    setup.row_when(1, State::Failed).await;
}

#[tokio::test]
async fn a_broken_chunk_is_passed_on_and_recorded() {
    let setup = Setup::new().await;
    let answer = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\nzz\r\nrest";
    let server = TestServer::plain(Script::CloseAfter(answer.to_vec())).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    assert_eq!(read_to_end(&mut client).await, answer);
    let row = setup.row_when(1, State::Failed).await;
    assert!(row.error.unwrap().contains("chunk"));
    assert_eq!(setup.message(1, Side::Response).body, b"abczz\r\nrest");
}

#[tokio::test]
async fn a_request_with_two_lengths_gets_400() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut client = setup.client().await;
    let request = format!("POST http://{}/ HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab", server.addr());
    client.write_all(request.as_bytes()).await.unwrap();
    assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 400 "));
    assert!(server.received().is_empty());
}

#[tokio::test]
async fn what_is_not_a_request_for_a_proxy_gets_400() {
    let setup = Setup::new().await;
    for request in
        [&b"hello\r\n\r\n"[..], b"GET / HTTP/1.1\r\nHost: x\r\n\r\n", b"GET ftp://x/ HTTP/1.1\r\n\r\n", b"GET http:// HTTP/1.1\r\n\r\n"]
    {
        let mut client = setup.client().await;
        client.write_all(request).await.unwrap();
        assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 400 "), "{request:?}");
    }
}

#[tokio::test]
async fn stopping_ends_what_is_running() {
    let setup = Setup::new().await;
    let server = TestServer::plain(endless()).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    read(&mut client, 50).await;
    let Setup { proxy, store, addr, .. } = setup;
    proxy.stop().await;
    store.flush().await;
    assert_eq!(store.rows(&[1]).unwrap()[0].state, State::Aborted);
    assert!(tokio::net::TcpStream::connect(addr).await.is_err());
}

#[tokio::test]
async fn a_busy_port_does_not_keep_the_others_from_listening() {
    let setup = Setup::new().await;
    let config = ProxyConfig { listen: vec![setup.addr, "127.0.0.1:0".parse().unwrap()], ..ProxyConfig::default() };
    let (_proxy, results) =
        Proxy::start(config, Services { store: setup.store.clone(), ca: setup.ca.clone(), interceptor: Arc::default() }).await;
    assert_eq!(results[0].wanted, setup.addr);
    assert!(results[0].bound.as_ref().unwrap_err().contains(&setup.addr.port().to_string()));
    assert!(results[1].bound.is_ok());
}

/// As `nc -N` and some scripts do: they have nothing more to say, but want the answer.
#[tokio::test]
async fn a_client_that_only_stops_speaking_gets_its_answer() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Chunks(vec![(Duration::from_millis(300), OK.to_vec())])).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();
    assert_eq!(read(&mut client, OK.len()).await, OK);
    setup.row_when(1, State::Done).await;
}

#[tokio::test]
async fn other_listeners_do_not_disturb_what_is_running() {
    let mut setup = Setup::new().await;
    let server = TestServer::plain(endless()).await;
    let mut client = setup.client().await;
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes()).await.unwrap();
    let Script::Chunks(pieces) = endless() else { unreachable!() };
    read(&mut client, pieces[0].1.len()).await;

    let more = setup.proxy.listen(vec![setup.addr, "127.0.0.1:0".parse().unwrap()]).await;
    assert_eq!(more[0].bound, Ok(setup.addr));
    // Without its listener it goes on as well, but nobody new gets in.
    setup.proxy.listen(vec![more[1].bound.clone().unwrap()]).await;
    assert!(tokio::net::TcpStream::connect(setup.addr).await.is_err());
    assert_eq!(read(&mut client, pieces[1].1.len()).await, pieces[1].1);
    // And it can have its port back.
    assert_eq!(setup.proxy.listen(vec![setup.addr]).await[0].bound, Ok(setup.addr));
}
