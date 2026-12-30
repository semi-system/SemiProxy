use std::io::Read;

use serde::de::IgnoredAny;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// All that could be read, also if there was a problem.
    pub bytes: Vec<u8>,
    pub problem: Option<Problem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Corrupt,
    TooLarge,
    UnknownEncoding(String),
}

/// Opens a compressed body, but never into more than `limit` bytes: a few kilobytes can become gigabytes.
pub fn decode_body(content_encoding: Option<&[u8]>, body: &[u8], limit: usize) -> Decoded {
    let mut decoded = Decoded { bytes: body.to_vec(), problem: None };
    if body.is_empty() {
        return decoded;
    }
    // The last one was applied last, so it is on the outside.
    for name in content_encoding.unwrap_or_default().rsplit(|&b| b == b',') {
        let name = String::from_utf8_lossy(name.trim_ascii()).to_ascii_lowercase();
        let input = std::mem::take(&mut decoded.bytes);
        let (bytes, problem) = match name.as_str() {
            "" | "identity" => (input, None),
            "gzip" | "x-gzip" => read(flate2::read::MultiGzDecoder::new(&input[..]), limit),
            // Meant to be zlib, but some servers send what is inside without its frame.
            "deflate" if is_zlib(&input) => read(flate2::read::ZlibDecoder::new(&input[..]), limit),
            "deflate" => read(flate2::read::DeflateDecoder::new(&input[..]), limit),
            "br" => read(brotli::Decompressor::new(&input[..], 4096), limit),
            "zstd" => read_zstd(&input, limit),
            _ => {
                decoded.bytes = input;
                decoded.problem.get_or_insert(Problem::UnknownEncoding(name));
                return decoded;
            }
        };
        decoded.bytes = bytes;
        decoded.problem = decoded.problem.or(problem);
    }
    decoded
}

/// There can be several frames, one after the other.
fn read_zstd(mut input: &[u8], limit: usize) -> (Vec<u8>, Option<Problem>) {
    let mut out = Vec::new();
    while !input.is_empty() {
        let Ok(mut frame) = ruzstd::decoding::StreamingDecoder::new(&mut input) else { return (out, Some(Problem::Corrupt)) };
        let (part, problem) = read(&mut frame, limit - out.len());
        out.extend_from_slice(&part);
        if problem.is_some() {
            return (out, problem);
        }
    }
    (out, None)
}

fn is_zlib(data: &[u8]) -> bool {
    matches!(data, [a, b, ..] if a & 0x0f == 8 && (u16::from(*a) << 8 | u16::from(*b)) % 31 == 0)
}

fn read(mut reader: impl Read, limit: usize) -> (Vec<u8>, Option<Problem>) {
    let mut out = Vec::new();
    let mut part = [0; 16 * 1024];
    loop {
        match reader.read(&mut part) {
            Ok(0) => return (out, None),
            Ok(size) => out.extend_from_slice(&part[..size]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return (out, Some(Problem::Corrupt)),
        }
        if out.len() > limit {
            out.truncate(limit);
            return (out, Some(Problem::TooLarge));
        }
    }
}

/// Deeper than this nothing is indented any further. Otherwise a few bytes from a server could become gigabytes.
const DEEPEST: usize = 32;

/// JSON with one value in a line. Only the space between the values changes, not how they are written. Anything else stays as it is.
pub fn pretty_body(body: &[u8]) -> Vec<u8> {
    let text = body.trim_ascii();
    if !matches!(text.first(), Some(b'{' | b'[')) || serde_json::from_slice::<IgnoredAny>(text).is_err() {
        return body.to_vec();
    }
    let mut out = Vec::with_capacity(text.len() * 2);
    let mut depth = 0;
    let mut at = 0;
    let line = |out: &mut Vec<u8>, depth: usize| {
        out.push(b'\n');
        out.resize(out.len() + depth.min(DEEPEST) * 2, b' ');
    };
    while at < text.len() {
        let byte = text[at];
        at += 1;
        match byte {
            b'"' => {
                let from = at - 1;
                while text[at] != b'"' {
                    at += if text[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
                out.extend_from_slice(&text[from..at]);
            }
            b'{' | b'[' => {
                out.push(byte);
                let rest = text[at..].trim_ascii_start();
                if matches!(rest.first(), Some(b'}' | b']')) {
                    out.push(rest[0]);
                    at = text.len() - rest.len() + 1;
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            b'}' | b']' => {
                depth -= 1;
                line(&mut out, depth);
                out.push(byte);
            }
            b',' => {
                out.push(byte);
                line(&mut out, depth);
            }
            b':' => out.extend_from_slice(b": "),
            b' ' | b'\t' | b'\r' | b'\n' => {}
            _ => out.push(byte),
        }
    }
    out
}
