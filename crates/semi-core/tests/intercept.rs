mod common;

use std::time::Duration;

use common::{Setup, expect, read, read_to_end};
use semi_core::proxy::intercept::{Held, InterceptConfig, Verdict};
use semi_core::scope::{Scope, ScopeRule};
use semi_core::store::{Side, State, Version};
use semi_testserver::{Script, TestServer};
use tokio::io::AsyncWriteExt;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

fn on() -> InterceptConfig {
    InterceptConfig { enabled: true, ..InterceptConfig::default() }
}

fn with_responses() -> InterceptConfig {
    InterceptConfig { responses: true, ..on() }
}

fn forward(edited: Option<&[u8]>) -> Verdict {
    Verdict::Forward { edited: edited.map(<[u8]>::to_vec), hold_response: false }
}

/// The messages that are held, once there are so many.
async fn held(setup: &Setup, count: usize) -> Vec<Held> {
    for _ in 0..200 {
        let held = setup.interceptor.held();
        if held.len() == count {
            return held;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{:?}", setup.interceptor.held());
}

async fn ask(setup: &Setup, server: &TestServer, line: &str, rest: &str) -> tokio::net::TcpStream {
    let (method, path) = line.split_once(' ').unwrap();
    let mut client = setup.client().await;
    let request = format!("{method} http://{}{path} HTTP/1.1\r\nHost: x\r\n{rest}", server.addr());
    client.write_all(request.as_bytes()).await.unwrap();
    client
}

#[tokio::test]
async fn a_request_waits_and_goes_on_as_it_was() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut client = ask(&setup, &server, "POST /a?b", "Transfer-Encoding: chunked\r\n\r\n3;x\r\nabc\r\n0\r\n\r\n").await;
    let waiting = held(&setup, 1).await.remove(0);
    assert_eq!((waiting.exchange, waiting.side, waiting.method.as_str(), waiting.length), (1, Side::Request, "POST", 3));
    assert_eq!(waiting.url, format!("http://{}/a?b", server.addr()));
    let content = setup.interceptor.content(waiting.id).unwrap();
    assert_eq!(content, b"POST /a?b HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\nabc");
    assert!(server.received().is_empty());

    assert!(setup.interceptor.answer(waiting.id, forward(None)));
    assert_eq!(read(&mut client, OK.len()).await, OK);
    let expected = b"POST /a?b HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3;x\r\nabc\r\n0\r\n\r\n";
    assert_eq!(server.received(), [expected.to_vec()]);
    assert!(!setup.row_when(1, State::Done).await.edited);
    assert!(!setup.interceptor.answer(waiting.id, Verdict::Drop), "it is gone");
}

#[tokio::test]
async fn a_request_can_be_changed() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut client = ask(&setup, &server, "POST /a", "Content-Length: 3\r\n\r\nabc").await;
    let id = held(&setup, 1).await[0].id;
    setup.interceptor.answer(id, forward(Some(b"PUT /other HTTP/1.1\r\nHost: y\r\nContent-Length: 3\r\n\r\nlonger")));
    assert_eq!(read(&mut client, OK.len()).await, OK);
    let sent = b"PUT /other HTTP/1.1\r\nHost: y\r\nContent-Length: 6\r\n\r\nlonger";
    assert_eq!(server.received(), [sent.to_vec()]);
    let row = setup.row_when(1, State::Done).await;
    assert_eq!((row.edited, row.target.as_str()), (true, "/a"));
    let edited = setup.store.message_of(1, Side::Request, Version::Edited).unwrap().unwrap();
    assert_eq!((edited.head.as_slice(), edited.body.as_slice()), (&sent[..sent.len() - 6], &b"longer"[..]));
    assert_eq!(setup.message(1, Side::Request).body, b"abc");
}

#[tokio::test]
async fn chunks_become_a_length_when_the_body_changes() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut client = ask(&setup, &server, "POST /", "Transfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n").await;
    let id = held(&setup, 1).await[0].id;
    let text = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\nabcd";
    setup.interceptor.answer(id, forward(Some(text)));
    assert_eq!(read(&mut client, OK.len()).await, OK);
    assert_eq!(server.received(), [b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\nabcd".to_vec()]);
}

#[tokio::test]
async fn a_dropped_request_goes_nowhere() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut client = ask(&setup, &server, "GET /", "\r\n").await;
    let id = held(&setup, 1).await[0].id;
    setup.interceptor.answer(id, Verdict::Drop);
    let answer = String::from_utf8(read_to_end(&mut client).await).unwrap();
    assert!(answer.starts_with("HTTP/1.1 502 ") && answer.contains("dropped"), "{answer}");
    assert!(server.received().is_empty());
    assert_eq!(setup.row_when(1, State::Aborted).await.error.as_deref(), Some("The request was dropped"));
}

#[tokio::test]
async fn a_response_can_be_changed() {
    let setup = Setup::new().await;
    setup.interceptor.configure(with_responses());
    let packed = semi_core::codec::encode(semi_core::codec::Codec::Gzip, b"{\"admin\":false}");
    let head = format!("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", packed.len());
    let server = TestServer::plain(Script::Reply([head.as_bytes(), &packed].concat())).await;
    let mut client = ask(&setup, &server, "GET /", "\r\n").await;
    let id = held(&setup, 1).await[0].id;
    setup.interceptor.answer(id, forward(None));
    let waiting = held(&setup, 1).await.remove(0);
    assert_eq!((waiting.side, waiting.status), (Side::Response, Some(200)));
    let content = setup.interceptor.content(waiting.id).unwrap();
    assert_eq!(content, [head.as_bytes(), b"{\"admin\":false}"].concat());
    let changed = String::from_utf8(content).unwrap().replace("false", "true");
    setup.interceptor.answer(waiting.id, forward(Some(changed.as_bytes())));
    let expected = b"HTTP/1.1 200 OK\r\nContent-Length: 14\r\n\r\n{\"admin\":true}";
    assert_eq!(read(&mut client, expected.len()).await, expected);
    setup.row_when(1, State::Done).await;
    assert_eq!(setup.message(1, Side::Response).body, packed);
    assert_eq!(setup.store.message_of(1, Side::Response, Version::Edited).unwrap().unwrap().body, b"{\"admin\":true}");
}

#[tokio::test]
async fn a_response_that_is_not_changed_stays_as_it_was() {
    let setup = Setup::new().await;
    setup.interceptor.configure(with_responses());
    let answer = b"HTTP/1.1 200  Fine\r\nx:1\r\nTransfer-Encoding: chunked\r\n\r\n2;a\r\nok\r\n0\r\nT: r\r\n\r\n";
    let server = TestServer::plain(Script::Reply(answer.to_vec())).await;
    let mut client = ask(&setup, &server, "GET /", "\r\n").await;
    for _ in 0..2 {
        let id = held(&setup, 1).await[0].id;
        setup.interceptor.answer(id, forward(None));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(read(&mut client, answer.len()).await, answer);
    assert_eq!(setup.row_when(1, State::Done).await.length, 2);
    // The connection is good for more.
    setup.interceptor.configure(InterceptConfig::default());
    expect(&mut client, format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes(), answer).await;
}

#[tokio::test]
async fn a_dropped_response_does_not_arrive() {
    let setup = Setup::new().await;
    setup.interceptor.configure(with_responses());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut client = ask(&setup, &server, "GET /", "\r\n").await;
    let id = held(&setup, 1).await[0].id;
    setup.interceptor.answer(id, forward(None));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let id = held(&setup, 1).await[0].id;
    setup.interceptor.answer(id, Verdict::Drop);
    assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 502 "));
    assert_eq!(setup.row_when(1, State::Aborted).await.error.as_deref(), Some("The response was dropped"));
    assert_eq!(setup.message(1, Side::Response).body, b"ok");
}

#[tokio::test]
async fn one_response_can_be_wanted_alone() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let _client = ask(&setup, &server, "GET /", "\r\n").await;
    let id = held(&setup, 1).await[0].id;
    setup.interceptor.answer(id, Verdict::Forward { edited: None, hold_response: true });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(held(&setup, 1).await[0].side, Side::Response);
}

#[tokio::test]
async fn a_client_that_gives_up_leaves_the_queue() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let client = ask(&setup, &server, "GET /", "\r\n").await;
    held(&setup, 1).await;
    drop(client);
    held(&setup, 0).await;
    setup.row_when(1, State::Aborted).await;
    assert!(server.received().is_empty());
}

#[tokio::test]
async fn turning_it_off_lets_everything_go() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut clients = Vec::new();
    for _ in 0..3 {
        clients.push(ask(&setup, &server, "GET /", "\r\n").await);
    }
    // They do not wait for each other, and the oldest is first.
    let waiting = held(&setup, 3).await;
    assert!(waiting.is_sorted_by_key(|held| held.id));
    setup.interceptor.answer(waiting[1].id, forward(None));
    held(&setup, 2).await;
    setup.interceptor.configure(InterceptConfig::default());
    for client in &mut clients {
        assert_eq!(read(client, OK.len()).await, OK);
    }
    assert!(setup.interceptor.held().is_empty());
}

#[tokio::test]
async fn everything_can_go_while_it_stays_on() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let mut client = ask(&setup, &server, "GET /", "\r\n").await;
    held(&setup, 1).await;
    setup.interceptor.forward_all();
    assert_eq!(read(&mut client, OK.len()).await, OK);
    let _other = ask(&setup, &server, "GET /", "\r\n").await;
    held(&setup, 1).await;
}

#[tokio::test]
async fn pictures_and_other_places_do_not_wait() {
    let setup = Setup::new().await;
    setup.interceptor.configure(InterceptConfig { in_scope_only: true, ..on() });
    let rule = ScopeRule { enabled: true, include: true, text: "127.0.0.1/app".into(), regex: false };
    setup.interceptor.set_scope(Scope { rules: vec![rule] });
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    for path in ["/app/logo.PNG?v=1", "/app/style.css", "/app/a.woff2", "/elsewhere"] {
        let mut client = ask(&setup, &server, &format!("GET {path}"), "\r\n").await;
        assert_eq!(read(&mut client, OK.len()).await, OK, "{path}");
    }
    let _client = ask(&setup, &server, "GET /app/page.php?file=a.png", "\r\n").await;
    held(&setup, 1).await;
}

#[tokio::test]
async fn what_cannot_be_held_passes() {
    let setup = Setup::new().await;
    setup.interceptor.configure(with_responses());
    let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: 1\n\n".to_vec();
    let server = TestServer::plain(Script::Chunks(vec![(Duration::ZERO, head.clone())])).await;
    let mut client = ask(&setup, &server, "GET /", "\r\n").await;
    let id = held(&setup, 1).await[0].id;
    setup.interceptor.answer(id, forward(None));
    // Nobody knows when such a response ends.
    assert_eq!(read(&mut client, head.len()).await, head);

    let size = 40 << 20;
    let large = [format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n").into_bytes(), vec![b'x'; size]].concat();
    let server = TestServer::plain(Script::Reply(large.clone())).await;
    let mut client = ask(&setup, &server, "GET /", "\r\n").await;
    let id = held(&setup, 1).await[0].id;
    setup.interceptor.answer(id, forward(None));
    assert!(read(&mut client, large.len()).await == large);
}

#[tokio::test]
async fn stopping_does_not_wait_for_anybody() {
    let setup = Setup::new().await;
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let _client = ask(&setup, &server, "GET /", "\r\n").await;
    held(&setup, 1).await;
    let Setup { proxy, store, interceptor, .. } = setup;
    tokio::time::timeout(Duration::from_secs(2), proxy.stop()).await.unwrap();
    store.flush().await;
    assert_eq!(store.rows(&[1]).unwrap()[0].state, State::Aborted);
    assert!(interceptor.held().is_empty());
}

#[tokio::test]
async fn changes_are_told() {
    let setup = Setup::new().await;
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    setup.interceptor.observe(move || {
        let _ = tell.send(());
    });
    setup.interceptor.configure(on());
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let _client = ask(&setup, &server, "GET /", "\r\n").await;
    tokio::time::timeout(Duration::from_secs(5), told.recv()).await.unwrap().unwrap();
    assert_eq!(setup.interceptor.held().len(), 1);
}

#[tokio::test]
async fn what_is_too_large_to_be_held_says_so() {
    let setup = Setup::new().await;
    setup.interceptor.configure(InterceptConfig { enabled: true, ..InterceptConfig::default() });
    // The test server would take its time for so much.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut left = 33 << 20;
        let mut part = vec![0; 1 << 20];
        while left > 0 {
            left -= tokio::io::AsyncReadExt::read(&mut stream, &mut part).await.unwrap().min(left);
        }
        tokio::io::AsyncWriteExt::write_all(&mut stream, b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").await.unwrap();
        std::future::pending::<()>().await;
    });
    let mut client = setup.client().await;
    let head = format!("POST http://{addr}/ HTTP/1.1\r\nContent-Length: {}\r\n\r\n", 33 << 20);
    tokio::io::AsyncWriteExt::write_all(&mut client, head.as_bytes()).await.unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut client, &vec![b'x'; 33 << 20]).await.unwrap();
    let row = setup.row_when(1, semi_core::store::State::Done).await;
    assert_eq!(row.error.as_deref(), Some("The request was passed on without being held. It is larger than 32 MB"));
}
