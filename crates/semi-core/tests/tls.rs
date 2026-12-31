use std::pin::Pin;

use openssl::ssl::{SslConnector, SslMethod, SslVersion};
use openssl::x509::X509;
use openssl::x509::store::X509StoreBuilder;
use semi_core::ca::CertAuthority;
use semi_core::tls::{Offer, TlsError, connect_tls_as};
use semi_testserver::{Script, TestServer, TlsOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio::net::{TcpListener, TcpStream};
use tokio_openssl::SslStream;

/// Connects as a browser that trusts nobody but this authority.
async fn visit(ca: &CertAuthority, host: &str) -> Result<SslStream<DuplexStream>, openssl::ssl::Error> {
    let (ours, theirs) = duplex(16 * 1024);
    let acceptor = ca.acceptor(host, false).unwrap();
    tokio::spawn(async move {
        let ssl = openssl::ssl::Ssl::new(acceptor.context()).unwrap();
        let mut stream = SslStream::new(ssl, theirs).unwrap();
        if Pin::new(&mut stream).accept().await.is_ok() {
            let _ = stream.read(&mut [0; 1]).await;
        }
    });
    let mut store = X509StoreBuilder::new().unwrap();
    store.add_cert(X509::from_pem(&ca.certificate_pem()).unwrap()).unwrap();
    let mut connector = SslConnector::builder(SslMethod::tls_client()).unwrap();
    connector.set_cert_store(store.build());
    connector.set_alpn_protos(b"\x02h2\x08http/1.1").unwrap();
    let ssl = connector.build().configure().unwrap().into_ssl(host).unwrap();
    let mut stream = SslStream::new(ssl, ours).unwrap();
    Pin::new(&mut stream).connect().await?;
    Ok(stream)
}

#[test]
fn the_same_authority_comes_back() {
    let folder = tempfile::tempdir().unwrap();
    let first = CertAuthority::load_or_create(folder.path()).unwrap();
    let second = CertAuthority::load_or_create(folder.path()).unwrap();
    assert_eq!(first.spki_hash(), second.spki_hash());
    assert_eq!(first.certificate_der(), second.certificate_der());
    let other = tempfile::tempdir().unwrap();
    assert_ne!(CertAuthority::load_or_create(other.path()).unwrap().spki_hash(), first.spki_hash());
}

#[test]
fn what_is_exported_has_no_key() {
    let folder = tempfile::tempdir().unwrap();
    let ca = CertAuthority::load_or_create(folder.path()).unwrap();
    let pem = String::from_utf8(ca.certificate_pem()).unwrap();
    assert!(pem.contains("BEGIN CERTIFICATE") && !pem.contains("PRIVATE"));
    assert_eq!(X509::from_der(&ca.certificate_der()).unwrap().to_pem().unwrap(), pem.into_bytes());
}

#[test]
fn a_damaged_file_is_an_error_and_stays() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("ca.pem"), "damaged").unwrap();
    assert!(CertAuthority::load_or_create(folder.path()).is_err());
    assert_eq!(std::fs::read(folder.path().join("ca.pem")).unwrap(), b"damaged");
}

#[cfg(unix)]
#[test]
fn only_the_owner_reads_the_key() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    CertAuthority::load_or_create(folder.path()).unwrap();
    let mode = std::fs::metadata(folder.path().join("ca.pem")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[tokio::test]
async fn leaf_is_valid_for_the_host() {
    let folder = tempfile::tempdir().unwrap();
    let ca = CertAuthority::load_or_create(folder.path()).unwrap();
    let long = format!("{}.example.test", ["a"; 40].join("."));
    for host in ["example.test", "127.0.0.1", "::1", "xn--bcher-kva.test", &long] {
        let stream = visit(&ca, host).await.unwrap_or_else(|error| panic!("{host}: {error}"));
        assert_eq!(stream.ssl().selected_alpn_protocol(), Some(&b"http/1.1"[..]));
    }
}

#[tokio::test]
async fn chain_contains_the_authority() {
    let folder = tempfile::tempdir().unwrap();
    let ca = CertAuthority::load_or_create(folder.path()).unwrap();
    let stream = visit(&ca, "example.test").await.unwrap();
    let found = stream.ssl().peer_cert_chain().unwrap().iter().any(|certificate| {
        let key = certificate.public_key().unwrap().public_key_to_der().unwrap();
        openssl::base64::encode_block(&openssl::sha::sha256(&key)) == ca.spki_hash()
    });
    assert!(found);
}

fn reply() -> Script {
    Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec())
}

#[tokio::test]
async fn speaks_to_tls_1_0_servers() {
    for (version, name) in [(SslVersion::TLS1, "TLSv1"), (SslVersion::TLS1_1, "TLSv1.1"), (SslVersion::TLS1_3, "TLSv1.3")] {
        let server = TestServer::tls(reply(), TlsOptions { newest: Some(version), ..Default::default() }).await;
        let (mut stream, info) = connect_tls_as(TcpStream::connect(server.addr()).await.unwrap(), "localhost", Offer::Http1).await.unwrap();
        assert_eq!(info.version, name);
        stream.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
        let mut answer = [0; 15];
        stream.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"HTTP/1.1 200 OK");
    }
}

#[tokio::test]
async fn a_bad_certificate_is_reported_not_refused() {
    let server = TestServer::tls(reply(), TlsOptions { expired: true, ..Default::default() }).await;
    let (_, info) = connect_tls_as(TcpStream::connect(server.addr()).await.unwrap(), "localhost", Offer::Http1).await.unwrap();
    assert!(info.verify_error.is_some());
}

#[tokio::test]
async fn a_server_without_tls_is_an_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
    });
    let error = connect_tls_as(TcpStream::connect(addr).await.unwrap(), "localhost", Offer::Http1).await.err().unwrap();
    assert!(matches!(error, TlsError::Handshake(_)), "{error}");
}
