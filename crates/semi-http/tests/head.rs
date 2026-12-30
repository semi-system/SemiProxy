use semi_http::{HeadError, MAX_HEAD, parse_head};

#[test]
fn keeps_bytes_as_received() {
    let raw = b"GET /a HTTP/1.1\r\nhOsT:  x \r\nX-A: 1\r\nx-a: 2\r\nbroken line\r\n\r\n";
    let head = parse_head(raw).unwrap().unwrap();
    assert_eq!(head.raw(), raw);
    assert_eq!(head.request(), Some((&b"GET"[..], &b"/a"[..], &b"HTTP/1.1"[..])));
    assert_eq!(head.header("host"), Some(&b"x"[..]));
    assert_eq!(head.headers("X-A").collect::<Vec<_>>(), [b"1", b"2"]);
}

#[test]
fn what_follows_the_head_is_not_part_of_it() {
    let head = parse_head(b"HTTP/1.1 404 Not Found\r\nA: b\r\n\r\nbody").unwrap().unwrap();
    assert_eq!(head.raw(), b"HTTP/1.1 404 Not Found\r\nA: b\r\n\r\n");
    assert_eq!(head.status(), Some(404));
    assert_eq!(head.request(), None);
}

#[test]
fn a_status_line_may_lack_its_reason() {
    assert_eq!(parse_head(b"HTTP/1.1 200\r\n\r\n").unwrap().unwrap().status(), Some(200));
}

#[test]
fn accepts_bare_line_feeds() {
    let raw = b"GET / HTTP/1.1\nHost: x\n\n";
    let head = parse_head(raw).unwrap().unwrap();
    assert_eq!((head.raw(), head.header("Host")), (&raw[..], Some(&b"x"[..])));
}

#[test]
fn incomplete_is_none() {
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    for end in 0..raw.len() {
        assert!(parse_head(&raw[..end]).unwrap().is_none(), "at {end}");
    }
}

#[test]
fn refuses_more_than_a_mebibyte() {
    let mut raw = b"GET / HTTP/1.1\r\nX: ".to_vec();
    raw.resize(MAX_HEAD + 1, b'a');
    assert_eq!(parse_head(&raw), Err(HeadError::TooLarge));
}

#[test]
fn refuses_what_is_not_http() {
    assert_eq!(parse_head(b"hello\r\n\r\n"), Err(HeadError::BadStartLine));
    assert_eq!(parse_head(b"\x16\x03\x01\r\n\r\n"), Err(HeadError::BadStartLine));
}

#[test]
fn removing_a_header_leaves_the_rest() {
    let raw = b"GET / HTTP/1.1\r\nA:  1 \r\nProxy-Connection: keep-alive\r\nb :2\r\nPROXY-CONNECTION: x\r\n\r\n";
    let head = parse_head(raw).unwrap().unwrap().without_header("proxy-connection");
    assert_eq!(head.raw(), b"GET / HTTP/1.1\r\nA:  1 \r\nb :2\r\n\r\n");
    assert_eq!(head.header("A"), Some(&b"1"[..]));
}

#[test]
fn a_continued_line_goes_with_its_header() {
    let raw = b"GET / HTTP/1.1\r\nA: 1\r\n more\r\nB: 2\r\n\r\n";
    let head = parse_head(raw).unwrap().unwrap().without_header("A");
    assert_eq!(head.raw(), b"GET / HTTP/1.1\r\nB: 2\r\n\r\n");
}

#[test]
fn another_target_leaves_the_rest() {
    let head = parse_head(b"GET http://x/a?b HTTP/1.1\r\nHost: x\r\n\r\n").unwrap().unwrap().with_target(b"/a?b");
    assert_eq!(head.raw(), b"GET /a?b HTTP/1.1\r\nHost: x\r\n\r\n");
    assert_eq!(head.header("Host"), Some(&b"x"[..]));
}
