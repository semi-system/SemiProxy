//! Changes to a message that somebody has written by hand. It may be wrong in every way, on purpose, and all that is not meant to
//! change stays as it is.

use std::ops::Range;

/// The head with its empty line, and the body. Without an empty line everything is head.
pub fn message_parts(raw: &[u8]) -> (&[u8], &[u8]) {
    raw.split_at(lines(raw).last().map_or(0, |line| line.end))
}

/// The lines of the head with their ends, up to and including the empty one.
fn lines(raw: &[u8]) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut from = 0;
    while from < raw.len() {
        let end = raw[from..].iter().position(|&byte| byte == b'\n').map_or(raw.len(), |at| from + at + 1);
        lines.push(from..end);
        if lines.len() > 1 && is_empty(&raw[from..end]) {
            break;
        }
        from = end;
    }
    lines
}

fn is_empty(line: &[u8]) -> bool {
    line.iter().all(|byte| b"\r\n".contains(byte))
}

/// The lines of every header with that name, with those that continue it.
fn headers(raw: &[u8], name: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut continues = false;
    for line in lines(raw).into_iter().skip(1) {
        let text = &raw[line.clone()];
        if matches!(text.first(), Some(b' ' | b'\t')) {
            if let Some(last) = found.last_mut().filter(|_| continues) {
                last.end = line.end;
            }
            continue;
        }
        let colon = text.iter().position(|&byte| byte == b':');
        continues = colon.is_some_and(|colon| text[..colon].trim_ascii().eq_ignore_ascii_case(name.as_bytes()));
        if continues {
            found.push(line);
        }
    }
    found
}

fn replace(raw: &[u8], range: Range<usize>, with: &[u8]) -> Vec<u8> {
    [&raw[..range.start], with, &raw[range.end..]].concat()
}

/// Gives the first header of that name another value, or adds it at the end of the head.
pub fn set_header(raw: &[u8], name: &str, value: &[u8]) -> Vec<u8> {
    if let Some(lines) = headers(raw, name).into_iter().next() {
        let text = &raw[lines.clone()];
        let start = text.iter().position(|&byte| byte == b':').map_or(0, |colon| colon + 1);
        let old = text[start..].trim_ascii_start();
        let from = lines.end - old.len();
        let to = from + old.trim_ascii_end().len();
        // A value that was empty has no space before it.
        let value = if raw[from - 1] == b':' { [b" ", value].concat() } else { value.to_vec() };
        return replace(raw, from..to, &value);
    }
    let all = lines(raw);
    let end = if raw.windows(2).any(|pair| pair == b"\r\n") || !raw.contains(&b'\n') { &b"\r\n"[..] } else { b"\n" };
    let at = all.iter().skip(1).find(|line| is_empty(&raw[(*line).clone()])).map_or(raw.len(), |line| line.start);
    replace(raw, at..at, &[name.as_bytes(), b": ", value, end].concat())
}

pub fn remove_header(raw: &[u8], name: &str) -> Vec<u8> {
    let mut out = raw.to_vec();
    for lines in headers(raw, name).into_iter().rev() {
        out.drain(lines);
    }
    out
}

/// Makes `Content-Length` fit the body. Requests that are strange on purpose, with chunks, with several lengths or without an end
/// of the head, are left alone.
pub fn update_length(raw: &[u8]) -> Vec<u8> {
    let (head, body) = message_parts(raw);
    let ended = lines(raw).iter().skip(1).any(|line| is_empty(&raw[line.clone()]));
    let lengths = headers(raw, "Content-Length").len();
    if !ended || lengths > 1 || (lengths == 0 && body.is_empty()) || !headers(head, "Transfer-Encoding").is_empty() {
        return raw.to_vec();
    }
    set_header(raw, "Content-Length", body.len().to_string().as_bytes())
}

/// The same for a message that is shown without its chunks: with a length in their place it can be sent.
pub fn fit_length(message: &[u8]) -> Vec<u8> {
    let (_, body) = message_parts(message);
    if headers(message, "Transfer-Encoding").is_empty() {
        return update_length(message);
    }
    set_header(&remove_header(message, "Transfer-Encoding"), "Content-Length", body.len().to_string().as_bytes())
}
