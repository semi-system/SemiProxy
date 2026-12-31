//! Keeps cookies, tokens and passwords away from an AI, and still lets it work with them: in their place it sees a mark, and where
//! it sends that mark to the same site, the real value goes out.
//!
//! What is a secret is guessed from names and shapes, so some can still get through.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use aho_corasick::{AhoCorasick, MatchKind};
use regex::{Captures, Regex};
use semi_core::codec::{Codec, encode};

/// The names of headers, parameters and members of JSON that have something to hide.
const NAMES: &str = r"(?:[\w.\-]*(?:pass(?:word|wd|phrase)?|pwd|secret|token|(?:api|private|access|account)[_\-]?key|session|sess?id|jwt|credential|authorization|signature|otp|csrf|xsrf)[\w.\-]*|(?:[\w.\-]*[_.\-])?(?:auth|sid|pin))";

static MARK: LazyLock<Regex> = LazyLock::new(|| build(r"\[hidden:([0-9a-f]{12})\]"));
static COOKIES: LazyLock<Regex> = LazyLock::new(|| build(r"(?im)^(cookie:[ \t]*)([^\r\n]*)"));
/// What comes first is kept, and what comes second is hidden.
static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let named = |pattern: &str| build(&pattern.replace("NAME", NAMES));
    vec![
        // Headers.
        build(r"(?im)^(set-cookie:[ \t]*[^=;\r\n]+=)([^;\r\n]*)"),
        build(r"(?im)^((?:proxy-)?authorization:[ \t]*(?:\w+[ \t]+)?)([^\r\n]*)"),
        named(r"(?im)^(NAME:[ \t]*)([^\r\n]*)"),
        // JSON, also inside of a text, and in scripts.
        named(r#"(?i)("NAME"\s*:\s*")((?:[^"\\]|\\.)*)"#),
        named(r#"(?i)(\\"NAME\\"\s*:\s*\\")([^"\\]*)"#),
        named(r#"(?i)("NAME"\s*:\s*)(\d{4,})"#),
        named(r#"(?i)(\bNAME\s*[:=]\s*')([^'\r\n]*)"#),
        named(r#"(?i)(\bNAME\s*=\s*")([^"\r\n]*)"#),
        // Addresses and forms, also an address inside of another one.
        named(r#"(?i)((?:^|[?&#\s])NAME=)([^&\s"'<>]+)"#),
        build(r#"(?i)([?&#]code=)([^&\s"'<>]+)"#),
        named(r#"(?i)(NAME%3D)([^&%\s"'<>]+)"#),
        named(r#"(?i)(\bname="NAME"[^\r\n]*\r?\n(?:[^\r\n]+\r?\n)*\r?\n)([^\r\n]+)"#),
        // HTML and XML.
        named(r#"(?i)(<[^<>]*\b(?:name|id)=["']?NAME["']?[^<>]*\b(?:value|content)=["'])([^"'<>]*)"#),
        named(r"(?i)(<NAME>)([^<]*)"),
        build(r"()(eyJ[\w\-]{8,}\.[\w\-]{8,}\.[\w\-]*)"),
        // Private keys, also if the end is cut off but never more than looks like one, and keys of AWS, GitHub, GitLab, Stripe, AI services, Slack and Google.
        build(r"()(-----BEGIN [A-Z ]*PRIVATE KEY-----(?:[\w+/=\s\\:,\-]*?-----END [A-Z ]*PRIVATE KEY-----|[\w+/=\r\n\\]*))"),
        build(
            r"()\b((?:AKIA|ASIA)[A-Z0-9]{16}\b|(?:gh[pousr]_|github_pat_|glpat-|[sr]k_(?:live|test)_|xox[abeprs]-|AIza)[\w\-]{16,}|sk-(?:[\w\-]*[_\-])?[A-Za-z0-9]{16,}[\w\-]*)",
        ),
    ]
});
/// The value first, and the name after it.
static BEFORE: LazyLock<Regex> =
    LazyLock::new(|| build(&r#"(?i)(\b(?:value|content)=["'])([^"'<>]*)(["'][^<>]*\b(?:name|id)=["']?NAME\b)"#.replace("NAME", NAMES)));
/// Several in a list.
static LISTS: LazyLock<Regex> = LazyLock::new(|| build(&r#"(?i)("NAME"\s*:\s*\[)([^\[\]]*)"#.replace("NAME", NAMES)));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| build(r#"(")((?:[^"\\]|\\.)*)""#));
static PERCENT: LazyLock<Regex> = LazyLock::new(|| build(r"%[0-9a-f]{2}"));
/// Marks die if there are more than this.
const MOST_KNOWN: usize = 50_000;

fn build(pattern: &str) -> Regex {
    #[allow(clippy::expect_used)] // They are written here, and a test uses all of them.
    Regex::new(pattern).expect("a valid expression")
}

pub(crate) struct Secrets {
    /// Without it nobody could guess a short value from its mark.
    key: [u8; 32],
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    /// By their names.
    secrets: HashMap<String, Secret>,
    /// Looks for all of them at once. To make it takes long, so it stays until there is another one.
    finder: Option<Arc<Finder>>,
}

struct Finder {
    /// `None` if there are too many of them.
    values: Option<AhoCorasick>,
    /// What stands in place of each.
    marks: Vec<String>,
}

#[derive(Clone)]
struct Secret {
    host: String,
    value: String,
}

impl Secrets {
    pub fn new() -> Secrets {
        Secrets { key: crate::random(), known: Mutex::default() }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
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
        let mut known = self.known();
        if known.secrets.len() > MOST_KNOWN {
            *known = Known::default();
        }
        if known.secrets.insert(name, secret).is_none() {
            known.finder = None;
        }
        mark
    }

    /// A message of this host, or a part of it, as an AI may see it.
    pub fn hide(&self, host: &str, text: &str) -> String {
        self.hide_known(&self.learn(host, text))
    }

    /// The same for many, each with its host. All are read first, so that what is known only changes once.
    pub fn hide_all<'a>(&self, texts: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<String> {
        let learned: Vec<_> = texts.into_iter().map(|(host, text)| self.learn(host, text)).collect();
        learned.iter().map(|text| self.hide_known(text)).collect()
    }

    /// Finds secrets by what stands beside them, and hides them only there.
    pub fn learn(&self, host: &str, text: &str) -> String {
        let second = |found: &Captures<'_>| format!("{}{}", &found[1], self.mark(host, &found[2]));
        let cookies = |found: &Captures<'_>| {
            let each = found[2].split(';').map(|cookie| match cookie.split_once('=') {
                Some((name, value)) => format!("{name}={}", self.mark(host, value)),
                None => self.mark(host, cookie),
            });
            format!("{}{}", &found[1], each.collect::<Vec<_>>().join(";"))
        };
        let mut text = COOKIES.replace_all(text, cookies).into_owned();
        for pattern in PATTERNS.iter() {
            if let Cow::Owned(changed) = pattern.replace_all(&text, second) {
                text = changed;
            }
        }
        let text = BEFORE.replace_all(&text, |found: &Captures<'_>| format!("{}{}{}", &found[1], self.mark(host, &found[2]), &found[3]));
        let text = LISTS.replace_all(&text, |found: &Captures<'_>| {
            let hidden = |text: &Captures<'_>| format!("\"{}\"", self.mark(host, &text[2]));
            format!("{}{}", &found[1], QUOTED.replace_all(&found[2], hidden))
        });
        text.into_owned()
    }

    /// Values that were seen beside their names also stand elsewhere, as in a page that repeats what it was sent.
    fn hide_known(&self, text: &str) -> String {
        let finder = self.finder();
        match &finder.values {
            Some(values) => values.replace_all(text, &finder.marks),
            // Then nothing is shown rather than too much.
            None => "(This cannot be shown without its secrets)".to_owned(),
        }
    }

    fn finder(&self) -> Arc<Finder> {
        let mut known = self.known();
        if let Some(finder) = &known.finder {
            return finder.clone();
        }
        let mut values = Vec::new();
        let mut marks = Vec::new();
        for (name, secret) in &known.secrets {
            // A common word would be hidden everywhere.
            let bytes = secret.value.as_bytes();
            let mixed = bytes.iter().any(u8::is_ascii_digit) && bytes.iter().any(u8::is_ascii_alphabetic);
            if bytes.len() < 8 || !(mixed || bytes.len() >= 16) {
                continue;
            }
            let encoded = String::from_utf8_lossy(&encode(Codec::Url, bytes)).into_owned();
            let upper = PERCENT.replace_all(&encoded, |found: &Captures<'_>| found[0].to_ascii_uppercase()).into_owned();
            for value in [secret.value.clone(), encoded, upper] {
                values.push(value);
                marks.push(format!("[hidden:{name}]"));
            }
        }
        let values = AhoCorasick::builder().match_kind(MatchKind::LeftmostLongest).build(&values).ok();
        known.finder.insert(Arc::new(Finder { values, marks })).clone()
    }

    /// A single value, which has no name beside it that would tell what it is.
    pub fn hide_value(&self, host: &str, value: &str) -> String {
        let known = {
            let known = self.known();
            known.secrets.iter().find(|(_, secret)| secret.value == value && value.len() >= 4).map(|(name, _)| format!("[hidden:{name}]"))
        };
        known.unwrap_or_else(|| self.hide(host, value))
    }

    /// The other way round, for something that goes to this host, with whether there was any mark. `related` tells whether the user
    /// works on another host as well, so that both may share what they know. Fails if a mark belongs to another site.
    pub fn reveal(&self, host: &str, text: &str, related: &dyn Fn(&str) -> bool) -> Result<(String, bool), String> {
        let known = self.known();
        let mut wrong = None;
        let mut any = false;
        let text = MARK.replace_all(text, |found: &Captures<'_>| {
            any = true;
            match known.secrets.get(&found[1]) {
                Some(secret) if is_same(&secret.host, host) || (is_sibling(&secret.host, host) && related(&secret.host)) => {
                    secret.value.clone()
                }
                Some(secret) => {
                    wrong = Some(format!("{} was hidden from a message of {}, and is not sent to {host}", &found[0], secret.host));
                    String::new()
                }
                None => {
                    wrong = Some(format!("Nobody knows {} any more. Read the message again that it comes from", &found[0]));
                    String::new()
                }
            }
        });
        let text = text.into_owned();
        match wrong {
            Some(why) => Err(why),
            None => Ok((text, any)),
        }
    }
}

/// The same host, or one of them is below the other one.
fn is_same(one: &str, other: &str) -> bool {
    let other = other.to_ascii_lowercase();
    let below = |host: &str, above: &str| {
        above.contains('.') && !is_address(host) && host.strip_suffix(above).is_some_and(|start| start.ends_with('.'))
    };
    one == other || below(one, &other) || below(&other, one)
}

/// Both are below the same domain, as `api.example.com` and `login.example.com`. Nobody can tell from the names alone whether they
/// belong to the same people: that is also so for two customers of `co.uk`.
fn is_sibling(one: &str, other: &str) -> bool {
    let other = other.to_ascii_lowercase();
    let domain = |host: &str| host.rsplitn(3, '.').take(2).collect::<Vec<_>>().join(".");
    !is_address(one) && !is_address(&other) && one.contains('.') && domain(one) == domain(&other)
}

fn is_address(host: &str) -> bool {
    host.contains(':') || host.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.')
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
        assert_eq!(secrets.reveal("a.test", &hidden, &|_| false).unwrap().0, REQUEST);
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
        assert_eq!(secrets.reveal("a.test", &hidden, &|_| false).unwrap().0, text);
    }

    #[test]
    fn they_only_go_where_they_come_from() {
        let secrets = Secrets::new();
        let hidden = secrets.hide("api.shop.test", "Cookie: sid=0123456789\r\n");
        let reveal = |host: &str, related: bool| secrets.reveal(host, &hidden, &|_| related);
        assert!(
            reveal("api.shop.test", false).unwrap().1 && reveal("shop.test", false).is_ok() && reveal("v1.api.shop.test", false).is_ok()
        );
        // Another host of the same domain only if the user works on both.
        assert!(reveal("login.shop.test", true).is_ok() && reveal("login.shop.test", false).is_err());
        for other in ["evil.test", "shop.test.evil.example", "127.0.0.1", "test"] {
            assert!(reveal(other, true).unwrap_err().contains("is not sent to"), "{other}");
        }
        let local = secrets.hide("10.0.0.1", "Cookie: sid=0123456789\r\n");
        assert!(secrets.reveal("10.1.0.1", &local, &|_| true).is_err());
        assert!(secrets.reveal("a.test", "x=[hidden:0123456789ab]", &|_| true).unwrap_err().contains("Nobody knows"));
    }

    #[test]
    fn many_ways_to_write_a_secret() {
        let text = [
            r#"<input type="hidden" name="csrf_token" value="SECRET1a">"#,
            r#"<input value="SECRET2a" name='password'>"#,
            r#"<meta name="csrf-token" content="SECRET3a">"#,
            "var token = 'SECRET4a';",
            "--x\r\nContent-Disposition: form-data; name=\"password\"\r\n\r\nSECRET5a\r\n--x",
            "Location: https://a.test/cb#access_token=SECRET6a&state=1",
            "Location: https://a.test/cb?code=SECRET7a",
            r#"{"otp":19283746,"tokens":["SECRET8a","SECRET9a"],"sid":"SECRET10a"}"#,
            r#"{"text":"{\"token\":\"SECRET11a\"}"}"#,
            "<password>SECRET12a</password>",
            "X-Auth: SECRET13a",
            "Cookie: SECRET14a",
            "a=1&pin=SECRET15a",
            "next=https%3A%2F%2Fa.test%2F%3Ftoken%3DSECRET16a%26b",
        ]
        .join("\n");
        let secrets = Secrets::new();
        let hidden = secrets.hide("a.test", &text);
        assert!(!hidden.contains("SECRET") && !hidden.contains("19283746"), "{hidden}");
        assert_eq!(secrets.reveal("a.test", &hidden, &|_| false).unwrap().0, text);
        for plain in ["author: ada", "{\"status\": 4040, \"spinner\": \"slow-one\"}", "?page=2&sort=price", "<p>pass the salt</p>"] {
            assert_eq!(secrets.hide("a.test", plain), plain);
        }
    }

    /// These do the most harm, and often have no name beside them that would tell.
    #[test]
    fn keys_are_known_by_their_shape() {
        let secrets = Secrets::new();
        // In two parts, or whoever looks for keys in this repository would find these.
        let key = |start: &str| format!("{start}{}", "Ab3dEf6hIj9kLm2nOp5q");
        let pem = |end: &str| format!("-----BEGIN RSA {}-----\nMIIEow\n{end}", "PRIVATE KEY");
        for secret in [
            format!("AKIA{}", "IOSFODNN7EXAMPLE"),
            key("ghp_"),
            key("github_pat_"),
            key("glpat-"),
            key("sk_live_"),
            key("sk-proj-"),
            key("xoxb-"),
            key("AIza"),
            pem("-----END RSA PRIVATE KEY-----"),
            pem("IBAAKCAQEA7Q+/"),
        ] {
            let text = format!("see {secret}");
            let hidden = secrets.hide("a.test", &text);
            assert!(hidden.starts_with("see [hidden:") && hidden.ends_with(']'), "{hidden}");
            assert_eq!(secrets.reveal("a.test", &hidden, &|_| false).unwrap().0, text);
        }
        assert!(!secrets.hide("a.test", r#"{"private_key":"abcd1234","accessKey":"efgh5678"}"#).contains("1234"));
        // A script that only speaks of keys, and names of styles.
        let script = format!("var start = '-----BEGIN RSA {}-----'; function important() {{}}", "PRIVATE KEY");
        assert!(secrets.hide("a.test", &script).ends_with("'; function important() {}"));
        for plain in [
            "task-force-of-the-whole-company",
            ".sk-folding-cube-container__inner_part{}",
            "-----BEGIN PUBLIC KEY-----\nMIIB",
            r#"{"public_key":"wxyz9876"}"#,
        ] {
            assert_eq!(secrets.hide("b.test", plain), plain);
        }
    }

    #[test]
    fn many_texts_are_looked_through_at_once() {
        let secrets = Secrets::new();
        let finder = secrets.finder();
        // The first one repeats what only the second one gives a name.
        let hidden = secrets.hide_all([("a.test", "for s3cr3t-value"), ("a.test", "token=s3cr3t-value")]);
        assert!(hidden.iter().all(|text| text.contains("[hidden:") && !text.contains("s3cr3t")), "{hidden:?}");
        let another = secrets.finder();
        assert!(!Arc::ptr_eq(&finder, &another), "there is something new to look for");
        secrets.hide("a.test", "token=s3cr3t-value");
        assert!(Arc::ptr_eq(&another, &secrets.finder()), "and now there is not");
    }

    #[test]
    fn a_page_that_repeats_a_secret() {
        let secrets = Secrets::new();
        let mark = secrets.hide("a.test", r#"{"password":"very secret-1"}"#);
        let mark = &mark[13..mark.len() - 2];
        assert_eq!(
            secrets.hide("a.test", "No results for very secret-1, or very%20secret-1!"),
            format!("No results for {mark}, or {mark}!")
        );
        assert_eq!(secrets.hide_value("a.test", "very secret-1"), mark);
    }
}
