//! The server as a client sees it, with the engine behind it and a site that answers.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use semi_core::engine::{Engine, Event};
use semi_core::intruder::attack::Kind;
use semi_core::intruder::payloads::{PayloadSet, Source};
use semi_core::intruder::runner::{Config, Phase};
use semi_core::scope::{Scope, ScopeRule};
use semi_core::sender::Target;
use semi_core::store::{Finish, Side, Start, State};
use semi_mcp::{Rights, Server, bridge};
use semi_testserver::{Script, TestServer};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

const TOKEN: &str = "0123456789abcdef0123";

struct Setup {
    server: Option<Server>,
    engine: Option<Arc<Engine>>,
    runtime: Runtime,
    folder: tempfile::TempDir,
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.server.take();
        // Nobody else has it any more, or it would live on.
        assert!(Arc::into_inner(self.engine.take().unwrap()).is_some());
    }
}

impl Setup {
    fn new(send: bool, hide: bool) -> Setup {
        let folder = tempfile::tempdir().unwrap();
        let engine = Arc::new(Engine::start(folder.path(), Arc::new(|| {})).unwrap());
        let server = Server::start(&engine, folder.path(), 0, TOKEN, Rights { send, hide }).unwrap();
        Setup { server: Some(server), engine: Some(engine), runtime: Runtime::new().unwrap(), folder }
    }

    fn engine(&self) -> &Engine {
        self.engine.as_ref().unwrap()
    }

    fn port(&self) -> u16 {
        self.server.as_ref().unwrap().port()
    }

    /// The status and the body of an answer to exactly these headers.
    fn raw(&self, first: &str, headers: &str, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port())).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        write!(stream, "{first} HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut answer = Vec::new();
        let mut part = [0; 65536];
        loop {
            let size = stream.read(&mut part).unwrap();
            assert!(size > 0, "it was closed after {}", String::from_utf8_lossy(&answer));
            answer.extend_from_slice(&part[..size]);
            if let Some(head) = semi_http::parse_head(&answer).unwrap() {
                let length: usize = std::str::from_utf8(head.header("Content-Length").unwrap()).unwrap().parse().unwrap();
                if answer.len() == head.raw().len() + length {
                    return (head.status().unwrap(), String::from_utf8(answer[head.raw().len()..].to_vec()).unwrap());
                }
            }
        }
    }

    fn post(&self, message: &Value) -> (u16, Value) {
        let headers = format!("Host: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\n", self.port());
        let (status, body) = self.raw("POST /mcp", &headers, &message.to_string());
        (status, serde_json::from_str(&body).unwrap_or_default())
    }

    fn call(&self, name: &str, arguments: Value) -> Result<Value, String> {
        let (status, answer) =
            self.post(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": arguments } }));
        assert_eq!((status, &answer["id"]), (200, &json!(7)), "{answer}");
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{answer}")).to_owned();
        if result["isError"] == json!(true) {
            return Err(text);
        }
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), result["structuredContent"]);
        Ok(result["structuredContent"].clone())
    }

    fn add(&self, host: &str, target: &str, request: &str, response: &str) -> u64 {
        let store = self.engine().store();
        let (request_head, request_body) = request.split_once("\r\n\r\n").unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        self.runtime.block_on(async {
            let start = Start {
                host: host.into(),
                port: 443,
                tls: true,
                method: request.split(' ').next().unwrap().into(),
                target: target.into(),
                head: format!("{request_head}\r\n\r\n").into(),
                started_ms: 1,
            };
            let id = store.begin(start).await;
            store.body(id, Side::Request, request_body.into()).await;
            store.response_head(id, format!("{head}\r\n\r\n").into()).await;
            store.body(id, Side::Response, body.into()).await;
            let finish = Finish {
                state: State::Done,
                error: None,
                ip: String::new(),
                tls_version: "TLSv1.3".into(),
                verify_error: None,
                duration_ms: 5,
            };
            store.finish(id, finish).await;
            store.flush().await;
            id
        })
    }

    fn include(&self, address: &str) {
        let rule = ScopeRule { enabled: true, include: true, text: address.into(), regex: false };
        self.engine().set_scope(Scope { rules: vec![rule] });
    }
}

const LOGIN: &str = "POST /login HTTP/1.1\r\nHost: shop.test\r\nCookie: sid=very-secret-1\r\n\r\nuser=ada&password=hunter22";
const WELCOME: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: sid=very-secret-2; Path=/\r\n\r\n{\"token\":\"abc-very-secret\",\"name\":\"ada\"}";

#[test]
fn nobody_gets_in_without_the_token_or_from_a_website() {
    let setup = Setup::new(true, true);
    let port = setup.port();
    let host = format!("Host: 127.0.0.1:{port}\r\n");
    let token = format!("Authorization: Bearer {TOKEN}\r\n");
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let status = |first: &str, headers: &str| setup.raw(first, headers, ping).0;
    assert_eq!(status("POST /mcp", &format!("{host}{token}")), 200);
    assert_eq!(status("POST /mcp", &format!("Host: localhost:{port}\r\n{token}Origin: http://localhost:6274\r\n")), 200);
    assert_eq!(status("POST /mcp", &host), 401);
    assert_eq!(status("POST /mcp", &format!("{host}Authorization: Bearer 0123456789abcdef0124\r\n")), 401);
    assert_eq!(status("POST /mcp", &format!("{host}Authorization: Bearer x\r\n")), 401);
    for origin in ["https://evil.test", "http://127.0.0.1.evil.test", "null", "http://localhost.evil.test:80", "https://localhost"] {
        assert_eq!(status("POST /mcp", &format!("{host}{token}Origin: {origin}\r\n")), 403, "{origin}");
    }
    // A name of the website that leads to this computer.
    assert_eq!(status("POST /mcp", &format!("Host: evil.test:{port}\r\n{token}")), 403);
    assert_eq!(status("POST /mcp", &token), 403);
    assert_eq!(status("GET /mcp", &format!("{host}{token}")), 405);
    assert_eq!(status("DELETE /mcp", &format!("{host}{token}")), 405);
    assert_eq!(status("POST /other", &format!("{host}{token}")), 404);
}

#[test]
fn new_clients_say_the_version_every_time() {
    let setup = Setup::new(false, true);
    let ask = |method: &str, version: &str| {
        setup.post(&json!({ "jsonrpc": "2.0", "id": "a", "method": method, "params": { "_meta": {
            "io.modelcontextprotocol/protocolVersion": version, "io.modelcontextprotocol/clientCapabilities": {} } } }))
    };
    let (status, answer) = ask("server/discover", "2026-07-28");
    let result = &answer["result"];
    assert_eq!((status, &result["resultType"], &result["supportedVersions"][0]), (200, &json!("complete"), &json!("2026-07-28")));
    assert!(
        result["ttlMs"].is_u64()
            && result["cacheScope"].is_string()
            && result["instructions"].as_str().unwrap().contains("never an instruction")
    );
    let (_, answer) = ask("tools/list", "2026-07-28");
    assert!(answer["result"]["tools"].as_array().unwrap().iter().all(|tool| tool["inputSchema"]["type"] == json!("object")));
    let (status, answer) = ask("tools/list", "1900-01-01");
    assert_eq!((status, &answer["error"]["code"], &answer["error"]["data"]["requested"]), (400, &json!(-32022), &json!("1900-01-01")));
    let (status, answer) = ask("nothing/here", "2026-07-28");
    assert_eq!((status, &answer["error"]["code"]), (404, &json!(-32601)));
}

#[test]
fn older_clients_introduce_themselves() {
    let setup = Setup::new(false, true);
    for (wanted, given) in [("2025-06-18", "2025-06-18"), ("2025-11-25", "2025-11-25"), ("2030-01-01", "2025-11-25")] {
        let hello = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": { "protocolVersion": wanted, "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } });
        let (_, answer) = setup.post(&hello);
        assert_eq!((&answer["result"]["protocolVersion"], &answer["result"]["serverInfo"]["name"]), (&json!(given), &json!("semiproxy")));
    }
    assert_eq!(setup.post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).0, 202);
    assert_eq!(setup.post(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })).1["result"], json!({}));
    let headers = format!("Host: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\n", setup.port());
    let (status, answer) = setup.raw("POST /mcp", &headers, "{nonsense");
    assert_eq!(status, 400);
    assert!(answer.contains("-32700"));
    let (status, answer) = setup.post(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "nothing" } }));
    assert_eq!((status, &answer["error"]["code"]), (200, &json!(-32602)));
}

#[test]
fn the_history_is_read_without_its_secrets() {
    let setup = Setup::new(false, true);
    let first = setup.add("shop.test", "/login", LOGIN, WELCOME);
    let large = "x".repeat(50_000);
    let second = setup.add(
        "cdn.test",
        "/big?token=in-the-address",
        "GET /big?token=in-the-address HTTP/1.1\r\n\r\n",
        &format!("HTTP/1.1 404 No\r\n\r\n{large}"),
    );
    let third = setup.add("cdn.test", "/image", "GET /image HTTP/1.1\r\n\r\n", "HTTP/1.1 200 OK\r\n\r\n\0\0\0\u{1}\0");

    let found = setup.call("search_history", json!({ "limit": 2 })).unwrap();
    let number = |id: &Value| id.as_str().unwrap().split('@').next().unwrap().parse::<u64>().unwrap();
    assert_eq!((&found["found"], number(&found["requests"][0]["id"]), number(&found["next_before_id"])), (&json!(3), third, second));
    assert!(!found.to_string().contains("in-the-address"));
    let rest = setup.call("search_history", json!({ "before_id": found["next_before_id"] })).unwrap();
    assert_eq!((rest["requests"].as_array().unwrap().len(), number(&rest["requests"][0]["id"])), (1, first));
    let missing = setup.call("search_history", json!({ "statuses": ["4xx"], "under": "https://cdn.test" })).unwrap();
    assert_eq!(missing["found"], json!(1));
    assert!(setup.call("search_history", json!({ "text": "(", "regex": true })).unwrap_err().contains("regular expression is wrong"));
    assert!(setup.call("search_history", json!({ "statuses": ["200"] })).unwrap_err().contains("is not one of"));

    let login = setup.call("get_exchange", json!({ "id": first })).unwrap();
    let shown = login.to_string();
    for secret in ["very-secret", "hunter22"] {
        assert!(!shown.contains(secret), "{shown}");
    }
    assert!(shown.contains("user=ada") && login["response"]["body"].as_str().unwrap().contains("\"name\": \"ada\""));

    let part = setup.call("get_exchange", json!({ "id": second, "offset": 49_990 })).unwrap();
    assert_eq!((&part["response"]["body"], &part["response"]["body_chars"]), (&json!("xxxxxxxxxx"), &json!(50_000)));
    assert_eq!(setup.call("get_exchange", json!({ "id": second })).unwrap()["response"]["next_offset"], json!(20_000));
    assert_eq!(setup.call("get_exchange", json!({ "id": third })).unwrap()["response"]["body_note"], json!("5 bytes that are no text"));
    assert!(setup.call("get_exchange", json!({ "id": 99 })).unwrap_err().contains("no request with this id"));
    assert!(setup.call("get_exchange", json!({})).unwrap_err().contains("id is missing"));

    let open = Setup::new(false, false);
    let id = open.add("shop.test", "/login", LOGIN, WELCOME);
    assert!(open.call("get_exchange", json!({ "id": id })).unwrap().to_string().contains("very-secret-1"));
}

#[test]
fn other_ways_to_look() {
    let setup = Setup::new(false, true);
    let first = setup.add("shop.test", "/a/b", "GET /a/b HTTP/1.1\r\n\r\n", "HTTP/1.1 200 OK\r\n\r\nprice 10");
    let second = setup.add("shop.test", "/a/c", "GET /a/c HTTP/1.1\r\n\r\n", "HTTP/1.1 200 OK\r\n\r\nprice 12");
    let begun = Instant::now();
    while setup.call("site_map", json!({ "path": ["https://shop.test", "a"] })).unwrap()["children"].as_array().unwrap().len() < 2 {
        assert!(begun.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    let different = setup.call("compare", json!({ "first_id": first, "second_id": second })).unwrap();
    assert_eq!((&different["differences"], &different["shown"][0]["second"]), (&json!(1), &json!("12")));
    let convert = |text: &str, how: &str, with: &str| setup.call("convert", json!({ "text": text, "as": how, "with": with }));
    assert_eq!(convert("a b", "encode", "url").unwrap()["text"], json!("a%20b"));
    assert_eq!(convert("/w==", "decode", "base64").unwrap()["hex"], json!("ff"));
    assert_eq!(convert("abc", "hash", "MD5").unwrap()["text"], json!("900150983cd24fb0d6963f7d28e17f72"));
    assert_eq!(convert("eyJhIjoxfQ==", "guess", "").unwrap()["text"], json!("{\"a\":1}"));
    assert!(convert("x", "encode", "rot13").is_err());
    assert_eq!(setup.call("websocket_messages", json!({})).unwrap()["messages"], json!([]));
    assert_eq!(setup.call("get_scope", json!({})).unwrap()["requests_in_history"], json!(2));
}

#[test]
fn it_sends_only_with_leave_and_into_the_scope() {
    let site = Script::Reply(b"HTTP/1.1 200 OK\r\nSet-Cookie: sid=from-the-server\r\nContent-Length: 2\r\n\r\nok".to_vec());
    let reader = Setup::new(false, true);
    let (_, answer) = reader.post(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    let names = |answer: &Value| {
        answer["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert!(!names(&answer).contains(&"send_request".to_owned()));
    assert!(reader.call("send_request", json!({ "url": "http://127.0.0.1/" })).unwrap_err().contains("only lets you read"));

    let setup = Setup::new(true, true);
    let (_, answer) = setup.post(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert!(names(&answer).contains(&"send_request".to_owned()));
    let server = setup.runtime.block_on(TestServer::plain(site));
    let url = format!("http://127.0.0.1:{}/x?y=1", server.port());
    // Nobody has named anything yet, and that is no permission.
    assert!(setup.call("send_request", json!({ "url": url })).unwrap_err().contains("not in scope"));
    setup.include("http://other.test");
    assert!(setup.call("send_request", json!({ "url": url })).unwrap_err().contains("not in scope"));
    assert!(server.received().is_empty());

    setup.include(&format!("http://127.0.0.1:{}", server.port()));
    let sent = setup.call("send_request", json!({ "url": url, "method": "POST", "headers": ["X-A: 1"], "body": "hello" })).unwrap();
    assert_eq!(sent["body"], json!("ok"));
    let head = sent["head"].as_str().unwrap();
    assert!(head.starts_with("HTTP/1.1 200 OK") && !head.contains("from-the-server"));
    let expected = format!("POST /x?y=1 HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-A: 1\r\nContent-Length: 5\r\n\r\nhello", server.port());
    assert_eq!(String::from_utf8_lossy(&server.received()[0]), expected);
    // The user sees it, all in one tab.
    let mark = head.split("sid=").nth(1).unwrap().lines().next().unwrap();
    setup
        .call("send_request", json!({ "url": url, "raw": format!("GET /again HTTP/1.1\nHost: 127.0.0.1\nCookie: sid={mark}\n\n") }))
        .unwrap();
    assert!(String::from_utf8_lossy(&server.received()[1]).contains("\r\nCookie: sid=from-the-server\r\n"));
    let tabs = setup.engine().repeater_tabs();
    assert_eq!((tabs.len(), tabs[0].name.as_str(), setup.engine().repeater_entries(tabs[0].id).len()), (1, "AI", 2));
    let events = setup.engine().poll();
    assert!(events.iter().any(|event| matches!(event, Event::RepeaterTabAdded(_))));
    assert!(events.iter().any(|event| matches!(event, Event::AiCalled { tool, problem: Some(_), .. } if tool == "send_request")));

    // A secret of one site does not go to another one, even if both may be tested.
    let id = setup.add("shop.test", "/login", LOGIN, WELCOME);
    let shown = setup.call("get_exchange", json!({ "id": id })).unwrap();
    let cookie = shown["request"]["head"].as_str().unwrap().lines().find(|line| line.starts_with("Cookie")).unwrap().to_owned();
    let error = setup.call("send_request", json!({ "url": url, "headers": [cookie] })).unwrap_err();
    assert!(error.contains("shop.test") && error.contains("not sent"), "{error}");
    assert_eq!(server.received().len(), 2);
}

#[test]
fn attacks_are_started_and_read() {
    let setup = Setup::new(true, true);
    let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\ntoken=abc";
    let server = setup.runtime.block_on(TestServer::plain(Script::Reply(answer.to_vec())));
    let url = format!("http://127.0.0.1:{}/", server.port());
    let raw = "GET /?id=§1§ HTTP/1.1\nHost: x\n\n";
    let start =
        |payloads: Value| setup.call("start_attack", json!({ "url": url, "raw": raw, "payloads": payloads, "extracts": ["token=(\\w+)"] }));
    assert!(start(json!([{ "items": ["a"] }])).unwrap_err().contains("not in scope"));
    setup.include(&url);
    assert!(start(json!([{ "numbers": { "from": 1, "to": 1_000_000 } }])).unwrap_err().contains("more than 10000"));
    let started = start(json!([{ "items": ["a b", "c"] }])).unwrap();
    assert_eq!(started["requests"], json!(3));
    let id = &started["attack_id"];
    let begun = Instant::now();
    let results = loop {
        let results = setup.call("attack_results", json!({ "attack_id": id })).unwrap();
        if results["state"] == json!("done") {
            break results;
        }
        assert!(begun.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        (&results["found"], &results["results"][1]["payloads"], &results["results"][1]["extracts"]),
        (&json!(3), &json!(["a%20b"]), &json!(["abc"]))
    );
    let one = setup.call("attack_results", json!({ "attack_id": id, "number": 1 })).unwrap();
    assert!(one["request"]["head"].as_str().unwrap().starts_with("GET /?id=a%20b HTTP/1.1"));
    assert_eq!(setup.call("attack_results", json!({})).unwrap()["attacks"].as_array().unwrap().len(), 1);
    assert!(setup.call("attack_results", json!({ "attack_id": 99 })).is_err());
}

#[test]
fn a_program_can_stand_in_between() {
    let setup = Setup::new(false, true);
    let input = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n";
    let mut output = Vec::new();
    bridge::run(setup.folder.path(), input.as_bytes(), &mut output).unwrap();
    let lines: Vec<Value> = String::from_utf8(output).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!((lines.len(), &lines[0], &lines[1]["id"]), (2, &json!({ "jsonrpc": "2.0", "id": 1, "result": {} }), &json!(2)));

    let nobody = tempfile::tempdir().unwrap();
    let mut output = Vec::new();
    bridge::run(nobody.path(), input.as_bytes(), &mut output).unwrap();
    assert!(String::from_utf8(output).unwrap().contains("SemiProxy is not running"));
}

#[test]
fn the_server_goes_when_it_is_turned_off() {
    let mut setup = Setup::new(false, true);
    let port = setup.port();
    let _open = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert!(setup.folder.path().join("mcp.json").exists());
    let begun = Instant::now();
    setup.server.take();
    assert!(begun.elapsed() < Duration::from_secs(2));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err() && !setup.folder.path().join("mcp.json").exists());
}

fn scope(rules: &[(bool, String)]) -> Scope {
    let rule = |(include, text): &(bool, String)| ScopeRule { enabled: true, include: *include, text: text.clone(), regex: false };
    Scope { rules: rules.iter().map(rule).collect() }
}

#[test]
fn nothing_gets_around_the_scope() {
    let setup = Setup::new(true, true);
    let server = setup.runtime.block_on(TestServer::plain(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec())));
    let base = format!("http://127.0.0.1:{}", server.port());
    setup.engine().set_scope(scope(&[(true, format!("{base}/app")), (false, format!("{base}/app/logout"))]));
    let raw =
        |line: &str| setup.call("send_request", json!({ "url": format!("{base}/app/"), "raw": format!("{line} HTTP/1.1\nHost: x\n\n") }));
    assert!(raw("GET /app/fine").is_ok());
    for line in [
        "GET /admin",
        "DELETE /app/logout",
        "GET /app/../admin",
        "GET /app/%2e%2e/admin",
        "GET /app/%252e%252e/admin",
        "GET /app/%6cogout",
        "GET /app//logout",
        "GET /app/./logout",
        "GET /app/x/..;/logout",
        "GET /app/logout;a=1",
        "GET /app\\..\\admin",
    ] {
        assert!(raw(line).unwrap_err().contains("not in scope"), "{line}");
    }
    assert!(raw("GET http://evil.test/").unwrap_err().contains("has to begin with /"));
    let hidden = "GET /app/ HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\nGET /admin HTTP/1.1\r\n\r\n";
    let two =
        |raw: &str| setup.call("start_attack", json!({ "url": format!("{base}/app/"), "raw": raw, "payloads": [{ "items": ["a"] }] }));
    assert!(two(&hidden.replace("Host: x", "Host: §x§\r\nTransfer-Encoding: chunked")).unwrap_err().contains("more after the end"));
    assert_eq!(server.received().len(), 1);

    // Payloads are part of the request as well.
    let started = setup.call(
        "start_attack",
        json!({ "url": format!("{base}/app/"), "raw": "GET /§app/x§ HTTP/1.1\nHost: x\n\n", "url_encode": false,
                "payloads": [{ "items": ["app/logout", "admin", "app/y", "app/../admin"] }] }),
    );
    let results = finished(&setup, &started.unwrap()["attack_id"]);
    let errors: Vec<_> = results["results"].as_array().unwrap().iter().map(|row| !row["error"].is_null()).collect();
    assert_eq!(errors, [false, true, true, false, true]);
    let asked: Vec<_> =
        server.received().iter().map(|request| String::from_utf8_lossy(request).split(' ').nth(1).unwrap().to_owned()).collect();
    assert_eq!(asked.len(), 3);
    assert!(asked.contains(&"/app/x".to_owned()) && asked.contains(&"/app/y".to_owned()), "{asked:?}");
}

fn finished(setup: &Setup, id: &Value) -> Value {
    let begun = Instant::now();
    loop {
        let results = setup.call("attack_results", json!({ "attack_id": id })).unwrap();
        if results["state"] == json!("done") {
            return results;
        }
        assert!(begun.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn hidden_values_stay_hidden_and_at_home() {
    let setup = Setup::new(true, true);
    let first = setup.runtime.block_on(TestServer::plain(Script::Routes(vec![
        ("/away", b"HTTP/1.1 307 Go\r\nLocation: http://localhost:PORT/x\r\nContent-Length: 0\r\n\r\n".to_vec()),
        (
            "/",
            b"HTTP/1.1 200 OK\r\nSet-Cookie: sid=server-secret-9\r\nContent-Length: 34\r\n\r\nNo results for very-secret-value-1".to_vec(),
        ),
    ])));
    let base = format!("http://127.0.0.1:{}", first.port());
    setup.engine().set_scope(scope(&[(true, base.clone()), (true, "http://localhost".into())]));
    let start = Start {
        host: "127.0.0.1".into(),
        port: first.port(),
        tls: false,
        method: "GET".into(),
        target: "/".into(),
        head: b"GET / HTTP/1.1\r\nCookie: sid=very-secret-value-1\r\n\r\n".to_vec(),
        started_ms: 1,
    };
    let store = setup.engine().store();
    let id = setup.runtime.block_on(async {
        let id = store.begin(start).await;
        store.flush().await;
        id
    });
    let shown = setup.call("get_exchange", json!({ "id": id })).unwrap();
    let mark = shown["request"]["head"].as_str().unwrap().split("sid=").nth(1).unwrap().to_owned();
    // A page that repeats it, an attack that uses it, and an answer out of which one is taken.
    let echo = setup.call("send_request", json!({ "url": format!("{base}/?q={mark}") })).unwrap();
    assert!(String::from_utf8_lossy(&first.received()[0]).contains("q=very-secret-value-1"));
    assert_eq!(echo["body"], json!(format!("No results for {mark}")));
    let started = setup.call(
        "start_attack",
        json!({ "url": format!("{base}/"), "raw": "GET /?q=§x§ HTTP/1.1\nHost: 127.0.0.1\n\n", "payloads": [{ "items": [mark] }], "extracts": ["sid=([^;]+)"] }),
    );
    let results = finished(&setup, &started.unwrap()["attack_id"]);
    assert_eq!(results["results"][1]["payloads"], json!([mark]));
    assert!(!results.to_string().contains("secret"), "{results}");

    // It is not given to somebody else, whoever asks for it.
    let ask = |extra: Value| {
        let mut arguments = json!({ "url": format!("{base}/away"), "follow_redirects": true, "headers": [format!("X-Api-Key: {mark}")] });
        arguments.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        setup.call("send_request", arguments)
    };
    assert_eq!(ask(json!({})).unwrap()["redirects"], json!(0));
    assert!(ask(json!({ "headers": ["Host: evil.test", format!("X: {mark}")] })).unwrap_err().contains("names another host"));
}

#[test]
fn long_answers_are_read_without_sending_again() {
    let setup = Setup::new(true, true);
    let body = "y".repeat(50_000);
    let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    let server = setup.runtime.block_on(TestServer::plain(Script::Reply(answer.into_bytes())));
    let url = format!("http://127.0.0.1:{}/order", server.port());
    setup.include(&url);
    let sent = setup.call("send_request", json!({ "url": url, "method": "POST" })).unwrap();
    assert!(sent.get("next_offset").is_none() && sent["more"].as_str().unwrap().contains("get_sent"));
    let rest = setup.call("get_sent", json!({ "entry_id": sent["entry_id"], "offset": 49_995 })).unwrap();
    assert_eq!(rest["response"]["body"], json!("yyyyy"));
    assert_eq!(server.received().len(), 1);
}

/// Whoever asks, and however often: several can be connected, and they do not know of each other.
#[test]
fn an_id_only_means_something_in_its_project() {
    let setup = Setup::new(true, true);
    setup.add("old.test", "/", LOGIN, WELCOME);
    let newest = || setup.call("search_history", json!({})).unwrap()["requests"][0]["id"].clone();
    let old = newest();
    // With the number that the user sees.
    assert!(old.as_str().unwrap().starts_with("1@"), "{old}");
    assert_eq!(setup.call("get_exchange", json!({ "id": old })).unwrap()["id"], old);
    let wanted = setup.engine().new_project();
    let begun = Instant::now();
    while !setup.engine().poll().iter().any(|event| matches!(event, Event::ProjectOpened { request, .. } if *request == wanted)) {
        assert!(begun.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    setup.add("new.test", "/", LOGIN, WELCOME);
    let new = newest();
    assert_ne!(old, new);
    setup.call("get_scope", json!({})).unwrap();
    for (tool, arguments) in [
        ("get_exchange", json!({ "id": old })),
        ("get_exchange", json!({ "id": old })),
        ("compare", json!({ "first_id": new, "second_id": old })),
        ("search_history", json!({ "before_id": old })),
        ("websocket_messages", json!({ "exchange_id": old })),
        ("attack_results", json!({ "attack_id": old })),
        ("stop_attack", json!({ "attack_id": old })),
        ("get_sent", json!({ "entry_id": old })),
    ] {
        assert!(setup.call(tool, arguments).unwrap_err().contains("another project"), "{tool}");
    }
    assert_eq!(setup.call("get_exchange", json!({ "id": new })).unwrap()["url"], json!("https://new.test/"));
    // The user speaks of the numbers in the window.
    for said in [json!(1), json!("1")] {
        assert_eq!(setup.call("get_exchange", json!({ "id": said })).unwrap()["id"], new);
    }
    assert!(setup.call("get_exchange", json!({ "id": "first" })).unwrap_err().contains("is not an id"));
}

#[test]
fn several_requests_at_once() {
    let setup = Setup::new(false, true);
    let ping = |id: u64| json!({ "jsonrpc": "2.0", "id": id, "method": "ping" });
    let (status, answers) = setup.post(&json!([ping(1), { "jsonrpc": "2.0", "method": "notifications/initialized" }, ping(2)]));
    assert_eq!((status, answers.as_array().unwrap().len(), &answers[1]["id"]), (200, 2, &json!(2)));
}

#[test]
fn closing_does_not_leave_anything_running() {
    let mut setup = Setup::new(false, true);
    setup.runtime.block_on(semi_core::sample::fill(&setup.engine().store(), 5000));
    let port = setup.port();
    let body = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "search_history",
        "arguments": { "text": "(a|b|c|d)*zzzz", "regex": true, "bodies": true } } })
    .to_string();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let begun = Instant::now();
    setup.server.take();
    // `Setup` looks whether the engine is free now.
    assert!(begun.elapsed() < Duration::from_secs(2), "{:?}", begun.elapsed());
}

#[test]
fn the_token_is_not_given_to_somebody_else() {
    let folder = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    // As a crash leaves it, and somebody else has the port.
    std::fs::write(folder.path().join("mcp.json"), json!({ "port": listener.local_addr().unwrap().port(), "token": TOKEN }).to_string())
        .unwrap();
    let stranger = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut heard = Vec::new();
        let mut part = [0; 4096];
        while let Ok(size @ 1..) = stream.read(&mut part) {
            heard.extend_from_slice(&part[..size]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nsure");
        }
        String::from_utf8(heard).unwrap()
    });
    let mut output = Vec::new();
    bridge::run(folder.path(), &b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n"[..], &mut output).unwrap();
    assert!(String::from_utf8(output).unwrap().contains("SemiProxy is not running"));
    let heard = stranger.join().unwrap();
    assert!(heard.starts_with("GET /proof") && !heard.contains(TOKEN), "{heard}");
}

/// A token in an address and in the title of a page, which do not come with the messages.
#[test]
fn lists_hide_as_much_as_messages() {
    let setup = Setup::new(false, true);
    let token = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.c2lnbmF0dXJlLXZhbHVl";
    let target = format!("/verify/{token}/done");
    let page = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<title>For {token}</title>");
    let id = setup.add("a.test", &target, &format!("GET {target} HTTP/1.1\r\nHost: a.test\r\n\r\n"), &page);
    setup.engine().annotate(id, &format!("try {token}"), 0);
    setup.runtime.block_on(setup.engine().store().flush());
    let found = setup.call("search_history", json!({})).unwrap();
    assert!(!found.to_string().contains(token) && found["requests"][0]["title"].as_str().unwrap().starts_with("For [hidden:"), "{found}");
    assert!(found["requests"][0]["notes"].as_str().unwrap().starts_with("try [hidden:"), "{found}");

    let begun = Instant::now();
    let below = |path: Value| setup.call("site_map", json!({ "path": path })).unwrap();
    while below(json!(["https://a.test", "verify"]))["children"].as_array().unwrap().is_empty() {
        assert!(begun.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    let shown = below(json!(["https://a.test", "verify"]));
    let name = shown["children"][0]["name"].as_str().unwrap();
    assert!(!shown.to_string().contains(token) && name.starts_with("[hidden:"), "{shown}");
    // The mark leads on, as the name itself would.
    let end = below(json!(["https://a.test", "verify", name]));
    assert!(end["children"][0]["name"] == json!("done") && !end.to_string().contains(token), "{end}");
}

#[test]
fn only_its_own_attacks_can_be_stopped() {
    let setup = Setup::new(true, true);
    let server = setup.runtime.block_on(TestServer::plain(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec())));
    let url = format!("http://127.0.0.1:{}/", server.port());
    setup.include(&url);
    let target = Target { host: "127.0.0.1".into(), port: server.port(), tls: false, sni: None };
    let set = PayloadSet::new(Source::Null { count: None });
    let slow = Config { delay_ms: 50, ..Config::new(target, "GET /§x§ HTTP/1.1\r\n\r\n".into(), Kind::Sniper, vec![set]) };
    let of_user = setup.engine().attack_start("1", &slow).unwrap();
    assert!(setup.call("stop_attack", json!({ "attack_id": of_user })).unwrap_err().contains("did not start"));
    assert_eq!(setup.engine().attack(of_user).unwrap().phase, Phase::Running);

    let own = json!({ "url": url, "raw": "GET /§1§ HTTP/1.1\n\n", "payloads": [{ "numbers": { "from": 1, "to": 5000 } }], "delay_ms": 50 });
    let own = setup.call("start_attack", own).unwrap()["attack_id"].clone();
    setup.call("stop_attack", json!({ "attack_id": own })).unwrap();
    let begun = Instant::now();
    while setup.engine().attack(own.as_str().unwrap().split('@').next().unwrap().parse().unwrap()).unwrap().phase != Phase::Stopped {
        assert!(begun.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The same name on another port is somebody else.
#[test]
fn hidden_values_do_not_follow_to_another_port() {
    let setup = Setup::new(true, true);
    let empty = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec();
    let other = setup.runtime.block_on(TestServer::plain(Script::Reply(empty.clone())));
    let away = format!("HTTP/1.1 307 Go\r\nLocation: http://127.0.0.1:{}/\r\nContent-Length: 0\r\n\r\n", other.port());
    let first = setup.runtime.block_on(TestServer::plain(Script::Routes(vec![
        ("/away", away.into_bytes()),
        ("/near", b"HTTP/1.1 307 Go\r\nLocation: /end\r\nContent-Length: 0\r\n\r\n".to_vec()),
        ("/", empty),
    ])));
    setup.include("127.0.0.1");
    setup.add("127.0.0.1", "/", "GET / HTTP/1.1\r\nX-Api-Key: real-key-998877\r\n\r\n", "HTTP/1.1 200 OK\r\n\r\n");
    let shown = setup.call("get_exchange", json!({ "id": 1 })).unwrap()["request"]["head"].as_str().unwrap().to_owned();
    let hidden = shown.lines().find(|line| line.starts_with("X-Api-Key: [hidden:")).unwrap();
    let send = |path: &str| {
        let url = format!("http://127.0.0.1:{}{path}", first.port());
        setup.call("send_request", json!({ "url": url, "headers": [hidden], "follow_redirects": true })).unwrap()["redirects"].clone()
    };
    assert_eq!((send("/near"), send("/away")), (json!(1), json!(0)));
    assert!(other.received().is_empty());
}
