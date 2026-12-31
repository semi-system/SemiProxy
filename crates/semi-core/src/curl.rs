//! A request as a command for the shell.

use semi_http::parse_head;

use crate::store::Message;

/// For Bash and its relatives. Nothing in the request can become a command.
pub fn to_curl(url: &str, request: &Message) -> String {
    let head = parse_head(&request.head).ok().flatten();
    let method = head.as_ref().and_then(|head| head.request()).map_or(&b"GET"[..], |(method, ..)| method);
    // With only another name for the method it would wait for a body, which never comes.
    let asks = if method == b"HEAD" && request.body.is_empty() { "-I".to_owned() } else { format!("-X {}", quote(method)) };
    let mut command = format!("curl --http1.1 --path-as-is --globoff -i -k {asks}");
    let host = url.split('/').nth(2).unwrap_or_default().as_bytes();
    for (name, value) in head.iter().flat_map(|head| head.fields()) {
        // It counts for itself, and names the host by itself.
        if name.eq_ignore_ascii_case(b"Content-Length") || (name.eq_ignore_ascii_case(b"Host") && value.eq_ignore_ascii_case(host)) {
            continue;
        }
        // Without the semicolon it would leave out a header that is empty.
        let line = if value.is_empty() { [name, b";"].concat() } else { [name, b": ", value].concat() };
        command += &format!(" -H {}", quote(&line));
    }
    if !request.body.is_empty() {
        // Not --data-binary: that would take a body that starts with @ for the name of a file, and send the file.
        command += &format!(" --data-raw {}", quote(&request.body));
    }
    format!("{command} {}", quote(url.as_bytes()))
}

fn quote(bytes: &[u8]) -> String {
    match str::from_utf8(bytes) {
        Ok(text) if !text.chars().any(char::is_control) => format!("'{}'", text.replace('\'', r"'\''")),
        _ => {
            let escaped = bytes.iter().map(|&byte| match byte {
                b'\'' | b'\\' => format!("\\{}", byte as char),
                b' '..=b'~' => (byte as char).to_string(),
                // Always three digits, so that a digit after it is not taken for a part of it.
                _ => format!("\\{byte:03o}"),
            });
            format!("$'{}'", escaped.collect::<String>())
        }
    }
}
