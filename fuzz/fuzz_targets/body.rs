#![no_main]

use libfuzzer_sys::fuzz_target;
use semi_http::{BodyReader, Framing};

// However the pieces arrive, the body is the same.
fuzz_target!(|input: (u8, Vec<u8>)| {
    let (split, data) = input;
    let mut whole = Vec::new();
    let expected = BodyReader::new(Framing::Chunked).feed(&data, &mut whole);

    let (first, second) = data.split_at(data.len() * usize::from(split) / 256);
    let mut reader = BodyReader::new(Framing::Chunked);
    let mut out = Vec::new();
    let result = reader.feed(first, &mut out).and_then(|a| {
        let b = reader.feed(second, &mut out)?;
        Ok((a.consumed + b.consumed, b.done))
    });
    assert_eq!(result, expected.map(|progress| (progress.consumed, progress.done)));
    assert_eq!(out, whole);
});
