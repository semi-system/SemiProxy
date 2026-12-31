use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use semi_core::engine::{Engine, Event};
use semi_core::intruder::attack::Kind;
use semi_core::intruder::payloads::{PayloadSet, Source};
use semi_core::intruder::runner::{AttackInfo, Config, Match, Phase, ResultColumn, ResultRow};
use semi_core::sender::Target;
use semi_core::store::Side;
use semi_testserver::{Script, TestServer};
use tokio::runtime::Runtime;

struct Setup {
    engine: Engine,
    runtime: Runtime,
    folder: tempfile::TempDir,
}

fn setup() -> Setup {
    let folder = tempfile::tempdir().unwrap();
    let engine = Engine::start(folder.path(), Arc::new(|| {})).unwrap();
    Setup { engine, runtime: Runtime::new().unwrap(), folder }
}

fn config(port: u16, request: &str, items: &[&str]) -> Config {
    let target = Target { host: "127.0.0.1".into(), port, tls: false, sni: None };
    let source = Source::List { items: items.iter().map(|item| (*item).to_owned()).collect() };
    Config { retry_wait_ms: 10, ..Config::new(target, request.as_bytes().to_vec(), Kind::Sniper, vec![PayloadSet::new(source)]) }
}

impl Setup {
    fn start(&self, config: &Config) -> u64 {
        self.engine.attack_start("test", config).unwrap()
    }

    fn info(&self, id: u64) -> AttackInfo {
        self.engine.attack(id).unwrap()
    }

    fn wait(&self, id: u64, fine: impl Fn(&AttackInfo) -> bool) -> AttackInfo {
        let begun = Instant::now();
        loop {
            let info = self.info(id);
            if fine(&info) {
                return info;
            }
            assert!(begun.elapsed() < Duration::from_secs(20), "{info:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// All results once it has ended.
    fn results(&self, id: u64) -> Vec<ResultRow> {
        let info = self.wait(id, |info| info.phase != Phase::Running && info.phase != Phase::Paused);
        self.wait_for_view(id, info.sent);
        self.engine.attack_page(id, 0, 100_000)
    }

    fn wait_for_view(&self, id: u64, count: u64) {
        let begun = Instant::now();
        while self.engine.attack_count(id) != count {
            assert!(begun.elapsed() < Duration::from_secs(10), "{} and not {count}", self.engine.attack_count(id));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Deletes it, and waits until so many are left.
    fn delete(&self, id: u64, left: usize) {
        self.engine.attack_delete(id);
        let begun = Instant::now();
        while self.engine.attacks().len() != left {
            assert!(begun.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn server(&self, script: Script) -> TestServer {
        self.runtime.block_on(TestServer::plain(script))
    }
}

fn routes() -> Script {
    let json = "{\"error\":\"no user bob\"}";
    Script::Routes(vec![
        ("/admin", b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\n\r\n<b>Welcome!</b>".to_vec()),
        ("/bob", format!("HTTP/1.1 403 No\r\nContent-Length: {}\r\n\r\n{json}", json.len()).into_bytes()),
        ("/", b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()),
    ])
}

#[test]
fn every_payload_has_its_result() {
    let setup = setup();
    let server = setup.server(routes());
    let mut config = config(server.port(), "GET /§x§ HTTP/1.1\r\nHost: h\r\n\r\n", &["admin", "bob", "carol"]);
    config.matches = vec![Match { text: "welcome!".into(), regex: false }, Match { text: "^\\{".into(), regex: true }];
    config.extracts = vec!["no user (\\w+)".into(), "<b>.*</b>".into()];
    let id = setup.start(&config);
    let results = setup.results(id);
    assert_eq!(results.iter().map(|row| row.number).collect::<Vec<_>>(), [0, 1, 2, 3]);
    assert_eq!(results.iter().map(|row| row.status).collect::<Vec<_>>(), [Some(404), Some(200), Some(403), Some(404)]);
    assert_eq!((results[1].payloads.as_slice(), results[1].position, results[1].length), (&["admin".to_owned()][..], Some(0), 15));
    assert!(results[0].payloads.is_empty() && results.iter().all(|row| row.error.is_none()));
    assert_eq!((results[1].matches.as_slice(), results[2].matches.as_slice()), (&[true, false][..], &[false, true][..]));
    assert_eq!((results[1].extracts[1].as_str(), results[2].extracts[0].as_str()), ("<b>Welcome!</b>", "bob"));

    let info = setup.info(id);
    assert_eq!((info.phase, info.sent, info.failed, info.total), (Phase::Done, 4, 0, Some(4)));
    let request = setup.engine.load_result(id, 1, Side::Request);
    let view = loop {
        let found = setup.engine.poll().into_iter().find_map(|event| match event {
            Event::MessageReady { request: number, view, .. } if number == request => Some(view),
            _ => None,
        });
        if let Some(view) = found {
            break view;
        }
    };
    assert_eq!(view.head, b"GET /admin HTTP/1.1\r\nHost: h\r\n\r\n");
}

#[test]
fn results_can_be_sorted_and_searched() {
    let setup = setup();
    let server = setup.server(routes());
    let id = setup.start(&config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &["carol", "bob", "admin"]));
    setup.results(id);
    let check = |column, descending, text: &str, wanted: &[u64]| {
        setup.engine.attack_view(id, column, descending, text);
        let shown = || setup.engine.attack_page(id, 0, 10).iter().map(|row| row.number).collect::<Vec<_>>();
        let begun = Instant::now();
        // It is made anew in the background.
        while shown() != wanted {
            assert!(begun.elapsed() < Duration::from_secs(5), "{column:?}: {:?} and not {wanted:?}", shown());
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    check(ResultColumn::Status, false, "", &[3, 2, 0, 1]);
    check(ResultColumn::Length, true, "", &[2, 3, 0, 1]);
    check(ResultColumn::Payload(0), false, "", &[0, 3, 2, 1]);
    check(ResultColumn::Number, true, "", &[3, 2, 1, 0]);
    check(ResultColumn::Number, false, "BO", &[2]);
    check(ResultColumn::Number, false, "404", &[0, 1]);
}

#[test]
fn connections_are_kept_and_no_more_than_allowed() {
    let setup = setup();
    let server = setup.server(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()));
    let items: Vec<String> = (0..500).map(|n| n.to_string()).collect();
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let id = setup.start(&Config { connections: 4, ..config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &items) });
    assert_eq!(setup.results(id).len(), 501);
    assert_eq!(server.received().len(), 4);
}

#[test]
fn a_failure_is_tried_again_and_then_told() {
    let setup = setup();
    // It closes the first three connections without a word.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let tries = Arc::new(AtomicUsize::new(0));
    let count = tries.clone();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.read(&mut [0; 1000]);
            if count.fetch_add(1, Ordering::SeqCst) >= 3 {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        }
    });
    let one = Config { connections: 1, retries: 1, ..config(port, "GET /§x§ HTTP/1.1\r\n\r\n", &["a", "b"]) };
    let results = setup.results(setup.start(&one));
    // The first request failed twice, the second once.
    assert!(results[0].error.as_ref().unwrap().contains("without an answer"), "{results:?}");
    assert_eq!((results[1].status, results[2].status), (Some(200), Some(200)));
    assert_eq!(tries.load(Ordering::SeqCst), 5);
}

#[test]
fn it_waits_between_requests() {
    let setup = setup();
    let server = setup.server(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()));
    let slow = Config { delay_ms: 50, ..config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &["1", "2", "3", "4", "5"]) };
    let begun = Instant::now();
    assert_eq!(setup.results(setup.start(&slow)).len(), 6);
    assert!(begun.elapsed() >= Duration::from_millis(250), "{:?}", begun.elapsed());
}

#[test]
fn it_can_be_paused_and_stopped() {
    let setup = setup();
    let server = setup.server(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()));
    let mut endless = config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &[]);
    endless.sets = vec![PayloadSet::new(Source::Null { count: None })];
    endless.connections = 2;
    let id = setup.start(&endless);
    setup.wait(id, |info| info.sent > 20);
    setup.engine.attack_set_phase(id, Phase::Paused);
    std::thread::sleep(Duration::from_millis(100));
    let paused = setup.info(id);
    assert_eq!((paused.phase, paused.total), (Phase::Paused, None));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(setup.info(id).sent, paused.sent);
    setup.engine.attack_set_phase(id, Phase::Running);
    setup.wait(id, |info| info.sent > paused.sent + 20);
    setup.engine.attack_set_phase(id, Phase::Stopped);
    let results = setup.results(id);
    assert_eq!((setup.info(id).phase, results.len() as u64), (Phase::Stopped, setup.info(id).sent));
}

#[test]
fn stopping_does_not_wait_for_slow_servers() {
    let setup = setup();
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let id = setup.start(&config(silent.local_addr().unwrap().port(), "GET /§x§ HTTP/1.1\r\n\r\n", &["1"]));
    std::thread::sleep(Duration::from_millis(50));
    let begun = Instant::now();
    setup.engine.attack_set_phase(id, Phase::Stopped);
    setup.wait(id, |info| info.phase == Phase::Stopped);
    assert!(begun.elapsed() < Duration::from_secs(1));
}

#[test]
fn results_stay_in_the_project() {
    let setup = setup();
    let server = setup.server(routes());
    let path = setup.folder.path().join("one.semi");
    let wait = |request| {
        let begun = Instant::now();
        while !setup.engine.poll().iter().any(|event| matches!(event, Event::ProjectOpened { request: number, .. } if *number == request)) {
            assert!(begun.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(setup.engine.save_as(&path));
    let done = setup.start(&config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &["admin"]));
    setup.results(done);
    let mut endless = config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &[]);
    endless.sets = vec![PayloadSet::new(Source::Null { count: None })];
    let running = setup.start(&endless);
    setup.wait(running, |info| info.sent > 5);
    wait(setup.engine.new_project());
    assert!(setup.engine.attacks().is_empty());

    wait(setup.engine.open_project(&path));
    let attacks = setup.engine.attacks();
    assert_eq!(attacks.iter().map(|info| (info.id, info.phase)).collect::<Vec<_>>(), [(done, Phase::Done), (running, Phase::Stopped)]);
    assert_eq!((attacks[0].sent, attacks[0].name.as_str()), (2, "test"));
    setup.engine.attack_open(done).unwrap();
    setup.wait_for_view(done, 2);
    assert_eq!(setup.engine.attack_page(done, 1, 1)[0].status, Some(200));
    setup.delete(done, 1);
}

#[test]
fn what_cannot_start_says_why() {
    let setup = setup();
    let error = setup.engine.attack_start("x", &config(1, "GET / HTTP/1.1\r\n\r\n", &["1"])).unwrap_err();
    assert!(error.contains('§'), "{error}");
    let mut bad = config(1, "GET /§x§ HTTP/1.1\r\n\r\n", &["1"]);
    bad.extracts = vec!["(".into()];
    assert!(setup.engine.attack_start("x", &bad).unwrap_err().contains("unclosed"));
    assert!(setup.engine.attacks().is_empty());
}

#[test]
fn a_config_survives_as_text() {
    let mut config = config(80, "GET /§\u{0}§ HTTP/1.1\r\n\r\n", &["é"]);
    config.request.push(0xff);
    config.matches = vec![Match { text: "a".into(), regex: true }];
    let text = config.to_json();
    assert_eq!(Config::from_json(&text).unwrap(), config);
    assert!(Config::from_json("{}").is_err());
}

#[test]
fn tabs_are_kept_in_the_project() {
    let setup = setup();
    let first = config(80, "GET /§a§ HTTP/1.1\r\n\r\n", &["1"]);
    let one = setup.engine.intruder_add(None, &first).unwrap();
    let two = setup.engine.intruder_add(Some("login"), &first).unwrap();
    let changed = config(81, "GET /§b§ HTTP/1.1\r\n\r\n", &["2"]);
    setup.engine.intruder_save(one, "renamed", &changed).unwrap();
    setup.runtime.block_on(setup.engine.store().flush()); // Nobody waits for it otherwise.
    let tabs = setup.engine.intruder_tabs();
    assert_eq!(tabs.iter().map(|tab| tab.name.as_str()).collect::<Vec<_>>(), ["renamed", "login"]);
    assert_eq!(tabs[0].config, changed);
    setup.engine.intruder_close(two).unwrap();
    assert_eq!(setup.engine.intruder_tabs().len(), 1);
}

#[test]
fn deleting_a_running_attack_leaves_nothing_behind() {
    let setup = setup();
    let server = setup.server(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()));
    let mut endless = config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &[]);
    endless.sets = vec![PayloadSet::new(Source::Null { count: None })];
    let first = setup.start(&endless);
    setup.wait(first, |info| info.sent > 20);
    setup.delete(first, 0);
    let second = setup.start(&config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &["a", "b"]));
    assert_eq!((setup.results(second).len(), setup.info(second).problem), (3, None));
    let orphans = setup.engine.store().read(|connection| {
        Ok(connection
            .query_row("SELECT count(*) FROM attack_result WHERE attack <> ?1", [second.cast_signed()], |row| row.get::<_, i64>(0))?)
    });
    assert_eq!(orphans.unwrap(), 0);
}

#[test]
fn bodies_are_cut_at_the_limit_of_the_settings() {
    let setup = setup();
    setup.engine.set_body_limit(4);
    let server = setup.server(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789".to_vec()));
    let id = setup.start(&config(server.port(), "GET /§x§ HTTP/1.1\r\n\r\n", &["a"]));
    setup.results(id);
    let kept = setup.engine.attack_message(id, 1, Side::Response).unwrap().unwrap();
    assert_eq!(kept.body, b"0123");
}

/// Answers the first request of every connection and says nothing to the others. Tells what it was asked for.
fn tired(answer: &'static str) -> (u16, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let all = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, all) = (stream.unwrap(), all.clone());
            std::thread::spawn(move || {
                let mut first = true;
                let mut part = [0; 4096];
                while let Ok(size @ 1..) = stream.read(&mut part) {
                    all.lock().unwrap().push(String::from_utf8_lossy(&part[..size]).split(' ').nth(1).unwrap().to_owned());
                    if std::mem::take(&mut first) {
                        stream.write_all(answer.as_bytes()).unwrap();
                    }
                }
            });
        }
    });
    (port, asked)
}

#[test]
fn a_request_without_an_answer_is_not_sent_again() {
    let setup = setup();
    let (port, asked) = tired("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let config = Config { connections: 1, retries: 0, timeout_s: 1, ..config(port, "GET /§x§ HTTP/1.1\r\n\r\n", &["1"]) };
    let id = setup.start(&config);
    let results = setup.results(id);
    assert!(results[1].error.as_ref().unwrap().contains("No answer within 1 seconds"), "{:?}", results[1]);
    assert!(results[1].duration_ms < 1500);
    assert_eq!(*asked.lock().unwrap(), ["/x", "/1"]);
}

#[test]
fn every_payload_gets_its_own_answer() {
    let setup = setup();
    // It takes the end of the request for another one.
    let server = setup.server(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()));
    let request = "POST /§x§ HTTP/1.1\r\nContent-Length: 40\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /smuggled HTTP/1.1\r\n\r\n";
    let config = Config { connections: 1, update_length: false, ..config(server.port(), request, &["1", "2", "3"]) };
    let id = setup.start(&config);
    setup.results(id);
    assert_eq!(server.received().len(), 4, "every one on a connection of its own");
}

#[test]
fn every_column_has_its_own_order() {
    let setup = setup();
    let server = setup.server(Script::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()));
    let mut both = config(server.port(), "GET /§x§/§y§ HTTP/1.1\r\n\r\n", &["a", "b", "c"]);
    both.kind = Kind::Pitchfork;
    both.sets.push(PayloadSet::new(Source::List { items: ["3", "1", "2"].map(str::to_owned).to_vec() }));
    let id = setup.start(&both);
    setup.results(id);
    let order =
        |column| -> Vec<u64> { setup.engine.attack_rows(id, column, false, "", 0, 10).unwrap().1.iter().map(|row| row.number).collect() };
    assert_eq!(order(ResultColumn::Payload(0)), [0, 1, 2, 3]);
    assert_eq!(order(ResultColumn::Payload(1)), [0, 2, 3, 1]);
    assert_eq!(order(ResultColumn::Matches(5)), [0, 1, 2, 3]);
    assert_eq!(order(ResultColumn::FirstByte).len(), 4);
}

#[test]
fn no_more_texts_are_looked_for_than_can_be_told_apart() {
    let one = |text: &str| Match { text: text.into(), regex: false };
    let mut config = config(1, "GET /§x§ HTTP/1.1\r\n\r\n", &["a"]);
    config.matches = (0..64).map(|at| one(&at.to_string())).collect();
    assert!(config.check().is_ok());
    config.matches.push(one("last"));
    assert!(config.check().unwrap_err().contains("At most 64"));
}

#[test]
fn counting_failures_does_not_read_every_result() {
    let setup = setup();
    let plan: String = setup
        .engine
        .store()
        .read(|database| {
            let sql = "EXPLAIN QUERY PLAN SELECT count(*) FROM attack_result WHERE attack = 1 AND status IS NULL AND error IS NOT NULL";
            Ok(database.query_row(sql, [], |row| row.get(3))?)
        })
        .unwrap();
    assert!(plan.contains("attack_failures"), "{plan}");
}
