//! What the user is working on. Everything else can be hidden and left alone.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeRule {
    pub enabled: bool,
    /// Whether it lets addresses in or keeps them out.
    pub include: bool,
    /// The start of an address. Without a scheme it means both; `*.` before a host means everything below it.
    pub text: String,
    /// `text` is a regular expression for the whole address instead.
    pub regex: bool,
}

/// Without a rule that includes something, everything is in scope that is not excluded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub rules: Vec<ScopeRule>,
}

/// An address in its parts. Scheme and host in lower case.
#[derive(Debug, PartialEq, Eq)]
struct Address {
    scheme: Option<String>,
    host: String,
    port: Option<u16>,
    path: String,
}

fn parse(text: &str) -> Option<Address> {
    let text = text.trim();
    let (scheme, rest) = match text.split_once("://") {
        Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
        None => (None, text),
    };
    if scheme.as_deref().is_some_and(|scheme| scheme != "http" && scheme != "https") {
        return None;
    }
    let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let (host, port) = match authority.rsplit_once(':') {
        // The colons inside of brackets belong to the address.
        Some((host, port)) if !port.contains(']') => (host, Some(port.parse().ok()?)),
        _ => (authority, None),
    };
    (!host.is_empty()).then(|| Address { scheme, host: host.to_ascii_lowercase(), port, path: path.to_owned() })
}

fn usual_port(scheme: &str) -> u16 {
    if scheme == "http" { 80 } else { 443 }
}

fn starts(rule: &Address, address: &Address) -> bool {
    let scheme = address.scheme.as_deref().unwrap_or("https");
    let port = address.port.unwrap_or_else(|| usual_port(scheme));
    if rule.scheme.as_deref().is_some_and(|wanted| wanted != scheme) {
        return false;
    }
    // With a scheme the usual port is meant; a host alone means all of its ports.
    let wanted = rule.port.or_else(|| rule.scheme.as_deref().map(usual_port));
    if wanted.is_some_and(|wanted| wanted != port) {
        return false;
    }
    let host = match rule.host.strip_prefix("*.") {
        Some(parent) => address.host.strip_suffix(parent).is_some_and(|start| start.ends_with('.')),
        None => rule.host == address.host,
    };
    host && address.path.starts_with(&rule.path)
}

/// It is asked for every address, and to compile an expression takes much longer than to use it.
fn compiled(text: &str) -> Option<Arc<Regex>> {
    static KNOWN: LazyLock<Mutex<HashMap<String, Option<Arc<Regex>>>>> = LazyLock::new(Mutex::default);
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(regex) = known.get(text) {
        return regex.clone();
    }
    if known.len() > 1000 {
        known.clear();
    }
    // In an `Arc`, because a copy of an expression has to warm up again.
    let regex = Regex::new(text).ok().map(Arc::new);
    known.insert(text.to_owned(), regex.clone());
    regex
}

impl ScopeRule {
    fn matches(&self, url: &str, address: Option<&Address>) -> bool {
        if self.regex {
            return compiled(&self.text).is_some_and(|regex| regex.is_match(url));
        }
        matches!((parse(&self.text), address), (Some(rule), Some(address)) if starts(&rule, address))
    }
}

impl Scope {
    pub fn contains(&self, url: &str) -> bool {
        let address = parse(url);
        let mut rules = self.rules.iter().filter(|rule| rule.enabled);
        if rules.clone().any(|rule| !rule.include && rule.matches(url, address.as_ref())) {
            return false;
        }
        let includes = rules.clone().any(|rule| rule.include);
        !includes || rules.any(|rule| rule.include && rule.matches(url, address.as_ref()))
    }

    /// The places of rules that can never match, and why.
    pub fn problems(&self) -> Vec<(usize, String)> {
        let problem = |rule: &ScopeRule| {
            if rule.regex {
                Regex::new(&rule.text).err().map(|error| crate::filter::explain(&error))
            } else {
                parse(&rule.text).is_none().then(|| "This needs a host, such as example.com or https://example.com/path".to_owned())
            }
        };
        self.rules.iter().enumerate().filter_map(|(at, rule)| Some((at, problem(rule)?))).collect()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Option<Scope> {
        serde_json::from_str(text).ok()
    }
}
