//! Another proxy on the way. For HTTP a second SemiProxy is one.

mod common;

use std::sync::{Arc, Mutex};

use common::{Setup, expect, read};
use semi_core::proxy::upstream::{Route, Upstream, UpstreamKind};
use semi_core::scope::Scope;
use semi_core::sender::{SendOptions, Target, send};
use semi_core::store::{Side, State};
use semi_testserver::{Script, TestServer, TlsOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

fn upstream(kind: UpstreamKind, port: u16, user: &str) -> Upstream {
    let password = if user.is_empty() { "" } else { "secret" };
    Upstream { kind, host: "127.0.0.1".into(), port, user: user.into(), password: password.into(), except: Vec::new() }
}

fn target(server: &TestServer, tls: bool) -> Target {
    Target { host: "localhost".into(), port: server.port(), tls, sni: None }
}

/// A small one that writes down what it was asked for, and lets nobody in without the password.
async fn socks(user: Option<&'static str>) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let all = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let all = all.clone();
            tokio::spawn(async move {
                let count = usize::from(read(&mut stream, 2).await[1]);
                let methods = read(&mut stream, count).await;
                if let Some(user) = user {
                    if !methods.contains(&2) {
                        return stream.write_all(&[5, 255]).await.unwrap();
                    }
                    stream.write_all(&[5, 2]).await.unwrap();
                    let length = read(&mut stream, 2).await[1];
                    let name = read(&mut stream, length.into()).await;
                    let length = read(&mut stream, 1).await[0];
                    let password = read(&mut stream, length.into()).await;
                    let fine = name == user.as_bytes() && password == b"secret";
                    stream.write_all(&[1, u8::from(!fine)]).await.unwrap();
                    if !fine {
                        return;
                    }
                } else {
                    stream.write_all(&[5, 0]).await.unwrap();
                }
                let head = read(&mut stream, 5).await;
                assert_eq!(head[..4], [5, 1, 0, 3]);
                let name = String::from_utf8(read(&mut stream, head[4].into()).await).unwrap();
                let port = stream.read_u16().await.unwrap();
                all.lock().unwrap().push(format!("{name}:{port}"));
                match TcpStream::connect((name.as_str(), port)).await {
                    Ok(mut server) => {
                        stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                        let _ = copy_bidirectional(&mut stream, &mut server).await;
                    }
                    Err(_) => stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap(),
                }
            });
        }
    });
    (port, asked)
}

fn through(upstream: Upstream) -> SendOptions {
    SendOptions { route: Some(Arc::new(upstream)), ..SendOptions::default() }
}

#[tokio::test]
async fn http_without_tls_names_the_address() {
    let other = Setup::new().await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let options = through(upstream(UpstreamKind::Http, other.addr.port(), "ada"));
    let request = b"GET /a?b HTTP/1.1\r\nHost: x\r\n\r\n";
    let sent = send(&target(&server, false), request, &options, &Scope::default()).await.unwrap();
    assert_eq!((sent.body.as_slice(), sent.request.as_slice()), (&b"ok"[..], &request[..]));
    // The other proxy has taken the address away again, but the password is only for proxies.
    let head = other.row_when(1, State::Done).await.id;
    let head = other.message(head, Side::Request).head;
    assert_eq!(String::from_utf8_lossy(&head), "GET /a?b HTTP/1.1\r\nHost: x\r\n\r\n");
}

#[tokio::test]
async fn https_goes_through_a_tunnel() {
    let other = Setup::with(&["localhost"]).await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions { http2: true, ..TlsOptions::default() }).await;
    let options = through(upstream(UpstreamKind::Http, other.addr.port(), ""));
    for version in ["HTTP/1.1", "HTTP/2"] {
        let request = format!("GET / {version}\r\nHost: x\r\n\r\n");
        assert_eq!(send(&target(&server, true), request.as_bytes(), &options, &Scope::default()).await.unwrap().body, b"ok");
    }
    assert_eq!(server.names().len(), 2);
}

#[tokio::test]
async fn socks_gets_the_name() {
    let (port, asked) = socks(None).await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let options = through(upstream(UpstreamKind::Socks5, port, ""));
    assert_eq!(send(&target(&server, false), b"GET / HTTP/1.1\r\n\r\n", &options, &Scope::default()).await.unwrap().body, b"ok");
    assert_eq!(server.received(), [b"GET / HTTP/1.1\r\n\r\n"]);
    assert_eq!(*asked.lock().unwrap(), [format!("localhost:{}", server.port())]);
}

#[tokio::test]
async fn passwords_are_checked() {
    let (port, _) = socks(Some("ada")).await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let ask = async |user: &str| {
        let options = through(upstream(UpstreamKind::Socks5, port, user));
        send(&target(&server, false), b"GET / HTTP/1.1\r\n\r\n", &options, &Scope::default()).await
    };
    assert_eq!(ask("ada").await.unwrap().body, b"ok");
    assert_eq!(ask("bob").await.unwrap_err(), format!("The upstream proxy 127.0.0.1:{port} wants another user name or password"));
    assert!(ask("").await.unwrap_err().contains("wants to know who you are"));

    let strict =
        TestServer::plain(Script::Reply(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n".to_vec())).await;
    let options = through(upstream(UpstreamKind::Http, strict.port(), "ada"));
    let error = send(&target(&server, true), b"GET / HTTP/1.1\r\n\r\n", &options, &Scope::default()).await.unwrap_err();
    assert!(error.ends_with("wants another user name or password"), "{error}");
    let received = String::from_utf8(strict.received()[0].clone()).unwrap();
    assert!(received.contains("\r\nProxy-Authorization: Basic YWRhOnNlY3JldA==\r\n"), "{received}");
}

#[tokio::test]
async fn the_proxy_uses_it_but_not_for_everybody() {
    let setup = Setup::new().await;
    let (port, asked) = socks(None).await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let port_of = server.port();
    let ask = async |host: &str| {
        let mut client = setup.client().await;
        expect(&mut client, format!("GET http://{host}:{port_of}/ HTTP/1.1\r\n\r\n").as_bytes(), OK).await;
    };
    let route: Route = Some(Arc::new(Upstream { except: vec!["*.0.0.1".into()], ..upstream(UpstreamKind::Socks5, port, "") }));
    setup.proxy.set_upstream(route);
    ask("localhost").await;
    ask("127.0.0.1").await;
    assert_eq!(*asked.lock().unwrap(), [format!("localhost:{port_of}")]);
    setup.proxy.set_upstream(None);
    ask("localhost").await;
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn it_may_not_be_there() {
    let setup = Setup::new().await;
    setup.proxy.set_upstream(Some(Arc::new(upstream(UpstreamKind::Http, 1, ""))));
    let mut client = setup.client().await;
    client.write_all(b"GET http://example.test/ HTTP/1.1\r\n\r\n").await.unwrap();
    let answer = String::from_utf8(common::read_to_end(&mut client).await).unwrap();
    assert!(answer.contains("The upstream proxy 127.0.0.1:1 cannot be reached"), "{answer}");
}

#[tokio::test]
async fn websockets_get_a_tunnel_and_a_wrong_password_is_told() {
    let setup = Setup::new().await;
    let strict =
        TestServer::plain(Script::Reply(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n".to_vec())).await;
    setup.proxy.set_upstream(Some(Arc::new(upstream(UpstreamKind::Http, strict.port(), "ada"))));
    for (request, first) in [
        ("GET http://a.test/ HTTP/1.1\r\n\r\n", "GET http://a.test/ "),
        ("GET http://a.test/ws HTTP/1.1\r\nUpgrade: websocket\r\n\r\n", "CONNECT a.test:80 "),
    ] {
        let mut client = setup.client().await;
        client.write_all(request.as_bytes()).await.unwrap();
        let answer = String::from_utf8(common::read_to_end(&mut client).await).unwrap();
        // A browser would ask the user for a password of its own.
        assert!(answer.starts_with("HTTP/1.1 502 ") && answer.contains("wants another user name or password"), "{answer}");
        assert!(strict.received().last().unwrap().starts_with(first.as_bytes()));
    }
}
