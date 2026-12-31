//! Where payloads come from. They are made when they are needed, because there can be more of them than fit into memory.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use regex::bytes::Regex;
use serde::{Deserialize, Serialize};

use crate::codec::{Codec, decode, encode, hashes};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    List {
        items: Vec<String>,
    },
    /// One in every line.
    File {
        path: PathBuf,
    },
    /// `to` is the last one. With `digits` there are zeros in front.
    Numbers {
        from: i64,
        to: i64,
        step: i64,
        digits: usize,
    },
    /// Every combination of these characters.
    Brute {
        alphabet: String,
        min: usize,
        max: usize,
    },
    /// Empty ones, to send the same again and again. Without a count until somebody stops it.
    Null {
        count: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Step {
    Prefix { text: String },
    Suffix { text: String },
    Upper,
    Lower,
    Encode { codec: Codec },
    Decode { codec: Codec },
    Hash { name: String },
    Replace { pattern: String, with: String },
}

/// A step in its place, where it can be left out for a while.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stage {
    #[serde(flatten)]
    pub step: Step,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

impl From<Step> for Stage {
    fn from(step: Step) -> Stage {
        Stage { step, off: false }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayloadSet {
    pub source: Source,
    #[serde(default)]
    pub steps: Vec<Stage>,
    /// These characters are URL-encoded in the end, because they would mean something else where the payload goes.
    #[serde(default)]
    pub encode: String,
}

pub type Payload = Result<Vec<u8>, String>;
pub type Payloads = Box<dyn Iterator<Item = Payload> + Send>;

/// A step that is ready to be used.
enum Ready {
    Prefix(Vec<u8>),
    Suffix(Vec<u8>),
    Upper,
    Lower,
    Encode(Codec),
    Decode(Codec),
    Hash(String),
    Replace(Regex, Vec<u8>),
}

impl PayloadSet {
    pub fn new(source: Source) -> PayloadSet {
        PayloadSet { source, steps: Vec::new(), encode: String::new() }
    }

    /// Without payloads yet, and with what most people want for the rest.
    pub fn usual() -> PayloadSet {
        PayloadSet { encode: SIGNS.into(), ..PayloadSet::new(Source::List { items: Vec::new() }) }
    }

    pub fn from_json(text: &str) -> Result<PayloadSet, String> {
        serde_json::from_str(text).map_err(|error| error.to_string())
    }

    /// All payloads from the start. Fails with the reason if there cannot be any.
    pub fn open(&self) -> Result<Payloads, String> {
        let steps: Vec<Ready> = self.steps.iter().filter(|stage| !stage.off).map(|stage| ready(&stage.step)).collect::<Result<_, _>>()?;
        let signs = self.encode.clone().into_bytes();
        let raw = self.source.open()?;
        Ok(Box::new(raw.map(move |payload| {
            let payload = steps.iter().fold(payload?, |payload, step| apply(step, payload));
            Ok(payload
                .iter()
                .flat_map(|byte| if signs.contains(byte) { format!("%{byte:02x}").into_bytes() } else { vec![*byte] })
                .collect())
        })))
    }

    /// `None` if it is more than can be counted. A file is read for it.
    pub fn count(&self) -> Result<Option<u64>, String> {
        match &self.source {
            Source::List { items } => Ok(Some(items.len() as u64)),
            Source::File { path } => count_lines(path, || Ok(self.source.open()?.count() as u64)).map(Some),
            Source::Numbers { from, to, step, .. } => {
                let distance = i128::from(*to) - i128::from(*from);
                let step = i128::from(*step);
                if step == 0 {
                    return Err(NO_STEP.into());
                }
                Ok(if distance.signum() * step.signum() < 0 { Some(0) } else { u64::try_from(distance / step + 1).ok() })
            }
            Source::Brute { alphabet, min, max } => {
                let letters = alphabet.chars().count() as u64;
                let length = |length: usize| u32::try_from(length).ok().and_then(|length| letters.checked_pow(length));
                Ok((*min..=*max).try_fold(0u64, |sum, size| sum.checked_add(length(size)?)))
            }
            Source::Null { count } => Ok(*count),
        }
    }
}

/// Counts only if the file is another one than the last time: it can be very large, and is asked for again and again. There can be one
/// for every place.
fn count_lines(path: &Path, count: impl FnOnce() -> Result<u64, String>) -> Result<u64, String> {
    /// Its size, when it was changed, and how many lines it has.
    type Counted = (u64, SystemTime, u64);
    static KNOWN: LazyLock<Mutex<HashMap<PathBuf, Counted>>> = LazyLock::new(Mutex::default);
    let about = std::fs::metadata(path).ok().and_then(|about| Some((about.len(), about.modified().ok()?)));
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let (Some(&(size, time, lines)), Some(now)) = (known.get(path), about)
        && (size, time) == now
    {
        return Ok(lines);
    }
    let lines = count()?;
    if let Some((size, time)) = about {
        known.insert(path.to_owned(), (size, time, lines));
    }
    Ok(lines)
}

/// These would mean something else in most parts of a request. The space would end its target.
pub const SIGNS: &str = " ./\\=<>?+&*;:\"{}|^`#";

const NO_STEP: &str = "The step between two numbers cannot be 0";

impl Source {
    fn open(&self) -> Result<Payloads, String> {
        match self {
            Source::List { items } => Ok(Box::new(items.clone().into_iter().map(|item| Ok(item.into_bytes())))),
            Source::File { path } => {
                let name = path.display().to_string();
                let file = File::open(path).map_err(|error| format!("{name} cannot be read: {error}"))?;
                Ok(Box::new(BufReader::new(file).split(b'\n').map(move |line| {
                    let mut line = line.map_err(|error| format!("{name} cannot be read: {error}"))?;
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    Ok(line)
                })))
            }
            &Source::Numbers { from, to, step, digits } => {
                if step == 0 {
                    return Err(NO_STEP.into());
                }
                let next = move |number: &i64| number.checked_add(step);
                let inside = move |number: &i64| if step > 0 { *number <= to } else { *number >= to };
                let numbers = std::iter::successors(Some(from), next).take_while(inside);
                Ok(Box::new(numbers.map(move |number| Ok(format!("{number:0digits$}").into_bytes()))))
            }
            Source::Brute { alphabet, min, max } => {
                let alphabet: Vec<char> = alphabet.chars().collect();
                if alphabet.is_empty() || min > max || *max > 64 {
                    return Err("Brute force needs characters, and lengths of at most 64".into());
                }
                Ok(Box::new((*min..=*max).flat_map(move |length| words(alphabet.clone(), length))))
            }
            Source::Null { count: Some(count) } => Ok(Box::new((0..*count).map(|_| Ok(Vec::new())))),
            Source::Null { count: None } => Ok(Box::new(std::iter::repeat_with(|| Ok(Vec::new())))),
        }
    }
}

/// All words of this length, the last letter turning fastest.
fn words(alphabet: Vec<char>, length: usize) -> impl Iterator<Item = Payload> + Send {
    let mut next = Some(vec![0; length]);
    std::iter::from_fn(move || {
        let current = next.take()?;
        let word: String = current.iter().map(|&letter: &usize| alphabet[letter]).collect();
        let mut following = current;
        for at in (0..length).rev() {
            following[at] += 1;
            if following[at] < alphabet.len() {
                next = Some(following);
                break;
            }
            following[at] = 0;
        }
        Some(Ok(word.into_bytes()))
    })
}

fn ready(step: &Step) -> Result<Ready, String> {
    Ok(match step {
        Step::Prefix { text } => Ready::Prefix(text.clone().into_bytes()),
        Step::Suffix { text } => Ready::Suffix(text.clone().into_bytes()),
        Step::Upper => Ready::Upper,
        Step::Lower => Ready::Lower,
        Step::Encode { codec } => Ready::Encode(*codec),
        Step::Decode { codec } => Ready::Decode(*codec),
        Step::Hash { name } if hashes(name, b"").is_some() => Ready::Hash(name.clone()),
        Step::Hash { name } => return Err(format!("There is no hash called {name}")),
        Step::Replace { pattern, with } => {
            Ready::Replace(Regex::new(pattern).map_err(|error| crate::filter::explain(&error))?, with.clone().into_bytes())
        }
    })
}

fn apply(step: &Ready, payload: Vec<u8>) -> Vec<u8> {
    match step {
        Ready::Prefix(text) => [text, payload.as_slice()].concat(),
        Ready::Suffix(text) => [payload.as_slice(), text].concat(),
        Ready::Upper => change_case(payload, str::to_uppercase),
        Ready::Lower => change_case(payload, str::to_lowercase),
        Ready::Encode(codec) => encode(*codec, &payload),
        // Otherwise there would be no request for it at all.
        Ready::Decode(codec) => decode(*codec, &payload).unwrap_or(payload),
        Ready::Hash(name) => hashes(name, &payload).unwrap_or_default().into_bytes(),
        Ready::Replace(pattern, with) => pattern.replace_all(&payload, with.as_slice()).into_owned(),
    }
}

fn change_case(payload: Vec<u8>, change: impl Fn(&str) -> String) -> Vec<u8> {
    match str::from_utf8(&payload) {
        Ok(text) => change(text).into_bytes(),
        Err(_) => payload,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_counted_once() {
        let folder = std::env::temp_dir();
        let files = ["one", "two"].map(|name| folder.join(format!("semiproxy-lines-{name}-{}", std::process::id())));
        for file in &files {
            std::fs::write(file, "a\nb\n").unwrap();
            assert_eq!(count_lines(file, || Ok(2)), Ok(2));
        }
        for file in &files {
            assert_eq!(count_lines(file, || Err("counted again".into())), Ok(2));
            std::fs::write(file, "a\nb\nc\n").unwrap();
            assert_eq!(count_lines(file, || Ok(3)), Ok(3), "it has changed");
            std::fs::remove_file(file).unwrap();
        }
    }
}
