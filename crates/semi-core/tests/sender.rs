use std::time::Duration;

use semi_core::scope::{Scope, ScopeRule};
use semi_core::sender::{Redirects, SendOptions, Sent, Target, send};
use semi_testserver::{Script, TestServer, TlsOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

fn target(server: &TestServer) -> Target {
    Target { host: "127.0.0.1".into(), port: server.port(), tls: false, sni: None }
}

fn quick() -> SendOptions {
    SendOptions { timeout: Duration::from_millis(500), ..SendOptions::default() }
}

async fn go(server: &TestServer, raw: &[u8], options: &SendOptions) -> Sent {
    send(&target(server), raw, options, &Scope::default()).await.unwrap()
}

#[tokio::test]
async fn sends_exactly_what_was_written() {
    let options = SendOptions { update_length: false, ..quick() };
    for raw in [
        &b"GET /a HTTP/1.1\r\nHost:  x \r\nhost: y\r\nno colon\r\n\r\n"[..],
        b"G\xffT /\x00 HTTP/9.9\nA: b\n\n",
        b"POST / HTTP/1.1\r\nContent-Length: 100\r\n\r\nshort",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut got = vec![0; raw.len()];
            stream.read_exact(&mut got).await.unwrap();
            stream.write_all(OK).await.unwrap();
            got
        });
        let target = Target { host: "127.0.0.1".into(), port, tls: false, sni: None };
        let sent = send(&target, raw, &options, &Scope::default()).await.unwrap();
        assert_eq!(got.await.unwrap(), raw);
        assert_eq!((sent.request.as_slice(), sent.body.as_slice(), sent.problem), (raw, &b"ok"[..], None));
        assert_eq!(sent.head, b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n");
        assert!(sent.first_byte.is_some_and(|first| first <= sent.total) && sent.ip == "127.0.0.1");
    }
}

#[tokio::test]
async fn both_switches_do_what_they_say() {
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nConnection: keep-alive\r\nContent-Length: 1\r\n\r\nabc";
    let sent = go(&server, raw, &SendOptions { close_connection: true, ..quick() }).await;
    let expected = b"POST / HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: 3\r\n\r\nabc";
    assert_eq!((server.received(), sent.request.as_slice()), (vec![expected.to_vec()], &expected[..]));
}

#[tokio::test]
async fn an_answer_that_is_not_http_is_shown_as_it_is() {
    let server = TestServer::plain(Script::CloseAfter(b"SSH-2.0-OpenSSH\r\nmore\x00".to_vec())).await;
    let sent = go(&server, b"GET / HTTP/1.1\r\n\r\n", &quick()).await;
    assert_eq!((sent.head.as_slice(), sent.body.as_slice()), (&b""[..], &b"SSH-2.0-OpenSSH\r\nmore\x00"[..]));
    assert!(sent.problem.unwrap().contains("HTTP"));
}

#[tokio::test]
async fn an_answer_that_ends_early_is_kept() {
    let server = TestServer::plain(Script::CloseAfter(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc".to_vec())).await;
    let sent = go(&server, b"GET / HTTP/1.1\r\n\r\n", &quick()).await;
    assert_eq!(sent.body, b"abc");
    assert!(sent.problem.unwrap().contains("before the end"));
}

#[tokio::test]
async fn an_answer_that_never_ends_is_kept_as_well() {
    let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: 1\n\n".to_vec();
    let server = TestServer::plain(Script::Chunks(vec![(Duration::ZERO, head)])).await;
    let sent = go(&server, b"GET / HTTP/1.1\r\n\r\n", &quick()).await;
    assert_eq!(sent.body, b"data: 1\n\n");
    assert!(sent.problem.unwrap().contains("nothing more"));
}

#[tokio::test]
async fn a_request_that_is_not_complete_says_so() {
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let options = SendOptions { update_length: false, ..quick() };
    let error = send(&target(&server), b"GET / HTTP/1.1\r\nHost: x\r\n", &options, &Scope::default()).await.unwrap_err();
    assert!(error.contains("empty line"), "{error}");
    let raw = b"POST / HTTP/1.1\r\nContent-Length: 10\r\n\r\nabc";
    let error = send(&target(&server), raw, &options, &Scope::default()).await.unwrap_err();
    assert!(error.contains("10") && error.contains('3'), "{error}");
}

#[tokio::test]
async fn the_body_is_cut_at_the_limit() {
    let server = TestServer::plain(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789".to_vec())).await;
    let sent = go(&server, b"GET / HTTP/1.1\r\n\r\n", &SendOptions { body_limit: 4, ..quick() }).await;
    assert_eq!((sent.body.as_slice(), sent.cut, sent.problem), (&b"0123"[..], true, None));
}

#[tokio::test]
async fn the_name_in_the_handshake_can_be_another_one() {
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let mut target = Target { tls: true, ..target(&server) };
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    let sent = send(&target, raw, &quick(), &Scope::default()).await.unwrap();
    assert_eq!(sent.tls.unwrap().version, "TLSv1.3");
    target.sni = Some("other.test".into());
    send(&target, raw, &quick(), &Scope::default()).await.unwrap();
    assert_eq!(server.names(), [None, Some("other.test".to_owned())]);
}

#[tokio::test]
async fn a_server_that_is_not_there_is_an_error() {
    let target = Target { host: "does-not-exist.invalid".into(), port: 80, tls: false, sni: None };
    let error = send(&target, b"GET / HTTP/1.1\r\n\r\n", &quick(), &Scope::default()).await.unwrap_err();
    assert!(error.contains("does-not-exist.invalid"));
}

fn redirect(status: u16, to: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status} Moved\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n").into_bytes()
}

#[tokio::test]
async fn redirects_are_followed_as_browsers_do() {
    let server = TestServer::plain(Script::Routes(vec![
        ("/a/302", redirect(302, "../b?c=1#part")),
        ("/a/307", redirect(307, "/b")),
        ("/b", OK.to_vec()),
    ]))
    .await;
    let options = SendOptions { redirects: Redirects::Always, ..quick() };
    let raw = |path: &str| {
        format!("POST {path} HTTP/1.1\r\nHost: x\r\nCookie: a=b\r\nContent-Type: t\r\nContent-Length: 3\r\n\r\nabc").into_bytes()
    };
    let sent = go(&server, &raw("/a/302"), &options).await;
    assert_eq!((sent.redirects, sent.body.as_slice()), (1, &b"ok"[..]));
    let host = format!("127.0.0.1:{}", server.port());
    assert_eq!(sent.request, format!("GET /b?c=1 HTTP/1.1\r\nHost: {host}\r\nCookie: a=b\r\n\r\n").as_bytes());
    let sent = go(&server, &raw("/a/307"), &options).await;
    assert!(sent.request.starts_with(b"POST /b HTTP/1.1\r\n") && sent.request.ends_with(b"\r\n\r\nabc"));
    let sent = go(&server, &raw("/a/302"), &quick()).await;
    assert_eq!((sent.redirects, sent.head), (0, redirect(302, "../b?c=1#part")));
}

#[tokio::test]
async fn redirects_end_somewhere() {
    let server = TestServer::plain(Script::Routes(vec![("/", redirect(302, "/again"))])).await;
    let sent = go(&server, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n", &SendOptions { redirects: Redirects::Always, ..quick() }).await;
    assert_eq!(sent.redirects, 10);
    assert!(sent.problem.unwrap().contains("10 redirects"));
}

#[tokio::test]
async fn redirects_stay_where_they_may_go_and_keep_secrets() {
    let other = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let to = format!("http://localhost:{}/x", other.port());
    let server = TestServer::plain(Script::Reply(redirect(302, &to))).await;
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\nCookie: secret\r\nAuthorization: secret\r\n\r\n";
    let same = go(&server, raw, &SendOptions { redirects: Redirects::SameHost, ..quick() }).await;
    assert_eq!((same.redirects, other.received().len()), (0, 0));

    let in_scope = SendOptions { redirects: Redirects::InScope, ..quick() };
    let rule = |text: &str| Scope { rules: vec![ScopeRule { enabled: true, include: true, text: text.into(), regex: false }] };
    let sent = send(&target(&server), raw, &in_scope, &rule("127.0.0.1")).await.unwrap();
    assert_eq!(sent.redirects, 0);
    let sent = send(&target(&server), raw, &in_scope, &rule("localhost")).await.unwrap();
    assert_eq!((sent.redirects, sent.target.host.as_str()), (1, "localhost"));
    assert!(!String::from_utf8_lossy(&other.received()[0]).contains("secret"));
}

#[tokio::test]
async fn a_path_that_is_none_does_not_end_a_redirect() {
    let routes = vec![("/login", b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()), ("", redirect(302, "login"))];
    let server = TestServer::plain(Script::Routes(routes)).await;
    for target in ["?a=1", "", "\u{e9}", "x"] {
        let request = format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n");
        let options = SendOptions { redirects: Redirects::Always, ..quick() };
        assert_eq!(go(&server, request.as_bytes(), &options).await.body, b"ok", "{target:?}");
    }
}

#[tokio::test]
async fn an_event_stream_is_not_waited_for_forever() {
    let mut pieces = vec![(Duration::ZERO, b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: 0\n\n".to_vec())];
    pieces.extend((0..100).map(|_| (Duration::from_millis(100), b"data: x\n\n".to_vec())));
    let server = TestServer::plain(Script::Chunks(pieces)).await;
    let begun = std::time::Instant::now();
    let options = SendOptions { timeout: Duration::from_secs(1), ..quick() };
    let sent = go(&server, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n", &options).await;
    assert!(begun.elapsed() < Duration::from_secs(3), "{:?}", begun.elapsed());
    assert!(sent.body.starts_with(b"data: 0") && sent.problem.unwrap().contains("goes on without an end"));
}

#[tokio::test]
async fn a_slow_upload_is_not_given_up() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let size = 24_000_000;
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut got = 0;
        let mut part = vec![0; 400_000];
        while got + part.len() <= size {
            got += stream.read_exact(&mut part).await.unwrap();
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await.unwrap();
        std::future::pending::<()>().await;
    });
    let request = [format!("POST / HTTP/1.1\r\nContent-Length: {size}\r\n\r\n").as_bytes(), &vec![b'a'; size]].concat();
    let target = Target { host: "127.0.0.1".into(), port, tls: false, sni: None };
    let options = SendOptions { timeout: Duration::from_millis(1500), ..SendOptions::default() };
    assert_eq!(send(&target, &request, &options, &Scope::default()).await.unwrap().body, b"ok");
}
