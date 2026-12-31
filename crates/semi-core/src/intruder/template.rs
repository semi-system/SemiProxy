//! A request with places for payloads, each between two `§`.

use std::ops::Range;

use semi_http::message_parts;

/// `§` in UTF-8, as the editor writes it.
const MARK: &[u8] = "§".as_bytes();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// What is around the places: one more than there are places.
    around: Vec<Vec<u8>>,
    /// What stood in them.
    usual: Vec<Vec<u8>>,
}

fn marks(raw: &[u8]) -> Vec<usize> {
    raw.windows(MARK.len()).enumerate().filter(|(_, part)| *part == MARK).map(|(at, _)| at).collect()
}

impl Template {
    pub fn parse(raw: &[u8]) -> Result<Template, String> {
        let marks = marks(raw);
        if marks.len() % 2 == 1 {
            return Err("There is a § without a partner".into());
        }
        let mut template = Template { around: Vec::new(), usual: Vec::new() };
        let mut from = 0;
        for pair in marks.chunks(2) {
            template.around.push(raw[from..pair[0]].to_vec());
            template.usual.push(raw[pair[0] + MARK.len()..pair[1]].to_vec());
            from = pair[1] + MARK.len();
        }
        template.around.push(raw[from..].to_vec());
        Ok(template)
    }

    pub fn positions(&self) -> usize {
        self.usual.len()
    }

    /// The request with these payloads. A place without one keeps what stood there.
    pub fn fill(&self, payloads: &[Option<&[u8]>]) -> Vec<u8> {
        let mut out = Vec::new();
        for (at, around) in self.around.iter().enumerate() {
            out.extend_from_slice(around);
            if let Some(usual) = self.usual.get(at) {
                out.extend_from_slice(payloads.get(at).copied().flatten().unwrap_or(usual));
            }
        }
        out
    }
}

pub fn clear_marks(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut from = 0;
    for at in marks(raw) {
        out.extend_from_slice(&raw[from..at]);
        from = at + MARK.len();
    }
    out.extend_from_slice(&raw[from..]);
    out
}

/// Marks the values of parameters and cookies, and in a body those of a form or of JSON.
pub fn auto_mark(raw: &[u8]) -> Vec<u8> {
    let raw = clear_marks(raw);
    let (head, body) = message_parts(&raw);
    let mut places: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    for (number, line) in head.split_inclusive(|&byte| byte == b'\n').enumerate() {
        let text = line.trim_ascii_end();
        if number == 0 {
            let end = text.iter().rposition(|&byte| byte == b' ').unwrap_or(text.len());
            if let Some(query) = text[..end].iter().position(|&byte| byte == b'?') {
                places.extend(values(&text[query + 1..end], b"&").map(|range| shift(range, at + query + 1)));
            }
        } else if text.len() > 7 && text[..7].eq_ignore_ascii_case(b"cookie:") {
            places.extend(values(&text[7..], b";").map(|range| shift(range, at + 7)));
        }
        at += line.len();
    }
    let start = head.len();
    let text = body.trim_ascii_start();
    if matches!(text.first(), Some(b'{' | b'[')) {
        places.extend(json_values(body).into_iter().map(|range| shift(range, start)));
    } else if !text.is_empty() && !text.contains(&b'\n') {
        places.extend(values(body, b"&").map(|range| shift(range, start)));
    }
    let mut out = Vec::with_capacity(raw.len() + places.len() * 2 * MARK.len());
    let mut from = 0;
    for place in places {
        for at in [place.start, place.end] {
            out.extend_from_slice(&raw[from..at]);
            out.extend_from_slice(MARK);
            from = at;
        }
    }
    out.extend_from_slice(&raw[from..]);
    out
}

fn shift(range: Range<usize>, by: usize) -> Range<usize> {
    range.start + by..range.end + by
}

/// What is behind the `=` of every pair.
fn values<'a>(text: &'a [u8], between: &'a [u8]) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut from = 0;
    text.split(move |byte| between.contains(byte)).filter_map(move |pair| {
        let start = from;
        from += pair.len() + 1;
        let equals = pair.iter().position(|&byte| byte == b'=')?;
        Some(start + equals + 1..start + pair.len())
    })
}

/// Texts without their quotes, numbers and words, but not the names.
fn json_values(text: &[u8]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let start = at;
        match text[at] {
            b'"' => {
                at += 1;
                while at < text.len() && text[at] != b'"' {
                    at += if text[at] == b'\\' { 2 } else { 1 };
                }
                let end = at.min(text.len());
                at = end + 1;
                let after = text.get(at..).unwrap_or_default().trim_ascii_start();
                if after.first() != Some(&b':') {
                    found.push(start + 1..end);
                }
            }
            b'0'..=b'9' | b'-' | b'a'..=b'z' => {
                while at < text.len() && (text[at].is_ascii_alphanumeric() || b"+-.".contains(&text[at])) {
                    at += 1;
                }
                found.push(start..at);
            }
            _ => at += 1,
        }
    }
    found
}
