//! Changes that are made to every message on its way, without anybody looking at it.

use regex::bytes::Regex;
use serde::{Deserialize, Serialize};

use crate::store::Side;

/// A body does not grow beyond this, whatever a rule says.
const LARGEST: usize = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    /// The line with the method or the status.
    FirstLine,
    /// Every header for itself. If nothing is left of it, it goes. Without anything to look for one is added.
    Header,
    /// Not compressed and without chunks.
    Body,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceRule {
    pub enabled: bool,
    pub side: Side,
    pub part: Part,
    pub find: String,
    pub with: String,
    /// `find` is a regular expression, and `with` can have `$1` for its first group.
    pub regex: bool,
    pub comment: String,
}

/// They are applied one after the other.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    pub rules: Vec<ReplaceRule>,
    pub in_scope_only: bool,
}

/// Rules that are ready to be used. Those that make no sense are left out.
#[derive(Default)]
pub(crate) struct Ready {
    rules: Vec<(Side, Part, Finder, Vec<u8>)>,
}

enum Finder {
    /// Adds a header.
    Nothing,
    Text(Vec<u8>),
    Regex(Regex),
}

impl Finder {
    /// `None` if there is nothing to change.
    fn replace(&self, text: &[u8], with: &[u8]) -> Option<Vec<u8>> {
        match self {
            Finder::Nothing => None,
            Finder::Text(find) => {
                let mut out = Vec::new();
                let mut rest = text;
                while let Some(at) = position(rest, find) {
                    out.extend_from_slice(&rest[..at]);
                    out.extend_from_slice(with);
                    rest = &rest[at + find.len()..];
                    if out.len() > LARGEST {
                        return None;
                    }
                }
                (rest.len() < text.len()).then(|| [out.as_slice(), rest].concat())
            }
            Finder::Regex(regex) if regex.is_match(text) => {
                Some(regex.replace_all(text, with).into_owned()).filter(|out| out.len() <= LARGEST)
            }
            Finder::Regex(_) => None,
        }
    }
}

fn position(text: &[u8], find: &[u8]) -> Option<usize> {
    text.windows(find.len()).position(|part| part == find)
}

impl Rules {
    pub(crate) fn ready(&self) -> Ready {
        let ready = |rule: &ReplaceRule| {
            let finder = if rule.regex {
                Finder::Regex(Regex::new(&rule.find).ok()?)
            } else if !rule.find.is_empty() {
                Finder::Text(rule.find.clone().into_bytes())
            } else if rule.part == Part::Header && !rule.with.is_empty() {
                Finder::Nothing
            } else {
                return None;
            };
            Some((rule.side, rule.part, finder, rule.with.clone().into_bytes()))
        };
        Ready { rules: self.rules.iter().filter(|rule| rule.enabled).filter_map(ready).collect() }
    }

    /// The places of rules that can never do anything, and why.
    pub fn problems(&self) -> Vec<(usize, String)> {
        let problem = |rule: &ReplaceRule| {
            if rule.regex {
                Regex::new(&rule.find).err().map(|error| crate::filter::explain(&error))
            } else if !rule.find.is_empty() {
                None
            } else if rule.part != Part::Header {
                Some("This needs something to look for".into())
            } else {
                rule.with.is_empty().then(|| "This needs a header to add, or something to look for".into())
            }
        };
        self.rules.iter().enumerate().filter_map(|(at, rule)| Some((at, problem(rule)?))).collect()
    }

    /// The head after all rules, or `None` if none of them changes it.
    pub fn head(&self, side: Side, raw: &[u8]) -> Option<Vec<u8>> {
        self.ready().head(side, raw)
    }

    pub fn body(&self, side: Side, body: &[u8]) -> Option<Vec<u8>> {
        self.ready().body(side, body)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Option<Rules> {
        serde_json::from_str(text).ok()
    }
}

impl Ready {
    pub fn changes_bodies(&self, side: Side) -> bool {
        self.rules.iter().any(|(of, part, ..)| *of == side && *part == Part::Body)
    }

    pub fn head(&self, side: Side, raw: &[u8]) -> Option<Vec<u8>> {
        let end: &[u8] = if raw.windows(2).any(|pair| pair == b"\r\n") { b"\r\n" } else { b"\n" };
        let mut lines: Vec<Vec<u8>> = raw.split_inclusive(|&byte| byte == b'\n').map(<[u8]>::to_vec).collect();
        let empty = |line: &[u8]| line.iter().all(|byte| b"\r\n".contains(byte));
        let mut changed = false;
        for (_, part, finder, with) in self.rules.iter().filter(|(of, ..)| *of == side) {
            let range = match part {
                Part::FirstLine => 0..1.min(lines.len()),
                Part::Header => 1.min(lines.len())..lines.len(),
                Part::Body => continue,
            };
            if matches!(finder, Finder::Nothing) {
                let at = lines.iter().skip(1).position(|line| empty(line)).map_or(lines.len(), |at| at + 1);
                lines.insert(at, [with.as_slice(), end].concat());
                changed = true;
                continue;
            }
            for line in &mut lines[range] {
                let text = line.trim_ascii_end();
                if text.is_empty() {
                    continue;
                }
                if let Some(new) = finder.replace(text, with) {
                    let ending = line[text.len()..].to_vec();
                    // An empty line would be the end of the head.
                    *line = if new.trim_ascii().is_empty() { Vec::new() } else { [new, ending].concat() };
                    changed = true;
                }
            }
            lines.retain(|line| !line.is_empty());
        }
        changed.then(|| lines.concat()).filter(|new| new != raw)
    }

    pub fn body(&self, side: Side, body: &[u8]) -> Option<Vec<u8>> {
        let mut out: Option<Vec<u8>> = None;
        for (.., finder, with) in self.rules.iter().filter(|(of, part, ..)| *of == side && *part == Part::Body) {
            if let Some(new) = finder.replace(out.as_deref().unwrap_or(body), with) {
                out = Some(new);
            }
        }
        out.filter(|new| new != body)
    }
}
