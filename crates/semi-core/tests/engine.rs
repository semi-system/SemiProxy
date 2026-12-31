use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use semi_core::compare::Unit;
use semi_core::engine::{Engine, Event, Table};
use semi_core::filter::{Column, Filter, Sort, status};
use semi_core::proxy::intercept::{InterceptConfig, Verdict};
use semi_core::replace::{Part, ReplaceRule, Rules};
use semi_core::sample;
use semi_core::scope::{Scope, ScopeRule};
use semi_core::sender::{Redirects, SendOptions, Target};
use semi_core::store::{Finish, Side, Start, State, Store, Version};
use semi_core::websocket::{FrameKind, WsFilter};
use tokio::runtime::Runtime;

struct Setup {
    engine: Engine,
    runtime: Runtime,
    wakes: Arc<AtomicUsize>,
    folder: tempfile::TempDir,
    waiting: RefCell<VecDeque<Event>>,
    /// How many rows the view had the last time.
    count: Cell<Option<u64>>,
}

fn setup() -> Setup {
    let folder = tempfile::tempdir().unwrap();
    let wakes = Arc::new(AtomicUsize::new(0));
    let count = wakes.clone();
    let engine = Engine::start(
        folder.path(),
        Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .unwrap();
    Setup { engine, runtime: Runtime::new().unwrap(), wakes, folder, waiting: RefCell::default(), count: Cell::default() }
}

impl Setup {
    fn poll(&self) {
        for event in self.engine.poll() {
            if let Event::ViewChanged { table: Table::History, count } = event {
                self.count.set(Some(count));
            }
            self.waiting.borrow_mut().push_back(event);
        }
    }

    /// The first event that is accepted. Those that come after it are kept.
    fn wait<T>(&self, mut accept: impl FnMut(Event) -> Option<T>) -> T {
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(10) {
            self.poll();
            while let Some(event) = self.waiting.borrow_mut().pop_front() {
                if let Some(found) = accept(event) {
                    return found;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("it did not happen");
    }

    fn wait_for_count(&self, wanted: u64) {
        let begun = Instant::now();
        while self.count.get() != Some(wanted) {
            assert!(begun.elapsed() < Duration::from_secs(10), "{:?} and not {wanted}", self.count.get());
            std::thread::sleep(Duration::from_millis(5));
            self.poll();
        }
    }

    fn listen(&self, addresses: &[SocketAddr]) -> Vec<Result<SocketAddr, String>> {
        self.engine.listen(addresses.to_vec());
        self.wait(|event| match event {
            Event::Listening(results) => Some(results.into_iter().map(|result| result.bound).collect()),
            _ => None,
        })
    }

    fn fill(&self, rows: usize) {
        self.runtime.block_on(sample::fill(&self.engine.store(), rows));
    }
}

fn any() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

/// A server that answers once, and what came back through the proxy.
fn visit(proxy: SocketAddr, answer: &'static [u8]) -> Vec<u8> {
    let listener = TcpListener::bind(any()).unwrap();
    let server = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]).unwrap();
        stream.write_all(answer).unwrap();
    });
    let mut client = TcpStream::connect(proxy).unwrap();
    client.write_all(format!("GET http://{server}/page HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut got = Vec::new();
    client.read_to_end(&mut got).unwrap();
    got
}

#[test]
fn a_busy_port_is_reported_and_can_be_changed() {
    let setup = setup();
    let taken = TcpListener::bind(any()).unwrap();
    let results = setup.listen(&[taken.local_addr().unwrap()]);
    let port = taken.local_addr().unwrap().port();
    assert_eq!(results, [Err(format!("Port {port} is already in use"))]);
    let results = setup.listen(&[any()]);
    assert!(visit(results[0].clone().unwrap(), b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").starts_with(b"HTTP/1.1 200"));
}

#[test]
fn a_visit_becomes_a_row_and_two_messages() {
    let setup = setup();
    let proxy = setup.listen(&[any()])[0].clone().unwrap();
    visit(proxy, b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}");
    setup.wait(|_| setup.engine.page(Table::History, 0, 10).first().filter(|row| row.state == State::Done).map(|_| ()));
    let rows = setup.engine.page(Table::History, 0, 10);
    assert_eq!((rows.len(), rows[0].target.as_str(), rows[0].status), (1, "/page", Some(200)));

    let request = setup.engine.load_message(rows[0].id, Side::Response);
    let view = setup.wait(|event| match event {
        Event::MessageReady { request: number, side: Side::Response, view } if number == request => Some(view),
        _ => None,
    });
    assert!(view.head.starts_with(b"HTTP/1.1 200 OK\r\n"));
    assert_eq!((view.body.as_slice(), view.pretty.as_slice(), view.note.as_str()), (&b"{\"a\":1}"[..], &b"{\n  \"a\": 1\n}"[..], ""));
}

#[test]
fn a_message_says_what_is_missing() {
    let setup = setup();
    setup.engine.set_body_limit(3);
    let store = setup.engine.store();
    let add = |head: &'static str, body: &'static [u8], state: State, error: Option<&str>| {
        setup.runtime.block_on(async {
            let start = Start {
                host: "x".into(),
                port: 80,
                tls: false,
                method: "GET".into(),
                target: "/".into(),
                head: b"GET / HTTP/1.1\r\n\r\n".to_vec(),
                started_ms: 0,
            };
            let id = store.begin(start).await;
            if !head.is_empty() {
                store.response_head(id, head.into()).await;
                store.body(id, Side::Response, body.into()).await;
            }
            let error = error.map(str::to_owned);
            store
                .finish(id, Finish { state, error, ip: String::new(), tls_version: String::new(), verify_error: None, duration_ms: 1 })
                .await;
            store.flush().await;
            id
        })
    };
    let note = |id| {
        let request = setup.engine.load_message(id, Side::Response);
        setup.wait(|event| match event {
            Event::MessageReady { request: number, view, .. } if number == request => Some(view.note),
            _ => None,
        })
    };
    let plain = "HTTP/1.1 200 OK\r\n\r\n";
    assert_eq!(note(add(plain, b"abc", State::Done, None)), "");
    assert_eq!(note(add(plain, b"abcdef", State::Done, None)), "Only the first 3 bytes are kept");
    assert_eq!(note(add("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n", b"abc", State::Done, None)), "The compressed body is damaged");
    assert_eq!(note(add("", b"", State::Failed, Some("The server refused the connection"))), "The server refused the connection");
}

#[test]
fn new_rows_join_the_current_view() {
    let setup = setup();
    setup.engine.set_view(Table::History, Filter { statuses: status::CLIENT_ERROR, ..Filter::default() }, Sort::default());
    setup.wait_for_count(0);
    setup.fill(20);
    setup.wait_for_count(4);
    assert!(setup.engine.page(Table::History, 0, 10).iter().all(|row| matches!(row.status, Some(400..=499))));

    setup.engine.set_view(Table::History, Filter::default(), Sort { column: Column::Id, descending: true });
    setup.wait_for_count(20);
    setup.fill(1);
    setup.wait_for_count(21);
    let ids: Vec<_> = setup.engine.page(Table::History, 0, 3).iter().map(|row| row.id).collect();
    assert_eq!(ids, [21, 20, 19]);
    assert_eq!(setup.engine.page(Table::History, 20, 5).len(), 1);
    assert!(setup.engine.page(Table::History, 21, 5).is_empty() && setup.engine.page(Table::History, u64::MAX, 5).is_empty());

    // In another order all of it is sorted again after a while.
    setup.engine.set_view(Table::History, Filter::default(), Sort { column: Column::Status, descending: true });
    setup.wait_for_count(21);
    setup.fill(20);
    setup.wait_for_count(41);
    assert_eq!(setup.engine.page(Table::History, 0, 3).iter().map(|row| row.status).collect::<Vec<_>>(), [Some(500), Some(500), Some(422)]);
}

#[test]
fn many_changes_wake_at_most_thirty_times_a_second() {
    let setup = setup();
    setup.engine.poll();
    let before = setup.wakes.load(Ordering::SeqCst);
    let begun = Instant::now();
    std::thread::scope(|scope| {
        let work = scope.spawn(|| setup.runtime.block_on(sample::fill(&setup.engine.store(), 5000)));
        while !work.is_finished() {
            setup.engine.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let wakes = setup.wakes.load(Ordering::SeqCst) - before;
    let allowed = 2 + begun.elapsed().as_millis() / 33;
    assert!(wakes > 0 && wakes as u128 <= allowed, "{wakes} in {:?}", begun.elapsed());
}

#[test]
fn the_last_change_is_never_lost() {
    let setup = setup();
    for round in 1..=30 {
        setup.fill(1);
        // Only looks when it is woken, as the interface does.
        let mut seen = 0;
        let begun = Instant::now();
        let mut wakes = 0;
        while seen < round {
            let now = setup.wakes.load(Ordering::SeqCst);
            if now != wakes {
                wakes = now;
                for event in setup.engine.poll() {
                    if let Event::ViewChanged { table: Table::History, count } = event {
                        seen = count;
                    }
                }
            }
            assert!(begun.elapsed() < Duration::from_secs(5), "round {round}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[test]
fn a_newer_filter_replaces_a_running_one() {
    let setup = setup();
    setup.fill(3000);
    let slow = Filter { text: "nowhere".into(), bodies: true, ..Filter::default() };
    for _ in 0..20 {
        setup.engine.set_view(Table::History, slow.clone(), Sort::default());
    }
    setup.engine.set_view(Table::History, Filter { text: "robots".into(), ..Filter::default() }, Sort::default());
    setup.wait_for_count(150);
}

#[test]
fn a_bad_filter_keeps_the_view() {
    let setup = setup();
    setup.fill(20);
    setup.wait_for_count(20);
    setup.engine.set_view(Table::History, Filter { text: "(".into(), regex: true, ..Filter::default() }, Sort::default());
    let why = setup.wait(|event| if let Event::FilterFailed(Table::History, why) = event { Some(why) } else { None });
    assert!(why.contains("character 1"), "{why}");
    assert_eq!(setup.engine.page(Table::History, 0, 100).len(), 20);
}

fn opened(setup: &Setup, request: u64) -> Result<(std::path::PathBuf, bool), String> {
    setup.wait(|event| match event {
        Event::ProjectOpened { request: number, path, temporary } if number == request => Some(Ok((path, temporary))),
        Event::Failed { request: number, text } if number == request => Some(Err(text)),
        _ => None,
    })
}

#[test]
fn projects_come_and_go() {
    let setup = setup();
    let proxy = setup.listen(&[any()])[0].clone().unwrap();
    setup.fill(20);
    let path = setup.folder.path().join("one.semi");
    assert_eq!(opened(&setup, setup.engine.save_as(&path)), Ok((path.clone(), false)));
    setup.fill(1);
    let (_, temporary) = opened(&setup, setup.engine.new_project()).unwrap();
    assert!(temporary);
    setup.wait_for_count(0);
    // It listens where it did before.
    let again = setup.wait(|event| if let Event::Listening(results) = event { Some(results[0].bound.clone()) } else { None });
    assert_eq!(again, Ok(proxy));
    visit(proxy, b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    setup.wait_for_count(1);

    assert_eq!(opened(&setup, setup.engine.open_project(&path)), Ok((path.clone(), false)));
    setup.wait_for_count(21);
    let missing = opened(&setup, setup.engine.open_project(Path::new("/missing.semi")));
    assert!(missing.is_err());
    assert_eq!(setup.engine.page(Table::History, 0, 100).len(), 21);
}

#[test]
fn stopping_saves_everything() {
    let setup = setup();
    let path = setup.folder.path().join("one.semi");
    opened(&setup, setup.engine.save_as(&path)).unwrap();
    let proxy = setup.listen(&[any()])[0].clone().unwrap();
    // A request that nobody answers.
    let silent = TcpListener::bind(any()).unwrap();
    let mut client = TcpStream::connect(proxy).unwrap();
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", silent.local_addr().unwrap()).as_bytes()).unwrap();
    setup.wait_for_count(1);
    let begun = Instant::now();
    setup.engine.stop();
    assert!(begun.elapsed() < Duration::from_secs(5));
    let store = Store::open(&path).unwrap();
    let rows = store.rows(&[1]).unwrap();
    assert_eq!((rows[0].state, rows[0].error.as_deref()), (State::Aborted, Some("SemiProxy stopped before the end")));
}

#[test]
fn what_a_crash_has_left_is_offered() {
    let setup = setup();
    assert!(setup.engine.leftovers().is_empty());
    let left = left_behind(&setup, "temporary-1-1.semi");
    assert_eq!(setup.engine.leftovers(), std::slice::from_ref(&left));
    assert_eq!(opened(&setup, setup.engine.recover(&left)), Ok((left, true)));
    setup.wait_for_count(5);
    // Who does not want it back does not see it again.
    let other = left_behind(&setup, "temporary-2-1.semi");
    assert_eq!(setup.engine.leftovers(), std::slice::from_ref(&other));
    setup.engine.discard_leftovers();
    assert!(setup.engine.leftovers().is_empty() && !other.exists());
    assert_eq!(setup.engine.page(Table::History, 0, 10).len(), 5);
}

fn left_behind(setup: &Setup, name: &str) -> std::path::PathBuf {
    let path = setup.folder.path().join("temporary").join(name);
    let store = Store::create_temp(setup.folder.path()).unwrap();
    setup.runtime.block_on(sample::fill(&store, 5));
    store.save_as(&path).unwrap();
    path
}

#[test]
fn the_certificate_can_be_exported() {
    let setup = setup();
    let folder = setup.folder.path();
    setup.engine.export_certificate(&folder.join("a.der")).unwrap();
    setup.engine.export_certificate(&folder.join("a.pem")).unwrap();
    let pem = std::fs::read_to_string(folder.join("a.pem")).unwrap();
    assert!(pem.contains("BEGIN CERTIFICATE") && !pem.contains("PRIVATE"));
    let der = std::fs::read(folder.join("a.der")).unwrap();
    assert_eq!(openssl::x509::X509::from_der(&der).unwrap().to_pem().unwrap(), pem.as_bytes());
}

#[test]
fn listening_nowhere_is_told() {
    let setup = setup();
    assert_eq!(setup.listen(&[any()]).len(), 1);
    assert_eq!(setup.listen(&[]), []);
}

#[test]
fn listening_again_at_the_same_place_ends_nothing() {
    let setup = setup();
    let proxy = setup.listen(&[any()])[0].clone().unwrap();
    let silent = TcpListener::bind(any()).unwrap();
    let mut client = TcpStream::connect(proxy).unwrap();
    client.write_all(format!("GET http://{}/ HTTP/1.1\r\n\r\n", silent.local_addr().unwrap()).as_bytes()).unwrap();
    setup.wait_for_count(1);
    assert_eq!(setup.listen(&[proxy]), [Ok(proxy)]);
    assert_eq!(setup.engine.page(Table::History, 0, 1)[0].state, State::Running);
}

#[test]
fn opening_the_project_that_is_open_changes_nothing() {
    let setup = setup();
    let path = setup.folder.path().join("one.semi");
    opened(&setup, setup.engine.save_as(&path)).unwrap();
    setup.fill(3);
    setup.wait_for_count(3);
    assert_eq!(opened(&setup, setup.engine.open_project(&path)), Ok((path, false)));
    setup.fill(1);
    setup.wait_for_count(4);
}

#[test]
fn a_part_of_something_compressed_is_not_called_damaged() {
    let setup = setup();
    let proxy = setup.listen(&[any()])[0].clone().unwrap();
    visit(proxy, b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 100\r\n\r\n\x1f\x8b\x08");
    setup.wait(|_| setup.engine.page(Table::History, 0, 1).first().filter(|row| row.state == State::Aborted).map(|_| ()));
    let request = setup.engine.load_message(1, Side::Response);
    let note = setup.wait(|event| match event {
        Event::MessageReady { request: number, view, .. } if number == request => Some(view.note),
        _ => None,
    });
    assert_eq!(note, "The server closed the connection before the end");
}

fn only(text: &str) -> Scope {
    Scope { rules: vec![ScopeRule { enabled: true, include: true, text: text.into(), regex: false }] }
}

#[test]
fn the_scope_belongs_to_the_project() {
    let setup = setup();
    setup.fill(20);
    setup.engine.set_view(Table::History, Filter { in_scope: true, ..Filter::default() }, Sort::default());
    setup.wait_for_count(20);
    setup.engine.set_scope(only("auth.example.test"));
    setup.wait_for_count(2);
    setup.fill(20);
    setup.wait_for_count(4);
    let path = setup.folder.path().join("one.semi");
    opened(&setup, setup.engine.save_as(&path)).unwrap();
    opened(&setup, setup.engine.new_project()).unwrap();
    assert_eq!(setup.engine.scope(), Scope::default());
    setup.fill(3);
    setup.wait_for_count(3);
    opened(&setup, setup.engine.open_project(&path)).unwrap();
    assert_eq!(setup.engine.scope(), only("auth.example.test"));
    setup.wait_for_count(4);
}

#[test]
fn the_site_map_has_a_table_of_its_own() {
    let setup = setup();
    setup.fill(40);
    setup.wait_for_count(40);
    let hosts = |in_scope| -> Vec<_> { setup.engine.site_children(&[], in_scope).into_iter().map(|item| item.name).collect() };
    setup.wait(|event| matches!(event, Event::SiteChanged { .. }).then(|| hosts(false).len()).filter(|&count| count == 4));
    let under = Filter { under: "https://shop.example.test/api/v1/cart".into(), ..Filter::default() };
    setup.engine.set_view(Table::SiteMap, under, Sort::default());
    setup.wait(|event| matches!(event, Event::ViewChanged { table: Table::SiteMap, count: 6 }).then_some(()));
    let rows = setup.engine.page(Table::SiteMap, 0, 100);
    assert!(rows.iter().all(|row| row.target.starts_with("/api/v1/cart/")));
    assert_eq!(setup.engine.position(Table::SiteMap, rows[1].id), Some(1));
    assert_eq!(setup.engine.page(Table::History, 0, 100).len(), 40);
    // What comes later is there as well.
    setup.fill(20);
    setup.wait(|event| matches!(event, Event::ViewChanged { table: Table::SiteMap, count: 9 }).then_some(()));
    assert_eq!(hosts(true).len(), 4);
    let rule = ScopeRule { enabled: true, include: true, text: "https://cdn.example.test/".into(), regex: false };
    setup.engine.set_scope(Scope { rules: vec![rule] });
    setup.wait(|event| matches!(event, Event::SiteChanged { remade: true }).then(|| hosts(true)).filter(|hosts| hosts.len() == 1));
    opened(&setup, setup.engine.new_project()).unwrap();
    setup.wait(|event| matches!(event, Event::SiteChanged { remade: true }).then_some(()));
    assert!(hosts(false).is_empty());
}

#[test]
fn messages_of_websockets_are_shown() {
    let setup = setup();
    let listener = TcpListener::bind(any()).unwrap();
    let server = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]).unwrap();
        stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n\x81\x07{\"a\":1}\x82\x03one\x82\x03two").unwrap();
        let _ = stream.read(&mut [0; 4096]);
    });
    let mut client = TcpStream::connect(setup.listen(&[any()])[0].clone().unwrap()).unwrap();
    client.write_all(format!("GET http://{server}/chat HTTP/1.1\r\nUpgrade: websocket\r\n\r\n").as_bytes()).unwrap();
    let wait = |wanted: u64| setup.wait(|event| matches!(event, Event::FramesChanged { count, .. } if count == wanted).then_some(()));
    wait(3);
    let rows = setup.engine.frames_page(0, 10);
    assert_eq!(
        rows.iter().map(|row| (row.kind, row.outgoing, row.length)).collect::<Vec<_>>()[..2],
        [(FrameKind::Text, false, 7), (FrameKind::Binary, false, 3)]
    );
    assert_eq!(rows[0].url, format!("http://{server}/chat"));
    let wanted = setup.engine.load_frame(rows[0].id);
    let view = setup.wait(|event| match event {
        Event::MessageReady { request, view, .. } if request == wanted => Some(view),
        _ => None,
    });
    assert_eq!((view.body.as_slice(), view.pretty.as_slice()), (&b"{\"a\":1}"[..], &b"{\n  \"a\": 1\n}"[..]));
    setup.engine.frames_filter(WsFilter { text: "TWO chat".into(), in_scope: false });
    wait(1);
    assert_eq!(setup.engine.frames_page(0, 10)[0].id, rows[2].id);
    opened(&setup, setup.engine.new_project()).unwrap();
    assert!(setup.engine.frames_page(0, 10).is_empty());
}

#[test]
fn two_texts_are_compared() {
    let setup = setup();
    let wanted = setup.engine.compare(b"a 1".to_vec(), b"a 2".to_vec(), Unit::Words);
    let spans = setup.wait(|event| match event {
        Event::Compared { request, spans } if request == wanted => Some(spans),
        _ => None,
    });
    assert_eq!(spans.len(), 2);
}

#[test]
fn replace_rules_belong_to_the_project() {
    let setup = setup();
    let rule = ReplaceRule {
        enabled: true,
        side: Side::Request,
        part: Part::Header,
        find: String::new(),
        with: "X: 1".into(),
        regex: false,
        comment: "mine".into(),
    };
    let rules = Rules { rules: vec![rule], in_scope_only: true };
    setup.engine.set_replace_rules(rules.clone());
    let path = setup.folder.path().join("one.semi");
    opened(&setup, setup.engine.save_as(&path)).unwrap();
    opened(&setup, setup.engine.new_project()).unwrap();
    assert_eq!(setup.engine.replace_rules(), Rules::default());
    opened(&setup, setup.engine.open_project(&path)).unwrap();
    assert_eq!(setup.engine.replace_rules(), rules);
}

#[test]
fn messages_that_wait_are_told() {
    let setup = setup();
    let proxy = setup.listen(&[any()])[0].clone().unwrap();
    setup.engine.interceptor().configure(InterceptConfig { enabled: true, ..InterceptConfig::default() });
    let visitor = std::thread::spawn(move || visit(proxy, b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"));
    setup.wait(|event| (event == Event::HeldChanged).then_some(()));
    let held = setup.engine.interceptor().held();
    assert_eq!(held.len(), 1);
    setup.engine.interceptor().answer(held[0].id, Verdict::Forward { edited: None, hold_response: false });
    assert!(visitor.join().unwrap().starts_with(b"HTTP/1.1 200"));
}

fn server(answer: &'static [u8]) -> SocketAddr {
    let listener = TcpListener::bind(any()).unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(answer);
        }
    });
    addr
}

fn sent(setup: &Setup, tab: u64) -> u64 {
    setup.wait(|event| match event {
        Event::RepeaterDone { tab: number, entry } if number == tab => Some(entry),
        _ => None,
    })
}

fn message(setup: &Setup, request: u64) -> semi_core::engine::MessageView {
    setup.wait(|event| match event {
        Event::MessageReady { request: number, view, .. } if number == request => Some(view),
        _ => None,
    })
}

#[test]
fn the_repeater_sends_and_remembers() {
    let setup = setup();
    let addr = server(b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nContent-Type: application/json\r\n\r\n{\"a\":1}");
    let target = Target { host: "127.0.0.1".into(), port: addr.port(), tls: false, sni: None };
    let engine = &setup.engine;
    let tab = engine.repeater_add(None, &target, b"GET /one HTTP/1.1\r\n\r\n").unwrap();
    let options = SendOptions::default();
    engine.repeater_send(tab, &target, b"GET /one HTTP/1.1\r\n\r\n", &options);
    let first = sent(&setup, tab);
    engine.repeater_send(tab, &target, b"POST /two HTTP/1.1\r\nContent-Length: 0\r\n\r\nabc", &options);
    let second = sent(&setup, tab);
    assert_eq!(engine.repeater_entries(tab), [first, second]);

    let entry = engine.repeater_entry(second).unwrap();
    assert_eq!((entry.target.clone(), entry.status, entry.length, entry.problem.clone()), (target.clone(), Some(200), 7, None));
    let request = message(&setup, engine.load_entry(second, Side::Request));
    // As it was written, and not as it was sent: that is what somebody goes on with.
    assert_eq!([request.head, request.body].concat(), b"POST /two HTTP/1.1\r\nContent-Length: 0\r\n\r\nabc");
    let answer = message(&setup, engine.load_entry(second, Side::Response));
    assert_eq!(answer.pretty, b"{\n  \"a\": 1\n}");

    engine.repeater_save(tab, "login", &target, b"draft").unwrap();
    let path = setup.folder.path().join("one.semi");
    opened(&setup, engine.save_as(&path)).unwrap();
    opened(&setup, engine.new_project()).unwrap();
    assert!(engine.repeater_tabs().is_empty());
    opened(&setup, engine.open_project(&path)).unwrap();
    let tabs = engine.repeater_tabs();
    assert_eq!((tabs.len(), tabs[0].name.as_str(), tabs[0].request.as_slice()), (1, "login", &b"draft"[..]));
    assert_eq!(engine.repeater_entries(tab), [first, second]);
    engine.repeater_close(tab).unwrap();
    assert!(engine.repeater_tabs().is_empty() && engine.repeater_entries(tab).is_empty());
}

#[test]
fn what_cannot_be_sent_is_remembered_with_the_reason() {
    let setup = setup();
    let target = Target { host: "does-not-exist.invalid".into(), port: 80, tls: false, sni: None };
    let tab = setup.engine.repeater_add(None, &target, b"").unwrap();
    setup.engine.repeater_send(tab, &target, b"GET / HTTP/1.1\r\n\r\n", &SendOptions::default());
    let entry = setup.engine.repeater_entry(sent(&setup, tab)).unwrap();
    assert!(entry.status.is_none() && entry.problem.unwrap().contains("does-not-exist.invalid"));
}

#[test]
fn sending_can_be_cancelled_and_tabs_do_not_wait_for_each_other() {
    let setup = setup();
    let silent = TcpListener::bind(any()).unwrap();
    let place = |addr: SocketAddr| Target { host: "127.0.0.1".into(), port: addr.port(), tls: false, sni: None };
    let (slow, fast) = (place(silent.local_addr().unwrap()), place(server(b"HTTP/1.1 204 No Content\r\n\r\n")));
    let one = setup.engine.repeater_add(None, &slow, b"").unwrap();
    let two = setup.engine.repeater_add(None, &fast, b"").unwrap();
    let options = SendOptions { redirects: Redirects::Always, ..SendOptions::default() };
    setup.engine.repeater_send(one, &slow, b"GET / HTTP/1.1\r\n\r\n", &options);
    setup.engine.repeater_send(two, &fast, b"GET / HTTP/1.1\r\n\r\n", &options);
    sent(&setup, two);
    setup.engine.repeater_cancel(one);
    std::thread::sleep(Duration::from_millis(100));
    assert!(setup.engine.repeater_entries(one).is_empty());
    setup.engine.repeater_send(one, &fast, b"GET / HTTP/1.1\r\n\r\n", &options);
    sent(&setup, one);
}

#[test]
fn a_row_can_go_to_the_repeater() {
    let setup = setup();
    let store = setup.engine.store();
    setup.runtime.block_on(async {
        let head = b"POST /a HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        let start = Start { host: "x.test".into(), port: 8443, tls: true, method: "POST".into(), target: "/a".into(), head, started_ms: 0 };
        let id = store.begin(start).await;
        store.body(id, Side::Request, b"abc".to_vec()).await;
        store.edited(id, Side::Request, b"GET /edited HTTP/1.1\r\n\r\n".to_vec(), Some(vec![])).await;
        store.flush().await;
    });
    setup.engine.repeater_from(1, Version::Original).unwrap();
    setup.engine.repeater_from(1, Version::Edited).unwrap();
    setup.fill(1);
    setup.engine.repeater_from(2, Version::Edited).unwrap();
    assert!(setup.engine.repeater_tabs()[2].request.starts_with(b"GET / HTTP/1.1\r\n"));
    setup.engine.repeater_close(3).unwrap();
    let tabs = setup.engine.repeater_tabs();
    assert_eq!(tabs[0].target, Target { host: "x.test".into(), port: 8443, tls: true, sni: None });
    // It can be sent as it is, without the chunks that are gone.
    assert_eq!(tabs[0].request, b"POST /a HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabc");
    assert_eq!(tabs[1].request, b"GET /edited HTTP/1.1\r\n\r\n");
    assert_eq!(tabs.iter().map(|tab| tab.name.as_str()).collect::<Vec<_>>(), ["1", "2"]);
}

#[test]
fn what_was_typed_for_one_project_does_not_go_into_the_next_one() {
    let setup = setup();
    let target = Target { host: "a.test".into(), port: 443, tls: true, sni: None };
    let (first, second) = (setup.folder.path().join("one.semi"), setup.folder.path().join("two.semi"));
    let tab = setup.engine.repeater_add(None, &target, b"GET /precious HTTP/1.1\r\n\r\n").unwrap();
    opened(&setup, setup.engine.save_as(&second)).unwrap();
    opened(&setup, setup.engine.new_project()).unwrap();
    assert_eq!(setup.engine.repeater_add(None, &target, b"GET /other HTTP/1.1\r\n\r\n").unwrap(), tab);
    opened(&setup, setup.engine.save_as(&first)).unwrap();

    let wanted = setup.engine.open_project(&second);
    // It is there already, but nobody has told the interface yet.
    let begun = Instant::now();
    while setup.engine.store().path().file_name() != second.file_name() {
        assert!(begun.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    setup.engine.repeater_save(tab, "1", &target, b"typed too late").unwrap();
    setup.engine.repeater_close(tab).unwrap();
    opened(&setup, wanted).unwrap();
    assert_eq!(setup.engine.repeater_tabs()[0].request, b"GET /precious HTTP/1.1\r\n\r\n");
    setup.engine.repeater_save(tab, "1", &target, b"in time").unwrap();
    setup.runtime.block_on(setup.engine.store().flush());
    assert_eq!(setup.engine.repeater_tabs()[0].request, b"in time");
}

#[test]
fn a_file_with_a_strange_number_can_be_opened() {
    let setup = setup();
    let path = setup.folder.path().join("strange.semi");
    let store = Store::create_temp(&setup.folder.path().join("other")).unwrap();
    store
        .write(|database| {
            database.execute(
                "INSERT INTO exchange(id, host, port, tls, method, target, params, started_ms, request_head)
                 VALUES (9000000000000000000, 'a.test', 80, 0, 'GET', '/', 0, 0, x'')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    store.save_as(&path).unwrap();
    drop(store);
    opened(&setup, setup.engine.open_project(&path)).unwrap();
    let begun = Instant::now();
    while setup.engine.site_children(&[], false).is_empty() {
        assert!(begun.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_repeater_ends_although_nothing_can_be_kept() {
    let setup = setup();
    let addr = server(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let target = Target { host: "127.0.0.1".into(), port: addr.port(), tls: false, sni: None };
    let tab = setup.engine.repeater_add(None, &target, b"").unwrap();
    setup.engine.store().write(|database| Ok(database.execute_batch("DROP TABLE repeater_entry")?)).unwrap();
    setup.engine.repeater_send(tab, &target, b"GET / HTTP/1.1\r\n\r\n", &SendOptions::default());
    assert_eq!(sent(&setup, tab), 0);
}

#[test]
fn a_command_is_what_was_passed_on() {
    let setup = setup();
    let store = setup.engine.store();
    let id = setup.runtime.block_on(async {
        let head = b"GET /old HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec();
        let (host, method, target) = ("a.test".into(), "GET".into(), "/old".into());
        let id = store.begin(Start { host, port: 80, tls: false, method, target, head, started_ms: 0 }).await;
        store.edited(id, Side::Request, b"GET /new HTTP/1.1\r\nHost: a.test\r\nX-Added: yes\r\n\r\n".to_vec(), None).await;
        store.flush().await;
        id
    });
    let edited = setup.engine.copy_as_curl(id, Version::Edited).unwrap();
    assert!(edited.contains("-H 'X-Added: yes'") && edited.ends_with("'http://a.test/new'"), "{edited}");
    let original = setup.engine.copy_as_curl(id, Version::Original).unwrap();
    assert!(!original.contains("X-Added") && original.ends_with("'http://a.test/old'"), "{original}");
}
