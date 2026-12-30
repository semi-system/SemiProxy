//! Servers on this computer for tests. They keep every byte they are sent and answer with exactly what they are told to.

mod http2;

use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use openssl::asn1::Asn1Time;
use openssl::bn::BigNum;
use openssl::ec::{EcGroup, EcKey};
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::PKey;
use openssl::ssl::{AlpnError, NameType, Ssl, SslContext, SslMethod, SslVersion, select_next_proto};
use openssl::x509::extension::SubjectAlternativeName;
use openssl::x509::{X509Builder, X509NameBuilder};
use semi_http::{BodyReader, parse_head, request_framing};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio_openssl::SslStream;

#[derive(Clone)]
pub enum Script {
    /// The same answer to every request. The connection stays open.
    Reply(Vec<u8>),
    /// The first answer whose path is the start of the target.
    Routes(Vec<(&'static str, Vec<u8>)>),
    /// To every request these pieces, each after its delay. The connection stays open.
    Chunks(Vec<(Duration, Vec<u8>)>),
    /// One answer, and then the connection is closed.
    CloseAfter(Vec<u8>),
    /// An answer to the first request. After it everything comes back as it was sent.
    Upgrade(Vec<u8>),
    /// Speaks first. After it everything comes back as it was sent.
    Greet(Vec<u8>),
}

#[derive(Clone, Default)]
pub struct TlsOptions {
    /// The newest version that it knows.
    pub newest: Option<SslVersion>,
    pub expired: bool,
    /// Speaks HTTP/2 with those that can. Then `received` has every request for itself, written as in HTTP/1.
    pub http2: bool,
    /// Speaks nothing else.
    pub only_http2: bool,
    /// What comes after every body with HTTP/2.
    pub trailers: Vec<(&'static str, &'static str)>,
}

pub struct TestServer {
    addr: SocketAddr,
    received: Arc<Mutex<Vec<Vec<u8>>>>,
    names: Arc<Mutex<Vec<Option<String>>>>,
    certificate: Vec<u8>,
    hang_up: broadcast::Sender<()>,
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestServer {
    pub async fn plain(script: Script) -> TestServer {
        TestServer::start("127.0.0.1:0", script, None).await
    }

    pub async fn tls(script: Script, options: TlsOptions) -> TestServer {
        TestServer::start("127.0.0.1:0", script, Some(options)).await
    }

    pub async fn start(address: &str, script: Script, options: Option<TlsOptions>) -> TestServer {
        let listener = TcpListener::bind(address).await.expect("a free port");
        let addr = listener.local_addr().expect("an address");
        let received = Arc::new(Mutex::new(Vec::new()));
        let trailers = options.as_ref().map(|options| options.trailers.clone()).unwrap_or_default();
        let (context, certificate) = match options.map(|options| tls_context(&options)) {
            Some((context, certificate)) => (Some(context), certificate),
            None => (None, Vec::new()),
        };
        let names = Arc::new(Mutex::new(Vec::new()));
        let (all, seen) = (received.clone(), names.clone());
        let (hanging_up, _) = broadcast::channel(1);
        let ends = hanging_up.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (script, context, all, seen, trailers) = (script.clone(), context.clone(), all.clone(), seen.clone(), trailers.clone());
                let hang_up = ends.subscribe();
                tokio::spawn(async move {
                    let _ = stream.set_nodelay(true);
                    match context {
                        None => serve(stream, script, all).await,
                        Some(context) => {
                            let ssl = Ssl::new(&context).expect("a session");
                            let mut stream = SslStream::new(ssl, stream).expect("a stream");
                            if Pin::new(&mut stream).accept().await.is_ok() {
                                let name = stream.ssl().servername(NameType::HOST_NAME).map(str::to_owned);
                                seen.lock().expect("no panic elsewhere").push(name);
                                if stream.ssl().selected_alpn_protocol() == Some(b"h2") {
                                    http2::serve(stream, script, all, trailers, hang_up).await;
                                } else {
                                    serve(stream, script, all).await;
                                }
                            }
                        }
                    }
                });
            }
        });
        TestServer { addr, received, names, certificate, hang_up: hanging_up, task }
    }

    /// Closes all connections that speak HTTP/2.
    pub fn hang_up(&self) {
        let _ = self.hang_up.send(());
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Exactly what has arrived, for every connection.
    pub fn received(&self) -> Vec<Vec<u8>> {
        self.received.lock().expect("no panic elsewhere").clone()
    }

    /// The name in the TLS handshake, for every connection.
    pub fn names(&self) -> Vec<Option<String>> {
        self.names.lock().expect("no panic elsewhere").clone()
    }

    /// The certificate it shows, as DER.
    pub fn certificate(&self) -> &[u8] {
        &self.certificate
    }
}

async fn serve(mut stream: impl AsyncRead + AsyncWrite + Unpin, script: Script, all: Arc<Mutex<Vec<Vec<u8>>>>) {
    let index = {
        let mut all = all.lock().expect("no panic elsewhere");
        all.push(Vec::new());
        all.len() - 1
    };
    let mut buffer = Vec::new();
    if let Script::Greet(greeting) = &script {
        let _ = stream.write_all(greeting).await;
        return echo(&mut stream, index, &all).await;
    }
    loop {
        while whole_request(&buffer).is_none() {
            let mut part = [0; 16 * 1024];
            match stream.read(&mut part).await {
                Ok(size) if size > 0 => {
                    all.lock().expect("no panic elsewhere")[index].extend_from_slice(&part[..size]);
                    buffer.extend_from_slice(&part[..size]);
                }
                _ => return,
            }
        }
        let request: Vec<u8> = buffer.drain(..whole_request(&buffer).unwrap_or(0)).collect();
        let target = String::from_utf8_lossy(request.split(|&byte| byte == b' ').nth(1).unwrap_or_default()).into_owned();
        match &script {
            Script::Reply(answer) => {
                if stream.write_all(answer).await.is_err() {
                    return;
                }
            }
            Script::Routes(routes) => {
                let answer = routes.iter().find(|(path, _)| target.starts_with(path)).map_or(&b""[..], |(_, answer)| answer);
                if answer.is_empty() || stream.write_all(answer).await.is_err() {
                    return;
                }
            }
            Script::Chunks(pieces) => {
                for (delay, piece) in pieces {
                    tokio::time::sleep(*delay).await;
                    if stream.write_all(piece).await.is_err() {
                        return;
                    }
                }
            }
            Script::CloseAfter(answer) => {
                let _ = stream.write_all(answer).await;
                let _ = stream.shutdown().await;
                return;
            }
            Script::Upgrade(answer) => {
                let _ = stream.write_all(answer).await;
                return echo(&mut stream, index, &all).await;
            }
            Script::Greet(_) => return,
        }
    }
}

async fn echo(stream: &mut (impl AsyncRead + AsyncWrite + Unpin), index: usize, all: &Mutex<Vec<Vec<u8>>>) {
    let mut part = [0; 16 * 1024];
    while let Ok(size @ 1..) = stream.read(&mut part).await {
        all.lock().expect("no panic elsewhere")[index].extend_from_slice(&part[..size]);
        if stream.write_all(&part[..size]).await.is_err() {
            return;
        }
    }
}

/// The length of the request at the start, once all of it is there.
fn whole_request(buffer: &[u8]) -> Option<usize> {
    let head = parse_head(buffer).ok()??;
    let start = head.raw().len();
    let framing = request_framing(&head).ok()?;
    let progress = BodyReader::new(framing).feed(&buffer[start..], &mut Vec::new()).ok()?;
    progress.done.then_some(start + progress.consumed)
}

fn tls_context(options: &TlsOptions) -> (SslContext, Vec<u8>) {
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).expect("a curve");
    let key = PKey::from_ec_key(EcKey::generate(&group).expect("a key")).expect("a key");
    let mut name = X509NameBuilder::new().expect("a name");
    name.append_entry_by_text("CN", "Test server").expect("a name");
    let name = name.build();
    let mut builder = X509Builder::new().expect("a certificate");
    let days = |days: i64| Asn1Time::from_unix(1_700_000_000 + days * 86_400).expect("a time");
    let serial = BigNum::from_u32(1).and_then(|n| n.to_asn1_integer()).expect("a number");
    builder.set_version(2).expect("version 3");
    builder.set_serial_number(&serial).expect("a number");
    builder.set_subject_name(&name).expect("a name");
    builder.set_issuer_name(&name).expect("a name");
    builder.set_pubkey(&key).expect("a key");
    builder.set_not_before(&days(0)).expect("a time");
    builder.set_not_after(&days(if options.expired { 1 } else { 36_500 })).expect("a time");
    let names = SubjectAlternativeName::new().dns("localhost").ip("127.0.0.1").build(&builder.x509v3_context(None, None)).expect("names");
    builder.append_extension(names).expect("names");
    builder.sign(&key, MessageDigest::sha256()).expect("a signature");
    let certificate = builder.build();

    let mut context = SslContext::builder(SslMethod::tls_server()).expect("a context");
    context.set_min_proto_version(Some(SslVersion::TLS1)).expect("a version");
    context.set_max_proto_version(options.newest).expect("a version");
    context.set_cipher_list("ALL:@SECLEVEL=0").expect("ciphers");
    context.set_private_key(&key).expect("a key");
    context.set_certificate(&certificate).expect("a certificate");
    let known: &'static [u8] = match (options.http2, options.only_http2) {
        (_, true) => b"\x02h2",
        (true, _) => b"\x02h2\x08http/1.1",
        _ => b"\x08http/1.1",
    };
    let strict = options.only_http2;
    context.set_alpn_select_callback(move |_, offered| {
        select_next_proto(known, offered).ok_or(if strict { AlpnError::ALERT_FATAL } else { AlpnError::NOACK })
    });
    (context.build(), certificate.to_der().expect("a certificate"))
}
