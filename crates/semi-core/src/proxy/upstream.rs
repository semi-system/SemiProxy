//! Another proxy on the way to the servers, such as the one of a company or an SSH tunnel.

use std::fmt;
use std::sync::Arc;

use base64::Engine as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// What a proxy says before a connection is there does not have to be longer.
const LONGEST_ANSWER: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamKind {
    Http,
    Socks5,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Upstream {
    pub kind: UpstreamKind,
    /// A name or an address without brackets.
    pub host: String,
    pub port: u16,
    /// Empty if it asks nobody who they are.
    pub user: String,
    pub password: String,
    /// Hosts that are reached without it: a name, or `*.` and a name for everything below it.
    pub except: Vec<String>,
}

/// Without the password, which has no place in any log.
impl fmt::Debug for Upstream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} {}:{}", self.kind, self.host, self.port)
    }
}

const WRONG: &str = "wants another user name or password";

/// `None` is the direct way.
pub type Route = Option<Arc<Upstream>>;

/// How requests have to look for a proxy that is told every address, as it is for HTTP without TLS.
#[derive(Clone)]
pub(crate) struct Forward {
    /// The address without a path.
    base: String,
    credentials: Option<String>,
    refusal: String,
}

/// Whether one of the entries means this host.
pub(crate) fn names(entries: &[String], host: &str) -> bool {
    entries.iter().any(|entry| match entry.strip_prefix("*.") {
        Some(parent) => {
            let start = host.len().checked_sub(parent.len() + 1);
            start.and_then(|start| host.get(start..)).is_some_and(|end| end.starts_with('.') && end[1..].eq_ignore_ascii_case(parent))
        }
        None => entry.eq_ignore_ascii_case(host),
    })
}

/// The other proxy, if it is on the way to this host.
pub(crate) fn on_the_way<'a>(route: &'a Route, host: &str) -> Option<&'a Upstream> {
    route.as_deref().filter(|upstream| !names(&upstream.except, host))
}

impl Forward {
    pub fn new(upstream: &Upstream, base: String) -> Forward {
        Forward { base, credentials: upstream.credentials(), refusal: upstream.says(WRONG) }
    }

    /// What a 407 means, which is not for the client: it knows nothing of this proxy.
    pub fn refusal(&self) -> String {
        self.refusal.clone()
    }

    /// The head as the proxy wants it. What is no request goes on as it is.
    pub fn dress(&self, head: &[u8]) -> Vec<u8> {
        let end = head.iter().position(|&byte| byte == b'\n').map_or(head.len(), |at| at + 1);
        let (line, rest) = head.split_at(end);
        let Some(space) = line.iter().position(|&byte| byte == b' ').filter(|&at| line.get(at + 1) == Some(&b'/')) else {
            return head.to_vec();
        };
        let own = self.credentials.as_ref().map_or(String::new(), |credentials| format!("Proxy-Authorization: Basic {credentials}\r\n"));
        [&line[..=space], self.base.as_bytes(), &line[space + 1..], own.as_bytes(), rest].concat()
    }
}

impl Upstream {
    fn credentials(&self) -> Option<String> {
        (!self.user.is_empty()).then(|| base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", self.user, self.password)))
    }

    fn says(&self, why: &str) -> String {
        format!("The upstream proxy {}:{} {why}", self.host, self.port)
    }

    /// Asks it for a connection to a server. Afterwards the stream is one to that server.
    pub(crate) async fn open(&self, stream: &mut TcpStream, host: &str, port: u16) -> Result<(), String> {
        let asked = match self.kind {
            UpstreamKind::Http => self.ask_http(stream, host, port).await,
            UpstreamKind::Socks5 => self.ask_socks(stream, host, port).await,
        };
        asked.map_err(|error| match error {
            Refusal::Said(why) => self.says(&why),
            Refusal::Left => self.says("closed the connection"),
        })
    }

    async fn ask_http(&self, stream: &mut TcpStream, host: &str, port: u16) -> Result<(), Refusal> {
        let host = if host.contains(':') { format!("[{host}]") } else { host.to_owned() };
        let own = self.credentials().map_or(String::new(), |credentials| format!("Proxy-Authorization: Basic {credentials}\r\n"));
        let request = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n{own}\r\n");
        stream.write_all(request.as_bytes()).await?;
        // One byte after the other: what comes after the end is of the server, and has to stay where it is.
        let mut answer = Vec::new();
        while !answer.ends_with(b"\r\n\r\n") && !answer.ends_with(b"\n\n") {
            answer.push(stream.read_u8().await?);
            if answer.len() > LONGEST_ANSWER {
                return Err(Refusal::Said("does not speak HTTP".into()));
            }
        }
        let line = String::from_utf8_lossy(answer.split(|&byte| byte == b'\n').next().unwrap_or_default()).trim_end().to_owned();
        let (version, status) = line.split_once(' ').unwrap_or_default();
        if !version.starts_with("HTTP/") {
            return Err(Refusal::Said("does not speak HTTP".into()));
        }
        if status.starts_with('2') {
            return Ok(());
        }
        Err(Refusal::Said(if status.starts_with("407") { WRONG.into() } else { format!("did not open the connection: {status}") }))
    }

    async fn ask_socks(&self, stream: &mut TcpStream, host: &str, port: u16) -> Result<(), Refusal> {
        const WITHOUT: u8 = 0;
        const PASSWORD: u8 = 2;
        let methods: &[u8] = if self.user.is_empty() { &[WITHOUT] } else { &[WITHOUT, PASSWORD] };
        stream.write_all(&[&[5, u8::try_from(methods.len()).unwrap_or(0)], methods].concat()).await?;
        let mut answer = [0; 2];
        stream.read_exact(&mut answer).await?;
        match answer {
            [5, WITHOUT] => {}
            [5, PASSWORD] => {
                let text = |text: &str| {
                    let length = u8::try_from(text.len()).map_err(|_| Refusal::Said("takes no such long name or password".into()))?;
                    Ok::<_, Refusal>([&[length], text.as_bytes()].concat())
                };
                stream.write_all(&[vec![1], text(&self.user)?, text(&self.password)?].concat()).await?;
                stream.read_exact(&mut answer).await?;
                if answer[1] != 0 {
                    return Err(Refusal::Said(WRONG.into()));
                }
            }
            [5, _] => return Err(Refusal::Said("wants to know who you are. Give it a user name and a password".into())),
            _ => return Err(Refusal::Said("does not speak SOCKS5".into())),
        }
        // Names are looked up there: it may know some that this computer does not.
        let address = match host.parse() {
            Ok(std::net::IpAddr::V4(address)) => [&[1][..], &address.octets()].concat(),
            Ok(std::net::IpAddr::V6(address)) => [&[4][..], &address.octets()].concat(),
            Err(_) => {
                let length = u8::try_from(host.len()).map_err(|_| Refusal::Said("takes no such long name".into()))?;
                [&[3, length], host.as_bytes()].concat()
            }
        };
        stream.write_all(&[&[5, 1, 0][..], &address, &port.to_be_bytes()].concat()).await?;
        let mut answer = [0; 4];
        stream.read_exact(&mut answer).await?;
        let why = match answer[1] {
            0 => "",
            2 => "does not allow this connection",
            3 => "cannot reach the network of the server",
            4 => "cannot reach the server",
            5 => "was refused by the server",
            _ => "did not open the connection",
        };
        if !why.is_empty() {
            return Err(Refusal::Said(why.into()));
        }
        let rest = match answer[3] {
            1 => 4,
            4 => 16,
            _ => usize::from(stream.read_u8().await?),
        };
        stream.read_exact(&mut vec![0; rest + 2]).await?;
        Ok(())
    }
}

enum Refusal {
    Said(String),
    Left,
}

impl From<std::io::Error> for Refusal {
    fn from(_: std::io::Error) -> Refusal {
        Refusal::Left
    }
}
