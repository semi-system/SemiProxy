use semi_http::{BodyError, BodyReader, Framing, Head, parse_head, request_framing, response_framing};

fn head(raw: &str) -> Head {
    parse_head(raw.as_bytes()).unwrap().unwrap()
}

/// Everything at once: the body, how much of the input it took, and whether it is whole.
fn read(framing: Framing, input: &[u8]) -> Result<(Vec<u8>, usize, bool), BodyError> {
    let mut out = Vec::new();
    let progress = BodyReader::new(framing).feed(input, &mut out)?;
    Ok((out, progress.consumed, progress.done))
}

#[test]
fn length_decides() {
    let head = head("POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\n");
    assert_eq!(request_framing(&head), Ok(Framing::Length(3)));
    assert_eq!(read(Framing::Length(3), b"abcdef"), Ok((b"abc".to_vec(), 3, true)));
}

#[test]
fn a_request_without_length_has_no_body() {
    assert_eq!(request_framing(&head("POST / HTTP/1.1\r\n\r\n")), Ok(Framing::Empty));
    assert_eq!(read(Framing::Empty, b"next"), Ok((vec![], 0, true)));
}

#[test]
fn a_response_without_length_ends_with_the_connection() {
    let framing = response_framing(&head("HTTP/1.1 200 OK\r\n\r\n"), b"GET").unwrap();
    assert_eq!(framing, Framing::UntilClose);
    let mut reader = BodyReader::new(framing);
    let mut out = Vec::new();
    assert!(!reader.feed(b"abc", &mut out).unwrap().done);
    assert_eq!((reader.end(), out), (Ok(()), b"abc".to_vec()));
}

#[test]
fn chunked_wins_over_length() {
    let head = head("POST / HTTP/1.1\r\nContent-Length: 3\r\nTransfer-Encoding: gzip, Chunked\r\n\r\n");
    assert_eq!(request_framing(&head), Ok(Framing::Chunked));
}

#[test]
fn different_lengths_are_refused() {
    let refused = head("POST / HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 4\r\n\r\n");
    assert_eq!(request_framing(&refused), Err(BodyError::ConflictingLength));
    let same = head("POST / HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 3, 3\r\n\r\n");
    assert_eq!(request_framing(&same), Ok(Framing::Length(3)));
    for length in ["-1", "+3", "3x", "", "99999999999999999999"] {
        let bad = head(&format!("POST / HTTP/1.1\r\nContent-Length: {length}\r\n\r\n"));
        assert_eq!(request_framing(&bad), Err(BodyError::BadLength), "{length}");
    }
}

#[test]
fn head_204_and_304_have_no_body() {
    let long = "\r\nContent-Length: 9\r\n\r\n";
    assert_eq!(response_framing(&head(&format!("HTTP/1.1 200 OK{long}")), b"HEAD"), Ok(Framing::Empty));
    for status in ["100 Continue", "204 No Content", "304 Not Modified"] {
        assert_eq!(response_framing(&head(&format!("HTTP/1.1 {status}{long}")), b"GET"), Ok(Framing::Empty));
    }
    assert_eq!(response_framing(&head(&format!("HTTP/1.1 200 OK{long}")), b"CONNECT"), Ok(Framing::Empty));
}

const CHUNKED: &[u8] = b"4\r\nWiki\r\n6;name=\"x\"\r\npedia \r\nE\r\nin \r\n\r\nchunks.\r\n0\r\nTrailer: x\r\n\r\n";

#[test]
fn chunk_extensions_and_trailers_are_skipped() {
    let expected = b"Wikipedia in \r\n\r\nchunks.".to_vec();
    assert_eq!(read(Framing::Chunked, CHUNKED), Ok((expected, CHUNKED.len(), true)));
}

#[test]
fn chunked_survives_any_split() {
    let whole = read(Framing::Chunked, CHUNKED).unwrap().0;
    for first in 0..CHUNKED.len() {
        for second in first..CHUNKED.len() {
            let mut reader = BodyReader::new(Framing::Chunked);
            let mut out = Vec::new();
            let mut done = false;
            for part in [&CHUNKED[..first], &CHUNKED[first..second], &CHUNKED[second..]] {
                let progress = reader.feed(part, &mut out).unwrap();
                assert_eq!(progress.consumed, part.len());
                done = progress.done;
            }
            assert!(done && out == whole, "at {first} and {second}");
        }
    }
}

#[test]
fn bytes_after_the_body_are_not_consumed() {
    let input = [CHUNKED, b"HTTP/1.1 200 OK"].concat();
    assert_eq!(read(Framing::Chunked, &input).unwrap().1, CHUNKED.len());
}

#[test]
fn bad_chunks_are_errors() {
    for input in [&b"x\r\n"[..], b"\r\n", b"3\r\nabcX", b"fffffffffffffffff\r\n", b"-1\r\n"] {
        assert_eq!(read(Framing::Chunked, input), Err(BodyError::BadChunk), "{input:?}");
    }
    let endless = vec![b'1'; 100_000];
    assert_eq!(read(Framing::Chunked, &endless), Err(BodyError::BadChunk));
}

#[test]
fn closing_early_is_an_error() {
    let mut reader = BodyReader::new(Framing::Length(10));
    reader.feed(b"abcd", &mut Vec::new()).unwrap();
    assert_eq!(reader.end(), Err(BodyError::UnexpectedEnd));
    let mut reader = BodyReader::new(Framing::Chunked);
    reader.feed(b"4\r\nWiki\r\n", &mut Vec::new()).unwrap();
    assert_eq!(reader.end(), Err(BodyError::UnexpectedEnd));
}

/// What cannot be read as chunks is still there, wherever the pieces were cut.
#[test]
fn nothing_is_lost_when_a_chunk_is_wrong() {
    for (input, body, rest) in [
        (&b"<html>all of it</html>"[..], &b""[..], &b"<html>all of it</html>"[..]),
        (b"3\r\nabc\r\nzz\r\nrest", b"abc", b"zz\r\nrest"),
        (b"3\r\nabcdef", b"abc", b"def"),
        (b"3\r\nabc\r\nbeef<x", b"abc", b"beef<x"),
    ] {
        for split in 0..=input.len() {
            let (first, second) = input.split_at(split);
            let mut reader = BodyReader::new(Framing::Chunked);
            let mut out = Vec::new();
            let left = match reader.feed(first, &mut out) {
                Err(_) => [reader.unread(first), second.to_vec()].concat(),
                Ok(_) => {
                    assert_eq!(reader.feed(second, &mut out), Err(BodyError::BadChunk), "at {split} of {input:?}");
                    reader.unread(second)
                }
            };
            assert_eq!((out.as_slice(), left.as_slice()), (body, rest), "at {split}");
        }
    }
}
