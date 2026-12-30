//! The way of HTTP/2 through the proxy.

mod common;

use std::pin::Pin;
use std::time::Duration;

use bytes::Bytes;
use common::{Setup, read};
use h2::client::SendRequest;
use http::{HeaderMap, HeaderValue, Request, Response};
use openssl::ssl::{SslConnector, SslMethod, SslVerifyMode};
use semi_core::proxy::intercept::{InterceptConfig, Verdict};
use semi_core::replace::{Part, ReplaceRule, Rules};
use semi_core::scope::Scope;
use semi_core::sender::{SendOptions, Target, send};
use semi_core::store::{Side, State, Version};
use semi_testserver::{Script, TestServer, TlsOptions};
use tokio::io::AsyncWriteExt;
use tokio_openssl::SslStream;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nok";

fn http2() -> TlsOptions {
    TlsOptions { http2: true, ..TlsOptions::default() }
}

/// TLS through the proxy, and what both have agreed on.
async fn secure(setup: &Setup, port: u16, offer: &[u8]) -> (SslStream<tokio::net::TcpStream>, Option<Vec<u8>>) {
    let mut client = setup.client().await;
    client.write_all(format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\n") {
        answer.extend(read(&mut client, 1).await);
    }
    let mut connector = SslConnector::builder(SslMethod::tls_client()).unwrap();
    connector.set_verify(SslVerifyMode::NONE);
    connector.set_alpn_protos(offer).unwrap();
    let mut stream = SslStream::new(connector.build().configure().unwrap().into_ssl("localhost").unwrap(), client).unwrap();
    Pin::new(&mut stream).connect().await.unwrap();
    let agreed = stream.ssl().selected_alpn_protocol().map(<[u8]>::to_vec);
    (stream, agreed)
}

async fn browser(setup: &Setup, server: &TestServer) -> SendRequest<Bytes> {
    let (stream, agreed) = secure(setup, server.port(), b"\x02h2\x08http/1.1").await;
    assert_eq!(agreed.as_deref(), Some(&b"h2"[..]));
    let (send, connection) = h2::client::handshake(stream).await.unwrap();
    tokio::spawn(connection);
    send
}

/// The answer to a request, its body, and what came after it.
async fn ask(
    browser: &SendRequest<Bytes>,
    request: Request<()>,
    body: &[u8],
) -> Result<(Response<()>, Vec<u8>, Option<HeaderMap>), h2::Error> {
    let whole = async {
        let mut browser = browser.clone().ready().await?;
        let (response, mut out) = browser.send_request(request, body.is_empty())?;
        if !body.is_empty() {
            out.send_data(Bytes::copy_from_slice(body), true)?;
        }
        let (parts, mut coming) = response.await?.into_parts();
        let mut body = Vec::new();
        while let Some(data) = coming.data().await {
            let data = data?;
            coming.flow_control().release_capacity(data.len())?;
            body.extend(data);
        }
        Ok((Response::from_parts(parts, ()), body, coming.trailers().await?))
    };
    tokio::time::timeout(Duration::from_secs(20), whole).await.expect("in time")
}

fn get(server: &TestServer, path: &str) -> Request<()> {
    Request::builder().uri(format!("https://localhost:{}{path}", server.port())).body(()).unwrap()
}

#[tokio::test]
async fn both_sides_speak_it_and_it_is_recorded() {
    let setup = Setup::new().await;
    let options = TlsOptions { trailers: vec![("grpc-status", "0")], ..http2() };
    let server = TestServer::tls(Script::Reply(OK.to_vec()), options).await;
    let browser = browser(&setup, &server).await;
    let mut request = get(&server, "/a?b=1");
    *request.method_mut() = http::Method::POST;
    request.headers_mut().insert("x-mine", HeaderValue::from_static("1"));
    request.headers_mut().append("cookie", HeaderValue::from_static("a=1"));
    request.headers_mut().append("cookie", HeaderValue::from_static("b=2"));
    let (response, body, trailers) = ask(&browser, request, b"hello").await.unwrap();
    assert_eq!((response.status().as_u16(), body.as_slice()), (200, &b"ok"[..]));
    assert_eq!(trailers.unwrap()["grpc-status"], "0");

    let port = server.port();
    let head = format!("POST /a?b=1 HTTP/2\r\nhost: localhost:{port}\r\nx-mine: 1\r\ncookie: a=1; b=2\r\n\r\n");
    assert_eq!(String::from_utf8_lossy(&server.received()[0]), format!("{head}hello"));
    let row = setup.row_when(1, State::Done).await;
    assert_eq!(row.error.as_deref(), Some("After the body came: grpc-status: 0"));
    assert_eq!((row.method.as_str(), row.target.as_str(), row.status, row.length), ("POST", "/a?b=1", Some(200), 2));
    let sent = setup.message(1, Side::Request);
    assert_eq!((String::from_utf8_lossy(&sent.head).into_owned(), sent.body), (head, b"hello".to_vec()));
    let came = setup.message(1, Side::Response);
    assert_eq!(came.head, b"HTTP/2 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 2\r\n\r\n");
    assert_eq!(came.body, b"ok");
}

#[tokio::test]
async fn many_requests_share_one_connection() {
    let setup = Setup::new().await;
    let slow = vec![
        (Duration::ZERO, b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n".to_vec()),
        (Duration::from_millis(300), b"1\r\nb\r\n0\r\n\r\n".to_vec()),
    ];
    let server = TestServer::tls(Script::Chunks(slow), http2()).await;
    let browser = browser(&setup, &server).await;
    let begun = std::time::Instant::now();
    let mut asking = tokio::task::JoinSet::new();
    for number in 0..50 {
        let (browser, request) = (browser.clone(), get(&server, &format!("/{number}")));
        asking.spawn(async move { ask(&browser, request, b"").await.unwrap().1 });
    }
    assert!(asking.join_all().await.iter().all(|body| body == b"ab"));
    // One after the other it would take 15 seconds.
    assert!(begun.elapsed() < Duration::from_secs(3), "{:?}", begun.elapsed());
    assert_eq!((server.names().len(), server.received().len()), (1, 50));
}

#[tokio::test]
async fn large_bodies_go_through() {
    let setup = Setup::new().await;
    let large = vec![b'x'; 20_000_000];
    let answer = [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", large.len()).as_bytes(), &large].concat();
    let server = TestServer::tls(Script::Reply(answer), http2()).await;
    let browser = browser(&setup, &server).await;
    let mut request = get(&server, "/");
    *request.method_mut() = http::Method::PUT;
    let (_, body, _) = ask(&browser, request, &large).await.unwrap();
    assert!(body == large);
    assert!(server.received()[0].ends_with(&large));
}

#[tokio::test]
async fn a_client_gets_what_the_server_speaks() {
    let setup = Setup::new().await;
    let old = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let (mut stream, agreed) = secure(&setup, old.port(), b"\x02h2\x08http/1.1").await;
    assert_eq!(agreed.as_deref(), Some(&b"http/1.1"[..]));
    common::expect(&mut stream, b"GET / HTTP/1.1\r\n\r\n", OK).await;
    // The connection that was made to find out is the one that is used.
    assert_eq!(old.names().len(), 1);

    let new = TestServer::tls(Script::Reply(OK.to_vec()), http2()).await;
    let (mut stream, agreed) = secure(&setup, new.port(), b"\x08http/1.1").await;
    assert_eq!(agreed.as_deref(), Some(&b"http/1.1"[..]));
    common::expect(&mut stream, b"GET / HTTP/1.1\r\n\r\n", OK).await;

    setup.proxy.set_http2(false);
    let (_, agreed) = secure(&setup, new.port(), b"\x02h2\x08http/1.1").await;
    assert_eq!(agreed.as_deref(), Some(&b"http/1.1"[..]));
}

#[tokio::test]
async fn heads_without_a_body() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(b"HTTP/1.1 304 Not Modified\r\nETag: x\r\n\r\n".to_vec()), http2()).await;
    let browser = browser(&setup, &server).await;
    let (response, body, _) = ask(&browser, get(&server, "/"), b"").await.unwrap();
    assert_eq!((response.status().as_u16(), body.len()), (304, 0));
    setup.row_when(1, State::Done).await;
}

#[tokio::test]
async fn a_server_that_refuses() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Routes(vec![("/fine", OK.to_vec())]), http2()).await;
    let browser = browser(&setup, &server).await;
    let (response, body, _) = ask(&browser, get(&server, "/refused"), b"").await.unwrap();
    assert_eq!(response.status(), 502);
    assert!(String::from_utf8_lossy(&body).contains("No answer from localhost"));
    setup.row_when(1, State::Failed).await;
    // The others do not notice.
    assert_eq!(ask(&browser, get(&server, "/fine"), b"").await.unwrap().1, b"ok");
}

#[tokio::test]
async fn a_client_that_loses_interest() {
    let setup = Setup::new().await;
    let slow = vec![(Duration::ZERO, b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\na".to_vec()), (Duration::from_secs(30), Vec::new())];
    let server = TestServer::tls(Script::Chunks(slow), http2()).await;
    let browser = browser(&setup, &server).await;
    let (response, _) = browser.clone().ready().await.unwrap().send_request(get(&server, "/"), true).unwrap();
    drop(response.await.unwrap());
    let row = setup.row_when(1, State::Aborted).await;
    assert_eq!(row.error.as_deref(), Some("The client closed the connection before the end"));
}

#[tokio::test]
async fn rules_and_intercept_work_as_well() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), http2()).await;
    let rule = |side, part, find: &str, with: &str| ReplaceRule {
        enabled: true,
        side,
        part,
        find: find.into(),
        with: with.into(),
        regex: false,
        comment: String::new(),
    };
    let rules = vec![rule(Side::Request, Part::Header, "", "X-Added: 1"), rule(Side::Response, Part::Body, "ok", "changed")];
    setup.interceptor.set_rules(Rules { rules, in_scope_only: false });
    setup.interceptor.configure(InterceptConfig { enabled: true, ..InterceptConfig::default() });
    let browser = browser(&setup, &server).await;
    let mut request = get(&server, "/");
    *request.method_mut() = http::Method::POST;
    let asking = tokio::spawn(async move { ask(&browser, request, b"one").await.unwrap() });
    let held = loop {
        if let Some(held) = setup.interceptor.held().pop() {
            break held;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let content = setup.interceptor.content(held.id).unwrap();
    assert!(content.ends_with(b"X-Added: 1\r\n\r\none"), "{}", String::from_utf8_lossy(&content));
    let edited = [&content[..content.len() - 3], b"other"].concat();
    setup.interceptor.answer(held.id, Verdict::Forward { edited: Some(edited), hold_response: false });
    let (response, body, _) = asking.await.unwrap();
    assert_eq!((response.headers()["content-length"].as_bytes(), body.as_slice()), (&b"7"[..], &b"changed"[..]));
    let received = String::from_utf8_lossy(&server.received()[0]).into_owned();
    assert!(received.contains("\r\nx-added: 1\r\ncontent-length: 5\r\n\r\nother"), "{received}");
    setup.row_when(1, State::Done).await;
    assert_eq!(setup.store.message_of(1, Side::Response, Version::Edited).unwrap().unwrap().body, b"changed");
}

#[tokio::test]
async fn requests_by_hand() {
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions { only_http2: true, ..TlsOptions::default() }).await;
    let target = Target { host: "localhost".into(), port: server.port(), tls: true, sni: None };
    let options = SendOptions::default();
    let sent = send(&target, b"POST /x HTTP/2\r\nHost: other.test\r\nX-A: 1\r\n\r\nbody", &options, &Scope::default()).await.unwrap();
    assert!(sent.head.starts_with(b"HTTP/2 200 OK\r\n"));
    assert_eq!((sent.body.as_slice(), sent.problem), (&b"ok"[..], None));
    let received = String::from_utf8_lossy(&server.received()[0]).into_owned();
    assert_eq!(received, "POST /x HTTP/2\r\nhost: other.test\r\nx-a: 1\r\ncontent-length: 4\r\n\r\nbody");
    let error = send(&target, b"GET / HTTP/2\r\nBad name: 1\r\n\r\n", &options, &Scope::default()).await.unwrap_err();
    assert!(error.contains("does not allow a header"), "{error}");

    let old = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let target = Target { port: old.port(), ..target };
    let error = send(&target, b"GET / HTTP/2\r\n\r\n", &options, &Scope::default()).await.unwrap_err();
    assert!(error.starts_with("The server does not speak HTTP/2"), "{error}");
}

#[tokio::test]
async fn only_harmless_requests_are_sent_again() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::CloseAfter(Vec::new()), http2()).await;
    for (method, body, times) in [("GET", &b""[..], 2), ("POST", b"", 1), ("DELETE", b"", 1), ("POST", b"x", 1)] {
        let browser = browser(&setup, &server).await;
        let before = server.received().len();
        let mut request = get(&server, "/");
        *request.method_mut() = method.parse().unwrap();
        let (response, body, _) = ask(&browser, request, body).await.unwrap();
        assert_eq!(response.status(), 502, "{}", String::from_utf8_lossy(&body));
        assert_eq!(server.received().len() - before, times, "{method}");
    }
}

#[tokio::test]
async fn a_new_connection_takes_the_place_of_a_closed_one() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), http2()).await;
    let browser = browser(&setup, &server).await;
    assert_eq!(ask(&browser, get(&server, "/1"), b"").await.unwrap().1, b"ok");
    server.hang_up();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut request = get(&server, "/2");
    *request.method_mut() = http::Method::POST;
    assert_eq!(ask(&browser, request, b"body").await.unwrap().1, b"ok");
    assert_eq!((server.names().len(), server.received().len()), (2, 2));
}

#[tokio::test]
async fn trailers_stay_when_a_body_is_changed() {
    let setup = Setup::new().await;
    let options = TlsOptions { trailers: vec![("grpc-status", "0")], ..http2() };
    let server = TestServer::tls(Script::Reply(OK.to_vec()), options).await;
    let rule = ReplaceRule {
        enabled: true,
        side: Side::Response,
        part: Part::Body,
        find: "ok".into(),
        with: "changed".into(),
        regex: false,
        comment: String::new(),
    };
    setup.interceptor.set_rules(Rules { rules: vec![rule], in_scope_only: false });
    let browser = browser(&setup, &server).await;
    let (_, body, trailers) = ask(&browser, get(&server, "/"), b"").await.unwrap();
    assert_eq!((body.as_slice(), &trailers.unwrap()["grpc-status"]), (&b"changed"[..], &HeaderValue::from_static("0")));
}

#[tokio::test]
async fn answers_that_have_no_body() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(b"HTTP/1.1 204 No\r\n\r\n".to_vec()), http2()).await;
    let client = browser(&setup, &server).await;
    assert_eq!(ask(&client, get(&server, "/"), b"").await.unwrap().0.status(), 204);
    let server = TestServer::tls(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 500\r\n\r\n".to_vec()), http2()).await;
    let client = browser(&setup, &server).await;
    let mut request = get(&server, "/");
    *request.method_mut() = http::Method::HEAD;
    let (response, body, _) = ask(&client, request, b"").await.unwrap();
    assert_eq!((response.headers()["content-length"].as_bytes(), body.len()), (&b"500"[..], 0));
    assert_eq!(setup.row_when(2, State::Done).await.status, Some(200));
}

#[tokio::test]
async fn a_cancelled_upload_ends_although_nobody_reads_it() {
    let setup = Setup::new().await;
    // It agrees on HTTP/2 and then never reads anything.
    let server = TestServer::tls(Script::Greet(Vec::new()), http2()).await;
    let browser = browser(&setup, &server).await;
    let mut request = get(&server, "/");
    *request.method_mut() = http::Method::POST;
    let (response, mut out) = browser.clone().ready().await.unwrap().send_request(request, false).unwrap();
    out.send_data(Bytes::from(vec![0; 3_000_000]), false).unwrap();
    setup.row_when(1, State::Running).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    out.send_reset(h2::Reason::CANCEL);
    drop(response);
    let row = setup.row_when(1, State::Aborted).await;
    assert_eq!(row.error.as_deref(), Some("The client closed the connection before the end"));
}
