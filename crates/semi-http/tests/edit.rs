use semi_http::{fit_length, message_parts, remove_header, set_header, update_length};

#[test]
fn a_message_is_split_at_its_empty_line() {
    assert_eq!(message_parts(b"A / x\r\nB: c\r\n\r\nbody\r\n\r\n"), (&b"A / x\r\nB: c\r\n\r\n"[..], &b"body\r\n\r\n"[..]));
    assert_eq!(message_parts(b"A\nB: c\n\nbody"), (&b"A\nB: c\n\n"[..], &b"body"[..]));
    assert_eq!(message_parts(b"A\r\nB: c\r\n"), (&b"A\r\nB: c\r\n"[..], &b""[..]));
    assert_eq!(message_parts(b""), (&b""[..], &b""[..]));
}

#[test]
fn only_the_value_of_the_length_changes() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\ncontent-LENGTH:   5\r\nX: y\r\n\r\nabc";
    assert_eq!(update_length(raw), b"POST / HTTP/1.1\r\nHost: x\r\ncontent-LENGTH:   3\r\nX: y\r\n\r\nabc");
}

#[test]
fn a_length_that_is_missing_is_added_for_a_body() {
    assert_eq!(update_length(b"POST / HTTP/1.1\r\nHost: x\r\n\r\nabc"), b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabc");
    assert_eq!(update_length(b"P / HTTP/1.1\nHost: x\n\nabc"), b"P / HTTP/1.1\nHost: x\nContent-Length: 3\n\nabc");
    assert_eq!(update_length(b"GET / HTTP/1.1\r\n\r\n"), b"GET / HTTP/1.1\r\n\r\n");
}

#[test]
fn what_is_meant_to_be_strange_stays() {
    for raw in [
        &b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\nContent-Length: 9\r\n\r\n0\r\n\r\n"[..],
        b"POST / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 9\r\n\r\nabc",
        b"POST / HTTP/1.1\r\nHost: x\r\n",
        b"nonsense",
    ] {
        assert_eq!(update_length(raw), raw);
    }
}

#[test]
fn headers_are_set_and_removed_in_place() {
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\nConnection: keep-alive\r\nA: b\r\n\r\nbody";
    assert_eq!(set_header(raw, "connection", b"close"), b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\nA: b\r\n\r\nbody");
    assert_eq!(set_header(raw, "New", b"1"), b"GET / HTTP/1.1\r\nHost: x\r\nConnection: keep-alive\r\nA: b\r\nNew: 1\r\n\r\nbody");
    assert_eq!(remove_header(raw, "HOST"), b"GET / HTTP/1.1\r\nConnection: keep-alive\r\nA: b\r\n\r\nbody");
    assert_eq!(remove_header(b"GET / HTTP/1.1\r\nA: 1\r\n more\r\nB: 2\r\n\r\n", "a"), b"GET / HTTP/1.1\r\nB: 2\r\n\r\n");
}

#[test]
fn chunks_that_are_gone_become_a_length() {
    let raw = b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\nA: b\r\n\r\nabc";
    assert_eq!(fit_length(raw), b"POST / HTTP/1.1\r\nA: b\r\nContent-Length: 3\r\n\r\nabc");
    assert_eq!(fit_length(b"GET / HTTP/1.1\r\n\r\n"), b"GET / HTTP/1.1\r\n\r\n");
}
