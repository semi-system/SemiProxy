mod common;

use common::{Setup, expect, read};
use semi_core::codec::{Codec, encode};
use semi_core::proxy::intercept::{InterceptConfig, Verdict};
use semi_core::replace::{Part, ReplaceRule, Rules};
use semi_core::scope::{Scope, ScopeRule};
use semi_core::store::{Side, State, Version};
use semi_testserver::{Script, TestServer};
use tokio::io::AsyncWriteExt;

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

fn rule(side: Side, part: Part, find: &str, with: &str) -> ReplaceRule {
    ReplaceRule { enabled: true, side, part, find: find.into(), with: with.into(), regex: false, comment: String::new() }
}

fn regex(rule: ReplaceRule) -> ReplaceRule {
    ReplaceRule { regex: true, ..rule }
}

fn head(rules: Vec<ReplaceRule>, side: Side, raw: &str) -> String {
    let rules = Rules { rules, in_scope_only: false };
    String::from_utf8(rules.head(side, raw.as_bytes()).unwrap_or_else(|| raw.as_bytes().to_vec())).unwrap()
}

#[test]
fn headers_are_changed_line_by_line() {
    let raw = "GET /a HTTP/1.1\r\nHost: a\r\nX-A: a\r\nA: b\r\n\r\n";
    let request = |find: &str, with: &str| rule(Side::Request, Part::Header, find, with);
    assert_eq!(head(vec![request("X-A: a", "X-A: c")], Side::Request, raw), raw.replace("X-A: a", "X-A: c"));
    // Not the first line, and not the other side.
    assert_eq!(head(vec![request("GET", "PUT")], Side::Request, raw), raw);
    assert_eq!(head(vec![rule(Side::Response, Part::Header, "X-A: a", "")], Side::Request, raw), raw);
    // Nothing left of a header means that it goes, and nothing to look for that one is added.
    assert_eq!(head(vec![request("X-A: a", "")], Side::Request, raw), raw.replace("X-A: a\r\n", ""));
    assert_eq!(head(vec![request("", "X-New: 1")], Side::Request, raw), raw.replace("A: b\r\n", "A: b\r\nX-New: 1\r\n"));
    let found = head(vec![regex(request("^(x)-a: (.*)$", "$1: <$2>"))], Side::Request, raw);
    assert_eq!(found, raw, "upper and lower case differ, unless the expression says so");
    let found = head(vec![regex(request("(?i)^(x)-a: (.*)$", "$1: <$2>"))], Side::Request, raw);
    assert_eq!(found, raw.replace("X-A: a", "X: <a>"));
    // An expression that finds nothing at many places does no harm.
    assert_eq!(head(vec![regex(request("^$", "x"))], Side::Request, raw), raw);
}

#[test]
fn first_lines_and_rules_that_are_off() {
    let raw = "GET /a HTTP/1.1\r\nHost: a\r\n\r\n";
    let first = rule(Side::Request, Part::FirstLine, "/a", "/b");
    assert_eq!(head(vec![first.clone()], Side::Request, raw), "GET /b HTTP/1.1\r\nHost: a\r\n\r\n");
    assert_eq!(head(vec![ReplaceRule { enabled: false, ..first }], Side::Request, raw), raw);
    // One after the other.
    let rules = vec![rule(Side::Request, Part::FirstLine, "/a", "/b"), rule(Side::Request, Part::FirstLine, "/b", "/c")];
    assert_eq!(head(rules, Side::Request, raw), "GET /c HTTP/1.1\r\nHost: a\r\n\r\n");
}

#[test]
fn problems_are_told() {
    let rules = Rules {
        rules: vec![regex(rule(Side::Request, Part::Body, "(", "x")), rule(Side::Request, Part::Body, "", "x")],
        in_scope_only: false,
    };
    let problems = rules.problems();
    assert!(problems[0].1.contains("unclosed") && problems[1].1.contains("look for"), "{problems:?}");
    assert_eq!(rules.body(Side::Request, b"abc"), None);
    assert_eq!(Rules::from_json(&rules.to_json()), Some(rules));
}

async fn ask(setup: &Setup, server: &TestServer, rest: &str) -> tokio::net::TcpStream {
    let mut client = setup.client().await;
    let request = format!("POST http://{}/a HTTP/1.1\r\n{rest}", server.addr());
    client.write_all(request.as_bytes()).await.unwrap();
    client
}

fn set(setup: &Setup, rules: Vec<ReplaceRule>) {
    setup.interceptor.set_rules(Rules { rules, in_scope_only: false });
}

#[tokio::test]
async fn requests_are_changed_on_their_way() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    set(&setup, vec![rule(Side::Request, Part::Header, "A: 1", "A: 2")]);
    let mut client = ask(&setup, &server, "A: 1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n").await;
    assert_eq!(read(&mut client, OK.len()).await, OK);
    // Only the head is different. The body passes as it comes.
    assert_eq!(server.received(), [b"POST /a HTTP/1.1\r\nA: 2\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n".to_vec()]);
    assert!(setup.row_when(1, State::Done).await.edited);
    let edited = setup.store.message_of(1, Side::Request, Version::Edited).unwrap().unwrap();
    assert!(edited.head.starts_with(b"POST /a HTTP/1.1\r\nA: 2\r\n") && edited.body == b"abc");

    set(&setup, vec![rule(Side::Request, Part::Body, "b", "BBB")]);
    let mut client = ask(&setup, &server, "Content-Length: 3\r\n\r\nabc").await;
    assert_eq!(read(&mut client, OK.len()).await, OK);
    assert_eq!(server.received()[1], b"POST /a HTTP/1.1\r\nContent-Length: 5\r\n\r\naBBBc");
    // Nothing found means nothing changed.
    let mut client = ask(&setup, &server, "Content-Length: 1\r\n\r\nx").await;
    assert_eq!(read(&mut client, OK.len()).await, OK);
    assert!(!setup.row_when(3, State::Done).await.edited);
}

#[tokio::test]
async fn responses_are_changed_on_their_way() {
    let setup = Setup::new().await;
    let packed = encode(Codec::Gzip, b"{\"admin\":false}");
    let head = format!("HTTP/1.1 200 OK\r\nX-Frame-Options: DENY\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", packed.len());
    let answer = [head.as_bytes(), &packed].concat();
    let server = TestServer::plain(Script::Reply(answer.clone())).await;
    set(&setup, vec![rule(Side::Response, Part::Body, "false", "true"), rule(Side::Response, Part::Header, "X-Frame-Options: DENY", "")]);
    let mut client = ask(&setup, &server, "\r\n").await;
    let expected = b"HTTP/1.1 200 OK\r\nContent-Length: 14\r\n\r\n{\"admin\":true}";
    assert_eq!(read(&mut client, expected.len()).await, expected);
    setup.row_when(1, State::Done).await;
    assert_eq!(setup.message(1, Side::Response).body, packed);

    // Only the head: the body stays compressed.
    set(&setup, vec![rule(Side::Response, Part::Header, "X-Frame-Options: DENY", "")]);
    let expected = [head.replace("X-Frame-Options: DENY\r\n", "").as_bytes(), &packed].concat();
    expect(&mut client, format!("GET http://{}/ HTTP/1.1\r\n\r\n", server.addr()).as_bytes(), &expected).await;
}

#[tokio::test]
async fn it_can_be_kept_to_the_scope() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    let rules = vec![rule(Side::Request, Part::Header, "", "X: 1")];
    setup.interceptor.set_rules(Rules { rules, in_scope_only: true });
    setup.interceptor.set_scope(Scope { rules: vec![ScopeRule { enabled: true, include: true, text: "other.test".into(), regex: false }] });
    let mut client = ask(&setup, &server, "\r\n").await;
    assert_eq!(read(&mut client, OK.len()).await, OK);
    assert_eq!(server.received(), [b"POST /a HTTP/1.1\r\n\r\n".to_vec()]);
}

/// As in Burp: what is held is what would be sent.
#[tokio::test]
async fn rules_come_before_intercept() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Reply(OK.to_vec())).await;
    set(&setup, vec![rule(Side::Request, Part::Body, "b", "B")]);
    setup.interceptor.configure(InterceptConfig { enabled: true, ..InterceptConfig::default() });
    let mut client = ask(&setup, &server, "Content-Length: 3\r\n\r\nabc").await;
    let held = loop {
        if let Some(held) = setup.interceptor.held().pop() {
            break held;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    };
    assert_eq!(setup.interceptor.content(held.id).unwrap(), b"POST /a HTTP/1.1\r\nContent-Length: 3\r\n\r\naBc");
    setup.interceptor.answer(held.id, Verdict::Forward { edited: None, hold_response: false });
    assert_eq!(read(&mut client, OK.len()).await, OK);
    assert_eq!(server.received(), [b"POST /a HTTP/1.1\r\nContent-Length: 3\r\n\r\naBc".to_vec()]);
    assert!(setup.row_when(1, State::Done).await.edited);
}

#[test]
fn a_rule_that_matches_nothing_does_not_fill_the_memory() {
    let rules = Rules { rules: vec![regex(rule(Side::Response, Part::Body, "x*", &"y".repeat(100)))], in_scope_only: false };
    let begun = std::time::Instant::now();
    assert_eq!(rules.body(Side::Response, &vec![b'a'; 4_000_000]), None);
    assert!(begun.elapsed() < std::time::Duration::from_secs(if cfg!(debug_assertions) { 10 } else { 1 }), "{:?}", begun.elapsed());
    assert_eq!(rules.body(Side::Response, b"ax").unwrap(), [&b"y".repeat(100)[..], b"a", &b"y".repeat(100)].concat());
}

#[tokio::test]
async fn what_cannot_be_opened_is_not_changed() {
    let setup = Setup::new().await;
    let answer = b"HTTP/1.1 200 OK\r\nContent-Encoding: dcb\r\nContent-Type: text/html\r\nContent-Length: 5\r\n\r\n1\x001\xff1";
    let server = TestServer::plain(Script::Reply(answer.to_vec())).await;
    set(&setup, vec![rule(Side::Response, Part::Body, "1", "one")]);
    let mut client = ask(&setup, &server, "\r\n").await;
    assert_eq!(common::read(&mut client, answer.len()).await, answer);
}

#[tokio::test]
async fn compressed_requests_are_opened_for_rules() {
    let setup = Setup::new().await;
    let server = TestServer::plain(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec())).await;
    set(&setup, vec![rule(Side::Request, Part::Body, "old", "new")]);
    let packed = semi_core::codec::encode(semi_core::codec::Codec::Gzip, b"an old text");
    let mut client = setup.client().await;
    let head = format!("POST http://{}/ HTTP/1.1\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", server.addr(), packed.len());
    client.write_all(&[head.as_bytes(), &packed].concat()).await.unwrap();
    common::read(&mut client, 10).await;
    assert_eq!(String::from_utf8_lossy(&server.received()[0]), "POST / HTTP/1.1\r\nContent-Length: 11\r\n\r\nan new text");
}
