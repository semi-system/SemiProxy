//! The ways in which web applications write bytes as text.

use std::io::Write;

use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use openssl::hash::{MessageDigest, hash};
use semi_http::decode_body;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    /// Only what has a meaning in an address.
    Url,
    /// Every byte.
    UrlAll,
    Html,
    Base64,
    Hex,
    Gzip,
}

/// What may come out of a few compressed bytes.
const LIMIT: usize = 64 << 20;

const LENIENT: GeneralPurposeConfig =
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true);

pub fn encode(codec: Codec, bytes: &[u8]) -> Vec<u8> {
    let percent = |byte: &u8| format!("%{byte:02x}").into_bytes();
    match codec {
        Codec::Url => bytes
            .iter()
            .flat_map(|byte| if byte.is_ascii_alphanumeric() || b"-._~".contains(byte) { vec![*byte] } else { percent(byte) })
            .collect(),
        Codec::UrlAll => bytes.iter().flat_map(percent).collect(),
        Codec::Html => bytes
            .iter()
            .flat_map(|byte| match byte {
                b'<' => b"&lt;".to_vec(),
                b'>' => b"&gt;".to_vec(),
                b'&' => b"&amp;".to_vec(),
                b'"' => b"&quot;".to_vec(),
                b'\'' => b"&#39;".to_vec(),
                other => vec![*other],
            })
            .collect(),
        Codec::Base64 => base64::engine::general_purpose::STANDARD.encode(bytes).into_bytes(),
        Codec::Hex => bytes.iter().flat_map(|byte| format!("{byte:02x}").into_bytes()).collect(),
        Codec::Gzip => {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            // Writing to memory does not fail.
            let _ = encoder.write_all(bytes);
            encoder.finish().unwrap_or_default()
        }
    }
}

pub fn decode(codec: Codec, bytes: &[u8]) -> Result<Vec<u8>, String> {
    match codec {
        Codec::Url | Codec::UrlAll => Ok(from_percent(bytes)),
        Codec::Html => Ok(from_html(bytes)),
        Codec::Base64 => from_base64(bytes),
        Codec::Hex => from_hex(bytes),
        Codec::Gzip => {
            let decoded = decode_body(Some(b"gzip"), bytes, LIMIT);
            if decoded.problem.is_some() { Err("This is not a complete gzip file".into()) } else { Ok(decoded.bytes) }
        }
    }
}

/// Finds out for itself how something was written, if that can be told.
pub fn guess(bytes: &[u8]) -> Option<(Codec, Vec<u8>)> {
    if bytes.starts_with(b"\x1f\x8b") {
        return decode(Codec::Gzip, bytes).ok().map(|decoded| (Codec::Gzip, decoded));
    }
    let coded = |codec| decode(codec, bytes).ok().filter(|decoded| decoded != bytes).map(|decoded| (codec, decoded));
    let text = bytes.trim_ascii();
    if text.windows(3).any(|part| part[0] == b'%' && digit(part[1]).is_some() && digit(part[2]).is_some()) {
        return coded(Codec::Url);
    }
    if text.contains(&b'&')
        && let Some(found) = coded(Codec::Html)
    {
        return Some(found);
    }
    // A short word can look like either of these.
    if text.len() < 8 {
        return None;
    }
    let sensible = |(_, decoded): &(Codec, Vec<u8>)| {
        decoded.starts_with(b"\x1f\x8b")
            || str::from_utf8(decoded).is_ok_and(|text| !text.chars().any(|sign| sign.is_control() && !"\t\r\n".contains(sign)))
    };
    coded(Codec::Hex).filter(sensible).or_else(|| coded(Codec::Base64).filter(sensible))
}

fn digit(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).and_then(|digit| u8::try_from(digit).ok())
}

/// What is not a code stays as it is.
fn from_percent(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let code = || Some(digit(*bytes.get(at + 1)?)? << 4 | digit(*bytes.get(at + 2)?)?);
        match (byte, code()) {
            (b'%', Some(value)) => {
                out.push(value);
                at += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                at += 1;
            }
            _ => {
                out.push(byte);
                at += 1;
            }
        }
    }
    out
}

fn wrong(kind: &str, at: usize, byte: u8) -> String {
    let shown = if byte.is_ascii_graphic() { format!("'{}'", char::from(byte)) } else { format!("0x{byte:02x}") };
    format!("This is not {kind}: character {} is {shown}", at + 1)
}

fn from_base64(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut clean = Vec::with_capacity(bytes.len());
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'-' => clean.push(b'+'),
            b'_' => clean.push(b'/'),
            b'+' | b'/' | b'=' => clean.push(byte),
            _ if byte.is_ascii_alphanumeric() => clean.push(byte),
            _ if byte.is_ascii_whitespace() => {}
            _ => return Err(wrong("Base64", at, byte)),
        }
    }
    let engine = GeneralPurpose::new(&alphabet::STANDARD, LENIENT);
    engine.decode(&clean).map_err(|_| "This is not Base64: its length is not right".into())
}

fn from_hex(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let start = if bytes.starts_with(b"0x") || bytes.starts_with(b"0X") { 2 } else { 0 };
    let mut digits = Vec::new();
    for (at, &byte) in bytes.iter().enumerate().skip(start) {
        match digit(byte) {
            Some(digit) => digits.push(digit),
            None if byte.is_ascii_whitespace() || b":-,".contains(&byte) => {}
            None => return Err(wrong("hex", at, byte)),
        }
    }
    if digits.len() % 2 == 1 {
        return Err("This is not hex: one digit is missing".into());
    }
    Ok(digits.chunks(2).map(|pair| pair[0] << 4 | pair[1]).collect())
}

/// The names that are common outside of ASCII. Everything else can be written as a number.
const NAMES: [(&str, char); 38] = [
    ("lt", '<'),
    ("gt", '>'),
    ("amp", '&'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{a0}'),
    ("copy", '©'),
    ("reg", '®'),
    ("euro", '€'),
    ("pound", '£'),
    ("sect", '§'),
    ("deg", '°'),
    ("middot", '·'),
    ("laquo", '«'),
    ("raquo", '»'),
    ("hellip", '…'),
    ("ndash", '–'),
    ("mdash", '—'),
    ("lsquo", '‘'),
    ("rsquo", '’'),
    ("ldquo", '“'),
    ("rdquo", '”'),
    ("aacute", 'á'),
    ("agrave", 'à'),
    ("acirc", 'â'),
    ("atilde", 'ã'),
    ("auml", 'ä'),
    ("eacute", 'é'),
    ("egrave", 'è'),
    ("ecirc", 'ê'),
    ("iacute", 'í'),
    ("oacute", 'ó'),
    ("ocirc", 'ô'),
    ("otilde", 'õ'),
    ("ouml", 'ö'),
    ("uacute", 'ú'),
    ("uuml", 'ü'),
    ("ccedil", 'ç'),
];

fn from_html(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(start) = rest.iter().position(|&byte| byte == b'&') {
        out.extend_from_slice(&rest[..start]);
        rest = &rest[start..];
        let end = rest.iter().take(12).position(|&byte| byte == b';');
        let sign = end.and_then(|end| {
            let name = str::from_utf8(&rest[1..end]).ok()?;
            let number = match name.strip_prefix('#') {
                Some(number) => match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                },
                None => return NAMES.iter().find(|(known, _)| *known == name).map(|(_, sign)| *sign),
            };
            char::from_u32(number)
        });
        match (sign, end) {
            (Some(sign), Some(end)) => {
                out.extend_from_slice(sign.encode_utf8(&mut [0; 4]).as_bytes());
                rest = &rest[end + 1..];
            }
            _ => {
                out.push(b'&');
                rest = &rest[1..];
            }
        }
    }
    out.extend_from_slice(rest);
    out
}

pub fn hash_names() -> &'static [&'static str] {
    &["MD5", "SHA-1", "SHA-224", "SHA-256", "SHA-384", "SHA-512", "SHA3-256", "SHA3-512"]
}

/// In hex.
pub fn hashes(name: &str, bytes: &[u8]) -> Option<String> {
    let digest = match name {
        "MD5" => MessageDigest::md5(),
        "SHA-1" => MessageDigest::sha1(),
        "SHA-224" => MessageDigest::sha224(),
        "SHA-256" => MessageDigest::sha256(),
        "SHA-384" => MessageDigest::sha384(),
        "SHA-512" => MessageDigest::sha512(),
        "SHA3-256" => MessageDigest::sha3_256(),
        "SHA3-512" => MessageDigest::sha3_512(),
        _ => return None,
    };
    hash(digest, bytes).ok().map(|sum| sum.iter().map(|byte| format!("{byte:02x}")).collect())
}
