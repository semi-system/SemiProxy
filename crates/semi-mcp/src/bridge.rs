//! For an AI that starts a program and talks to it through its input and output. Everything goes on to the SemiProxy that is running,
//! because only that one has the project.

use std::io::{self, BufRead, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::FILE;

const NOT_THERE: &str = "SemiProxy is not running, or MCP is turned off in its settings";

/// Where the server is, for nobody but this user.
pub(crate) fn write_place(file: &Path, port: u16, token: &str) -> io::Result<()> {
    let _ = std::fs::remove_file(file);
    let mut options = std::fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(json!({ "port": port, "token": token }).to_string().as_bytes())
}

/// Runs until the input ends.
pub fn run(folder: &Path, input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        // It may have been started again since the last time.
        let answer = ask(&folder.join(FILE), &line).unwrap_or_else(|_| {
            let id = serde_json::from_str::<Value>(&line).ok().and_then(|message| message.get("id").cloned());
            id.map(|id| json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": NOT_THERE } }).to_string())
                .unwrap_or_default()
        });
        if !answer.is_empty() {
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
    }
    Ok(())
}

fn ask(file: &Path, message: &str) -> io::Result<String> {
    let place: Value = serde_json::from_slice(&std::fs::read(file)?)?;
    let port = place["port"].as_u64().and_then(|port| u16::try_from(port).ok()).ok_or(io::ErrorKind::InvalidData)?;
    let token = place["token"].as_str().unwrap_or_default();
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    stream.set_read_timeout(Some(Duration::from_secs(300)))?;
    // After a crash somebody else may have the port. Whoever knows the token can show it without saying it, and only then gets it.
    let question = crate::new_token();
    stream.write_all(format!("GET /proof HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Question: {question}\r\n\r\n").as_bytes())?;
    if read_answer(&mut stream)? != proof(token, &question) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n",
        message.len()
    );
    stream.write_all(&[head.as_bytes(), message.as_bytes()].concat())?;
    read_answer(&mut stream)
}

/// What only somebody with the token can tell.
pub(crate) fn proof(token: &str, question: &str) -> String {
    let sum = openssl::sha::sha256(format!("semiproxy proof\n{token}\n{question}\n{token}").as_bytes());
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn read_answer(stream: &mut TcpStream) -> io::Result<String> {
    let mut answer = Vec::new();
    let mut part = [0; 64 * 1024];
    loop {
        let size = stream.read(&mut part)?;
        if size == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        answer.extend_from_slice(&part[..size]);
        let Ok(Some(head)) = semi_http::parse_head(&answer) else { continue };
        let length: usize = head.header("Content-Length").and_then(|value| str::from_utf8(value).ok()?.parse().ok()).unwrap_or(0);
        let start = head.raw().len();
        if answer.len() >= start + length {
            // JSON from the server has no line ends in it.
            return Ok(String::from_utf8_lossy(&answer[start..start + length]).into_owned());
        }
    }
}
