//! TLS towards the servers. It talks to all of them, however old they are, and only tells what is wrong with them.

use std::fmt;
use std::pin::Pin;
use std::sync::LazyLock;
use std::time::Duration;

use openssl::error::ErrorStack;
use openssl::ssl::{SslConnector, SslMethod, SslOptions, SslVerifyMode, SslVersion};
use openssl::x509::store::X509StoreBuilder;
use openssl::x509::{X509, X509VerifyResult};
use tokio::net::TcpStream;
use tokio_openssl::SslStream;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

// Known to OpenSSL, but not to its crate.
const IGNORE_UNEXPECTED_EOF: SslOptions = SslOptions::from_bits_retain(1 << 7);
const LEGACY_SERVER_CONNECT: SslOptions = SslOptions::from_bits_retain(1 << 2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsInfo {
    pub version: String,
    /// Why a browser would not trust the server.
    pub verify_error: Option<String>,
    /// Whether it wants to speak HTTP/2.
    pub http2: bool,
}

/// What a server may choose from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    Http1,
    Http2,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TlsError {
    Handshake(String),
    Timeout,
}

impl fmt::Display for TlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TlsError::Handshake(reason) => write!(f, "TLS handshake failed: {reason}"),
            TlsError::Timeout => write!(f, "TLS handshake took too long"),
        }
    }
}

impl std::error::Error for TlsError {}

impl From<ErrorStack> for TlsError {
    fn from(error: ErrorStack) -> TlsError {
        TlsError::Handshake(error.to_string())
    }
}

static CONNECTOR: LazyLock<Result<SslConnector, ErrorStack>> = LazyLock::new(|| {
    let mut builder = SslConnector::builder(SslMethod::tls_client())?;
    builder.set_verify(SslVerifyMode::NONE);
    let mut store = X509StoreBuilder::new()?;
    // The ones of the system. The OpenSSL that comes along does not know where they are.
    for certificate in rustls_native_certs::load_native_certs().certs {
        if let Ok(certificate) = X509::from_der(&certificate) {
            let _ = store.add_cert(certificate); // Some systems have one of them twice.
        }
    }
    builder.set_cert_store(store.build());
    builder.clear_options(SslOptions::NO_TLSV1 | SslOptions::NO_TLSV1_1);
    builder.set_min_proto_version(Some(SslVersion::TLS1))?;
    builder.set_cipher_list("ALL:!aNULL:!eNULL:@SECLEVEL=0")?;
    // Many servers just close the connection at the end of a body, and old ones know nothing of safe renegotiation.
    builder.set_options(IGNORE_UNEXPECTED_EOF | LEGACY_SERVER_CONNECT);
    Ok(builder.build())
});

/// `host` is a name or an address without brackets.
pub async fn connect_tls(stream: TcpStream, host: &str) -> Result<(SslStream<TcpStream>, TlsInfo), TlsError> {
    connect_tls_as(stream, host, Offer::Http1).await
}

/// The same, but the name may be empty: then the server is told none.
pub async fn connect_tls_as(stream: TcpStream, name: &str, offer: Offer) -> Result<(SslStream<TcpStream>, TlsInfo), TlsError> {
    let connector = CONNECTOR.as_ref().map_err(|error| TlsError::Handshake(error.to_string()))?;
    let named = !name.is_empty();
    let mut ssl = connector.configure()?.use_server_name_indication(named).verify_hostname(named).into_ssl(name)?;
    ssl.set_alpn_protos(match offer {
        Offer::Http1 => b"\x08http/1.1",
        Offer::Http2 => b"\x02h2",
        Offer::Both => b"\x02h2\x08http/1.1",
    })?;
    let mut stream = SslStream::new(ssl, stream)?;
    match tokio::time::timeout(CONNECT_TIMEOUT, Pin::new(&mut stream).connect()).await {
        Err(_) => return Err(TlsError::Timeout),
        Ok(Err(error)) => return Err(TlsError::Handshake(reason(&error))),
        Ok(Ok(())) => {}
    }
    let result = stream.ssl().verify_result();
    let info = TlsInfo {
        version: stream.ssl().version_str().to_owned(),
        http2: stream.ssl().selected_alpn_protocol() == Some(b"h2"),
        verify_error: (result != X509VerifyResult::OK).then(|| result.error_string().to_owned()),
    };
    Ok((stream, info))
}

/// The part of an error of OpenSSL that tells people something.
pub fn reason(error: &openssl::ssl::Error) -> String {
    let first = error.ssl_error().and_then(|stack| stack.errors().first().and_then(|error| error.reason()));
    match (first, error.io_error()) {
        (Some(reason), _) => reason.to_owned(),
        (None, Some(error)) => error.to_string(),
        (None, None) => "the connection was closed".to_owned(),
    }
}
