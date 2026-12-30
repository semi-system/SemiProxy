//! Keeps cookies, tokens and passwords away from an AI, and still lets it work with them: in their place it sees a mark, and where
//! it sends that mark to the same site, the real value goes out.
//!
//! What is a secret is guessed from names and shapes, so some can still get through.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use regex::{Captures, Regex};

/// The names of headers, parameters and members of JSON that have something to hide.
const NAMES: &str = r"[\w.\-]*(?:pass(?:word|wd|phrase)?|pwd|secret|token|api[_\-]?key|session|sess?id|jwt|credential|authorization|signature|otp|csrf|xsrf)[\w.\-]*";

static MARK: LazyLock<Regex> = LazyLock::new(|| build(r"\[hidden:([0-9a-f]{12})\]"));
static COOKIES: LazyLock<Regex> = LazyLock::new(|| build(r"(?im)^(cookie:[ \t]*)([^\r\n]*)"));
static SET_COOKIE: LazyLock<Regex> = LazyLock::new(|| build(r"(?im)^(set-cookie:[ \t]*[^=;\r\n]+=)([^;\r\n]*)"));
static CREDENTIALS: LazyLock<Regex> = LazyLock::new(|| build(r"(?im)^((?:proxy-)?authorization:[ \t]*(?:\w+[ \t]+)?)([^\r\n]*)"));
static HEADERS: LazyLock<Regex> = LazyLock::new(|| build(&format!(r"(?im)^({NAMES}:[ \t]*)([^\r\n]*)")));
static MEMBERS: LazyLock<Regex> = LazyLock::new(|| build(&format!(r#"(?i)("{NAMES}"\s*:\s*")((?:[^"\\]|\\.)*)"#)));
static PARAMETERS: LazyLock<Regex> = LazyLock::new(|| build(&format!(r#"(?i)((?:^|[?&\s]){NAMES}=)([^&\s"'<>]+)"#)));
static TOKENS: LazyLock<Regex> = LazyLock::new(|| build(r"()(eyJ[\w\-]{8,}\.[\w\-]{8,}\.[\w\-]*)"));

fn build(pattern: &str) -> Regex {
    #[allow(clippy::expect_used)] // They are written here, and a test uses all of them.
    Regex::new(pattern).expect("a valid expression")
}

pub(crate) struct Secrets {
    /// Without it nobody could guess a short value from its mark.
    key: [u8; 32],
    known: Mutex<HashMap<String, Secret>>,
}

#[derive(Clone)]
struct Secret {
    host: String,
    value: String,
}

impl Secrets {
    pub fn new() -> Secrets {
        let mut key = [0; 32];
        let _ = openssl::rand::rand_bytes(&mut key);
        Secrets { key, known: Mutex::default() }
    }

    fn mark(&self, host: &str, value: &str) -> String {
        // Something this short or this simple is no secret, but often a flag. And what is hidden stays as it is.
        if value.len() < 4 || MARK.is_match(value) || matches!(value, "true" | "false" | "null") {
            return value.to_owned();
        }
        // The same value always gets the same mark, so that it can be recognized.
        let sum = openssl::sha::sha256(&[&self.key, host.as_bytes(), b"\0", value.as_bytes()].concat());
        let name: String = sum[..6].iter().map(|byte| format!("{byte:02x}")).collect();
        let mark = format!("[hidden:{name}]");
        let secret = Secret { host: host.to_ascii_lowercase(), value: value.to_owned() };
        self.known.lock().unwrap_or_else(PoisonError::into_inner).insert(name, secret);
        mark
    }

    /// A message of this host, or a part of it, as an AI may see it.
    pub fn hide(&self, host: &str, text: &str) -> String {
        let second = |found: &Captures<'_>| format!("{}{}", &found[1], self.mark(host, &found[2]));
        let cookies = |found: &Captures<'_>| {
            let each = found[2].split(';').map(|cookie| match cookie.split_once('=') {
                Some((name, value)) => format!("{name}={}", self.mark(host, value)),
                None => cookie.to_owned(),
            });
            format!("{}{}", &found[1], each.collect::<Vec<_>>().join(";"))
        };
        let text = COOKIES.replace_all(text, cookies);
        let text = SET_COOKIE.replace_all(&text, second);
        let text = CREDENTIALS.replace_all(&text, second);
        let text = HEADERS.replace_all(&text, second);
        let text = MEMBERS.replace_all(&text, second);
        let text = PARAMETERS.replace_all(&text, second);
        TOKENS.replace_all(&text, second).into_owned()
    }

    /// The other way round, for something that goes to this host. Fails if a mark belongs to another site.
    pub fn reveal(&self, host: &str, text: &str) -> Result<String, String> {
        let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let mut wrong = None;
        let text = MARK.replace_all(text, |found: &Captures<'_>| match known.get(&found[1]) {
            Some(secret) if same_site(&secret.host, host) => secret.value.clone(),
            Some(secret) => {
                wrong = Some(format!("{} was hidden from a message of {}, and is not sent to {host}", &found[0], secret.host));
                String::new()
            }
            None => {
                wrong = Some(format!("Nobody knows {} any more. Read the message again that it comes from", &found[0]));
                String::new()
            }
        });
        match wrong {
            Some(why) => Err(why),
            None => Ok(text.into_owned()),
        }
    }
}

/// The same host, or both are below the same domain, as `api.example.com` and `login.example.com`.
fn same_site(one: &str, other: &str) -> bool {
    let other = other.to_ascii_lowercase();
    if one == other {
        return true;
    }
    let is_address = |host: &str| host.contains(':') || host.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.');
    let domain = |host: &str| host.rsplitn(3, '.').take(2).collect::<Vec<_>>().join(".");
    !is_address(one) && !is_address(&other) && one.contains('.') && domain(one) == domain(&other)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST: &str = "POST /login?token=abcdef&page=2 HTTP/1.1\r\nHost: a.test\r\nCookie: sid=0123456789; theme=dark; x=1\r\n\
                           Authorization: Bearer abc.def\r\nX-Api-Key: k-998877\r\nAccept: */*\r\n\r\npassword=hunter2&user=ada";

    #[test]
    fn secrets_are_hidden_and_come_back() {
        let secrets = Secrets::new();
        let hidden = secrets.hide("a.test", REQUEST);
        for secret in ["abcdef", "0123456789", "abc.def", "k-998877", "hunter2"] {
            assert!(!hidden.contains(secret), "{secret} in {hidden}");
        }
        for plain in ["page=2", "x=1", "Accept: */*", "user=ada", "Authorization: Bearer [hidden:", "Cookie: sid=[hidden:"] {
            assert!(hidden.contains(plain), "{plain} not in {hidden}");
        }
        assert_eq!(secrets.reveal("a.test", &hidden).unwrap(), REQUEST);
        assert_eq!(secrets.hide("a.test", REQUEST), hidden, "the same value has the same mark");
        assert_eq!(secrets.hide("a.test", &hidden), hidden, "and is not hidden twice");
    }

    #[test]
    fn answers_and_json() {
        let secrets = Secrets::new();
        let text = "Set-Cookie: id=s3cr3t-value; Path=/; HttpOnly\r\n\r\n{\"access_token\": \"qu\\\"oted-1\", \"name\": \"ada\", \
                    \"note\": \"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl\", \"token_valid\": true}";
        let hidden = secrets.hide("a.test", text);
        assert!(!hidden.contains("s3cr3t") && !hidden.contains("oted-1") && !hidden.contains("eyJ"), "{hidden}");
        assert!(hidden.contains("; Path=/; HttpOnly") && hidden.contains("\"name\": \"ada\"") && hidden.contains("\"token_valid\": true"));
        assert_eq!(secrets.reveal("a.test", &hidden).unwrap(), text);
    }

    #[test]
    fn they_only_go_where_they_come_from() {
        let secrets = Secrets::new();
        let hidden = secrets.hide("api.shop.test", "Cookie: sid=0123456789\r\n");
        assert!(secrets.reveal("login.shop.test", &hidden).is_ok());
        for other in ["evil.test", "shop.test.evil.example", "127.0.0.1"] {
            assert!(secrets.reveal(other, &hidden).unwrap_err().contains("is not sent to"), "{other}");
        }
        let local = secrets.hide("10.0.0.1", "Cookie: sid=0123456789\r\n");
        assert!(secrets.reveal("10.1.0.1", &local).is_err());
        assert!(secrets.reveal("a.test", "x=[hidden:0123456789ab]").unwrap_err().contains("Nobody knows"));
    }
}
