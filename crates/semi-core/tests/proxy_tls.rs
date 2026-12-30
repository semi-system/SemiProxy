mod common;

use std::pin::Pin;
use std::time::{Duration, Instant};

use common::{Setup, expect, read, read_to_end};
use openssl::ssl::{SslConnector, SslMethod, SslVerifyMode};
use openssl::x509::X509;
use openssl::x509::store::X509StoreBuilder;
use semi_core::store::{Side, State};
use semi_testserver::{Script, TestServer, TlsOptions};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio_openssl::SslStream;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
const REQUEST: &[u8] = b"GET /secret HTTP/1.1\r\nHost: x\r\n\r\n";

/// A connection through the proxy, up to where it says that there is one.
async fn connect(setup: &Setup, target: &str) -> TcpStream {
    let mut client = setup.client().await;
    client.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\n") {
        answer.extend(read(&mut client, 1).await);
    }
    assert!(answer.starts_with(b"HTTP/1.1 200 "), "{}", String::from_utf8_lossy(&answer));
    client
}

/// TLS as a browser does it that trusts only the given authority, or everybody.
async fn secure(client: TcpStream, host: &str, trusted: Option<&[u8]>) -> Result<SslStream<TcpStream>, openssl::ssl::Error> {
    let mut connector = SslConnector::builder(SslMethod::tls_client()).unwrap();
    let mut store = X509StoreBuilder::new().unwrap();
    match trusted {
        Some(pem) => store.add_cert(X509::from_pem(pem).unwrap()).unwrap(),
        None => connector.set_verify(SslVerifyMode::NONE),
    }
    connector.set_cert_store(store.build());
    let mut stream = SslStream::new(connector.build().configure().unwrap().into_ssl(host).unwrap(), client).unwrap();
    Pin::new(&mut stream).connect().await?;
    Ok(stream)
}

async fn visit(setup: &Setup, host: &str, port: u16) -> SslStream<TcpStream> {
    let target = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    secure(connect(setup, &target).await, host, Some(&setup.ca.certificate_pem())).await.unwrap()
}

#[tokio::test]
async fn https_is_recorded() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let mut client = visit(&setup, "localhost", server.port()).await;
    expect(&mut client, REQUEST, OK).await;
    expect(&mut client, REQUEST, OK).await;
    assert_eq!(server.received(), [REQUEST.repeat(2)]);
    let row = setup.row_when(2, State::Done).await;
    assert_eq!((row.host.as_str(), row.port, row.tls, row.target.as_str()), ("localhost", server.port(), true, "/secret"));
    assert_eq!((row.tls_version.as_str(), row.status), ("TLSv1.3", Some(200)));
    assert_eq!(setup.message(2, Side::Request).head, REQUEST);
    assert_eq!(setup.message(2, Side::Response).body, b"ok");
}

#[tokio::test]
async fn ipv6_and_punycode_hosts_work() {
    let setup = Setup::new().await;
    let server = TestServer::start("[::1]:0", Script::Reply(OK.to_vec()), Some(TlsOptions::default())).await;
    expect(&mut visit(&setup, "::1", server.port()).await, REQUEST, OK).await;
    assert_eq!(setup.row_when(1, State::Done).await.host, "::1");

    let mut client = visit(&setup, "xn--bcher-kva.invalid", 443).await;
    client.write_all(REQUEST).await.unwrap();
    assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 502 "));
    assert_eq!(setup.row_when(2, State::Failed).await.host, "xn--bcher-kva.invalid");
}

#[tokio::test]
async fn plain_http_inside_connect_is_recorded() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    expect(&mut connect(&setup, &server.addr().to_string()).await, REQUEST, OK).await;
    let row = setup.row_when(1, State::Done).await;
    assert_eq!((row.tls, row.target.as_str()), (false, "/secret"));
}

#[tokio::test]
async fn an_unknown_protocol_passes_through() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Greet(b"\x00\x01 hello".to_vec())).await;
    let mut client = connect(&setup, &server.addr().to_string()).await;
    let begun = Instant::now();
    assert_eq!(read(&mut client, 8).await, b"\x00\x01 hello");
    assert!(begun.elapsed() < Duration::from_secs(1));
    expect(&mut client, b"\xff\xfe", b"\xff\xfe").await;
    assert_eq!(setup.row_when(1, State::Running).await.method, "CONNECT");
    drop(client);
    setup.row_when(1, State::Done).await;
}

/// On a slow network, or on a computer that is busy.
#[tokio::test]
async fn a_client_that_takes_its_time_is_recorded_as_well() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let client = connect(&setup, &format!("localhost:{}", server.port())).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let mut client = secure(client, "localhost", Some(&setup.ca.certificate_pem())).await.expect("our certificate");
    expect(&mut client, REQUEST, OK).await;
    assert_eq!(setup.row_when(1, State::Done).await.target, "/secret");

    // Also if the server cannot be reached: the reason comes as a page.
    let client = connect(&setup, "does-not-exist.invalid:443").await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let mut client = secure(client, "does-not-exist.invalid", Some(&setup.ca.certificate_pem())).await.expect("our certificate");
    client.write_all(REQUEST).await.unwrap();
    assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 502 "));
}

#[tokio::test]
async fn a_client_that_refuses_the_certificate_is_a_row() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let client = connect(&setup, &format!("localhost:{}", server.port())).await;
    let own = X509::from_der(server.certificate()).unwrap().to_pem().unwrap();
    assert!(secure(client, "localhost", Some(&own)).await.is_err());
    let row = setup.row_when(1, State::Failed).await;
    assert!(row.error.as_ref().unwrap().contains("accept the certificate of SemiProxy"), "{row:?}");
    assert_eq!((row.method.as_str(), row.host.as_str(), row.tls), ("CONNECT", "localhost", true));
}

#[tokio::test]
async fn a_client_that_leaves_during_the_handshake_is_a_row() {
    let setup = Setup::new().await;
    let mut client = connect(&setup, "localhost:1").await;
    client.write_all(b"\x16\x03\x01\x02\x00\x01").await.unwrap();
    drop(client);
    assert!(setup.row_when(1, State::Failed).await.error.unwrap().contains("accept the certificate"));
}

#[tokio::test]
async fn a_client_that_only_looks_is_no_row() {
    let setup = Setup::new().await;
    drop(connect(&setup, "localhost:1").await);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(setup.row(1).await, None);
}

#[tokio::test]
async fn a_failed_handshake_with_the_origin_is_a_row_and_a_502() {
    let setup = Setup::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.write_all(b"this is not TLS").await;
        }
    });
    let mut client = visit(&setup, "127.0.0.1", port).await;
    client.write_all(REQUEST).await.unwrap();
    assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 502 "));
    let row = setup.row_when(1, State::Failed).await;
    assert!(row.error.unwrap().contains("TLS"));
}

#[tokio::test]
async fn passthrough_hosts_are_not_opened() {
    let setup = Setup::with(&["LOCALHOST"]).await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let mut client = secure(connect(&setup, &format!("localhost:{}", server.port())).await, "localhost", None).await.unwrap();
    assert_eq!(client.ssl().peer_certificate().unwrap().to_der().unwrap(), server.certificate());
    expect(&mut client, REQUEST, OK).await;
    assert_eq!(setup.row(1).await, None);

    setup.proxy.set_passthrough(vec![]);
    let client = secure(connect(&setup, &format!("localhost:{}", server.port())).await, "localhost", None).await.unwrap();
    assert_ne!(client.ssl().peer_certificate().unwrap().to_der().unwrap(), server.certificate());
}

#[tokio::test]
async fn a_websocket_passes_after_101() {
    let setup = Setup::new().await;
    let switch = b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n";
    let server = TestServer::tls(Script::Upgrade(switch.to_vec()), TlsOptions::default()).await;
    let mut client = visit(&setup, "localhost", server.port()).await;
    let request = b"GET /chat HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n";
    expect(&mut client, request, switch).await;
    expect(&mut client, b"\x81\x02hi", b"\x81\x02hi").await;
    expect(&mut client, b"\x81\x02ho", b"\x81\x02ho").await;
    assert_eq!(setup.row_when(1, State::Running).await.status, Some(101));
    drop(client);
    setup.row_when(1, State::Done).await;
}

#[tokio::test]
async fn a_connect_without_a_port_gets_400() {
    let setup = Setup::new().await;
    for target in ["localhost", "localhost:x", ":443", "[::1:443"] {
        let mut client = setup.client().await;
        client.write_all(format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
        assert!(read_to_end(&mut client).await.starts_with(b"HTTP/1.1 400 "), "{target}");
    }
}

#[tokio::test]
async fn a_client_that_only_knows_the_newest_tls_works() {
    let setup = Setup::new().await;
    let client = connect(&setup, "localhost:1").await;
    let mut connector = SslConnector::builder(SslMethod::tls_client()).unwrap();
    connector.set_verify(SslVerifyMode::NONE);
    connector.set_min_proto_version(Some(openssl::ssl::SslVersion::TLS1_3)).unwrap();
    let mut stream = SslStream::new(connector.build().configure().unwrap().into_ssl("localhost").unwrap(), client).unwrap();
    Pin::new(&mut stream).connect().await.unwrap();
    assert_eq!(stream.ssl().version_str(), "TLSv1.3");
}

/// Servers close connections on which nothing happens, long before a slow client speaks.
#[tokio::test]
async fn a_server_that_loses_patience_says_nothing() {
    let setup = Setup::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { while listener.accept().await.is_ok() {} });
    let client = connect(&setup, &format!("127.0.0.1:{port}")).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let client = secure(client, "127.0.0.1", Some(&setup.ca.certificate_pem())).await;
    assert!(client.is_ok());
    assert_eq!(setup.row(1).await, None);
}

#[tokio::test]
async fn a_certificate_that_is_not_trusted_is_told() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    expect(&mut visit(&setup, "localhost", server.port()).await, REQUEST, OK).await;
    assert!(setup.row_when(1, State::Done).await.verify_error.is_some());
}

#[tokio::test]
async fn a_spare_connection_is_no_failure() {
    let setup = Setup::new().await;
    let server = TestServer::tls(Script::Reply(OK.to_vec()), TlsOptions::default()).await;
    let target = format!("localhost:{}", server.port());
    // It begins, and is dropped as soon as another one works.
    let mut spare = connect(&setup, &target).await;
    spare.write_all(&[22, 3, 1]).await.unwrap();
    let mut client = visit(&setup, "localhost", server.port()).await;
    drop(spare);
    expect(&mut client, REQUEST, OK).await;
    tokio::time::sleep(Duration::from_millis(1300)).await;
    setup.store.flush().await;
    assert_eq!(setup.store.count(), 1);
    assert_eq!(setup.row(1).await.unwrap().method, "GET");
}
