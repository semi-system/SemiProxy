use semi_core::curl::to_curl;
use semi_core::store::Message;

fn message(head: &[u8], body: &[u8]) -> Message {
    Message { head: head.to_vec(), body: body.to_vec(), cut: false }
}

#[test]
fn a_simple_request_stays_simple() {
    let request = message(b"GET /a?b=c HTTP/1.1\r\nHost: shop.test\r\nAccept: */*\r\n\r\n", b"");
    assert_eq!(
        to_curl("https://shop.test/a?b=c", &request),
        "curl --http1.1 --path-as-is --globoff -i -k -X 'GET' -H 'Accept: */*' 'https://shop.test/a?b=c'"
    );
}

#[test]
fn lengths_are_left_to_curl_and_other_hosts_are_kept() {
    let request = message(b"POST / HTTP/1.1\r\nHost: other\r\nContent-Length: 3\r\nX-Empty:\r\n\r\n", b"a=1");
    assert_eq!(
        to_curl("http://127.0.0.1:81/", &request),
        "curl --http1.1 --path-as-is --globoff -i -k -X 'POST' -H 'Host: other' -H 'X-Empty;' --data-raw 'a=1' 'http://127.0.0.1:81/'"
    );
}

/// Nothing in a request may become a command of the shell.
#[cfg(unix)]
#[test]
fn a_shell_sees_what_was_sent() {
    let nasty = "it's $(touch /tmp/no) `id` \"x\" \\ !";
    let head = format!("POST /{nasty} HTTP/1.1\r\nHost: x\r\nX-A: {nasty}\r\n\r\n");
    let request = message(head.as_bytes(), b"\x00\x01'\xff\n$HOME");
    let command = to_curl(&format!("http://x/{nasty}"), &request);
    let script = format!("curl() {{ for a in \"$@\"; do printf '%s\\n--\\n' \"$a\"; done; }}\n{command}");
    let output = std::process::Command::new("bash").args(["-c", &script]).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let arguments: Vec<_> = text.split("\n--\n").collect();
    assert!(arguments.contains(&format!("X-A: {nasty}").as_str()), "{text}");
    assert!(arguments.contains(&format!("http://x/{nasty}").as_str()), "{text}");
    // A shell cannot pass a zero byte. The rest has to be right.
    let request = message(b"POST / HTTP/1.1\r\n\r\n", b"\x01'\xff\n$HOME");
    let script =
        format!("curl() {{ while [ \"$1\" != --data-raw ]; do shift; done; printf %s \"$2\"; }}\n{}", to_curl("http://x/", &request));
    let output = std::process::Command::new("bash").args(["-c", &script]).output().unwrap();
    assert_eq!(output.stdout, b"\x01'\xff\n$HOME");
}

/// With the real program: it has rules of its own for some of what a page could make a browser send.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn curl_sends_what_was_sent() {
    use semi_testserver::{Script, TestServer};
    if std::process::Command::new("curl").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "there should be curl");
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let secret = folder.path().join("secret");
    std::fs::write(&secret, "SECRET").unwrap();
    let server = TestServer::plain(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec())).await;
    for (path, body) in [("/", format!("@{}", secret.display())), ("/?filter[name]=x&q={a,b}", "a=1".to_owned())] {
        let request = message(format!("POST {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes(), body.as_bytes());
        let command = to_curl(&format!("http://{}{path}", server.addr()), &request);
        let before = server.received().len();
        let output = std::process::Command::new("bash").args(["-c", &command]).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let received = server.received();
        assert_eq!(received.len(), before + 1);
        let sent = String::from_utf8_lossy(received.last().unwrap()).into_owned();
        assert!(sent.starts_with(&format!("POST {path} HTTP/1.1\r\n")) && sent.ends_with(&format!("\r\n\r\n{body}")), "{sent}");
    }
}

/// Otherwise curl waits for a body that never comes.
#[test]
fn head_is_asked_in_the_way_curl_knows() {
    let command = to_curl("http://a.test/", &message(b"HEAD / HTTP/1.1\r\nHost: a.test\r\n\r\n", b""));
    assert_eq!(command, "curl --http1.1 --path-as-is --globoff -i -k -I 'http://a.test/'");
}
