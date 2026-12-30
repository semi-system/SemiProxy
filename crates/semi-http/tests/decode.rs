use std::io::{Read, Write};

use flate2::{Compression, read::GzEncoder, write};
use semi_http::{Decoded, Problem, decode_body, pretty_body};

const TEXT: &[u8] = b"the same words, the same words, the same words";
const LIMIT: usize = 1 << 20;

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    GzEncoder::new(data, Compression::default()).read_to_end(&mut out).unwrap();
    out
}

fn brotli(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    brotli::CompressorWriter::new(&mut out, 4096, 5, 22).write_all(data).unwrap();
    out
}

fn whole(bytes: &[u8]) -> Decoded {
    Decoded { bytes: bytes.to_vec(), problem: None }
}

#[test]
fn every_encoding_opens() {
    let mut zlib = write::ZlibEncoder::new(Vec::new(), Compression::default());
    zlib.write_all(TEXT).unwrap();
    let mut bare = write::DeflateEncoder::new(Vec::new(), Compression::default());
    bare.write_all(TEXT).unwrap();
    let zstd = ruzstd::encoding::compress_to_vec(TEXT, ruzstd::encoding::CompressionLevel::Fastest);
    for (name, data) in [
        ("gzip", gzip(TEXT)),
        ("X-GZIP", gzip(TEXT)),
        ("deflate", zlib.finish().unwrap()),
        ("deflate", bare.finish().unwrap()),
        ("br", brotli(TEXT)),
        ("zstd", zstd),
        ("identity", TEXT.to_vec()),
        ("", TEXT.to_vec()),
    ] {
        assert_eq!(decode_body(Some(name.as_bytes()), &data, LIMIT), whole(TEXT), "{name}");
    }
    assert_eq!(decode_body(None, TEXT, LIMIT), whole(TEXT));
}

#[test]
fn the_last_encoding_is_opened_first() {
    assert_eq!(decode_body(Some(b"gzip, br"), &brotli(&gzip(TEXT)), LIMIT), whole(TEXT));
}

#[test]
fn a_bomb_stops_at_the_limit() {
    let mut bomb = Vec::new();
    GzEncoder::new(std::io::repeat(0).take(1 << 28), Compression::fast()).read_to_end(&mut bomb).unwrap();
    let decoded = decode_body(Some(b"gzip"), &bomb, LIMIT);
    assert_eq!((decoded.bytes.len(), decoded.problem), (LIMIT, Some(Problem::TooLarge)));
}

#[test]
fn corrupt_input_keeps_what_was_read() {
    let text: Vec<u8> = (0..200_000u32).flat_map(|n| n.to_string().into_bytes()).collect();
    let data = gzip(&text);
    let decoded = decode_body(Some(b"gzip"), &data[..data.len() / 2], 1 << 24);
    assert_eq!(decoded.problem, Some(Problem::Corrupt));
    assert!(!decoded.bytes.is_empty() && text.starts_with(&decoded.bytes));
}

#[test]
fn an_unknown_encoding_is_left_alone() {
    let decoded = decode_body(Some(b"compress"), TEXT, LIMIT);
    assert_eq!(decoded, Decoded { bytes: TEXT.to_vec(), problem: Some(Problem::UnknownEncoding("compress".into())) });
}

#[test]
fn an_empty_body_is_no_problem() {
    assert_eq!(decode_body(Some(b"gzip"), b"", LIMIT), whole(b""));
}

#[test]
fn json_is_indented_and_otherwise_unchanged() {
    let body = br#"{"b":1.10,"a":[1,12345678901234567890123],"s":"\u00e9\/"}"#;
    let expected = "{\n  \"b\": 1.10,\n  \"a\": [\n    1,\n    12345678901234567890123\n  ],\n  \"s\": \"\\u00e9\\/\"\n}";
    assert_eq!(pretty_body(body), expected.as_bytes());
    assert_eq!(pretty_body(b"{}"), b"{}");
    assert_eq!(pretty_body(b"[ ]"), b"[]");
}

#[test]
fn what_is_not_json_stays() {
    for body in [&b"<p>x</p>"[..], b"", b"{broken", b"{\"a\":1} trailing", b"plain"] {
        assert_eq!(pretty_body(body), body);
    }
}

/// Every level would be indented more than the one before, so a few bytes could fill the memory.
#[test]
fn deep_nesting_stays_small() {
    for depth in [1000, 16_000, 200_000] {
        let body = [vec![b'['; depth], vec![b']'; depth]].concat();
        let pretty = pretty_body(&body);
        assert!(pretty.len() <= body.len() * 200, "{depth}: {}", pretty.len());
        assert_eq!(pretty.iter().filter(|byte| !byte.is_ascii_whitespace()).count(), body.len());
    }
}

#[test]
fn every_frame_of_zstd_is_opened() {
    let frame = |data: &[u8]| ruzstd::encoding::compress_to_vec(data, ruzstd::encoding::CompressionLevel::Fastest);
    assert_eq!(decode_body(Some(b"zstd"), &[frame(b"one "), frame(b"two")].concat(), LIMIT), whole(b"one two"));
    let damaged = decode_body(Some(b"zstd"), &[frame(b"one "), b"rubbish".to_vec()].concat(), LIMIT);
    assert_eq!(damaged, Decoded { bytes: b"one ".to_vec(), problem: Some(Problem::Corrupt) });
}
