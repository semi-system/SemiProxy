use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use semi_core::engine::{Engine, Event};
use semi_core::filter::{Column, Filter, Sort, status};
use semi_core::sample;
use semi_core::store::{Finish, Side, Start, State, Store};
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
            if let Event::ViewChanged { count } = event {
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
    setup.wait(|_| setup.engine.page(0, 10).first().filter(|row| row.state == State::Done).map(|_| ()));
    let rows = setup.engine.page(0, 10);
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
    setup.engine.set_view(Filter { statuses: status::CLIENT_ERROR, ..Filter::default() }, Sort::default());
    setup.wait_for_count(0);
    setup.fill(20);
    setup.wait_for_count(4);
    assert!(setup.engine.page(0, 10).iter().all(|row| matches!(row.status, Some(400..=499))));

    setup.engine.set_view(Filter::default(), Sort { column: Column::Id, descending: true });
    setup.wait_for_count(20);
    setup.fill(1);
    setup.wait_for_count(21);
    let ids: Vec<_> = setup.engine.page(0, 3).iter().map(|row| row.id).collect();
    assert_eq!(ids, [21, 20, 19]);
    assert_eq!(setup.engine.page(20, 5).len(), 1);
    assert!(setup.engine.page(21, 5).is_empty() && setup.engine.page(u64::MAX, 5).is_empty());

    // In another order all of it is sorted again after a while.
    setup.engine.set_view(Filter::default(), Sort { column: Column::Status, descending: true });
    setup.wait_for_count(21);
    setup.fill(20);
    setup.wait_for_count(41);
    assert_eq!(setup.engine.page(0, 3).iter().map(|row| row.status).collect::<Vec<_>>(), [Some(500), Some(500), Some(422)]);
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
                    if let Event::ViewChanged { count } = event {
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
        setup.engine.set_view(slow.clone(), Sort::default());
    }
    setup.engine.set_view(Filter { text: "robots".into(), ..Filter::default() }, Sort::default());
    setup.wait_for_count(150);
}

#[test]
fn a_bad_filter_keeps_the_view() {
    let setup = setup();
    setup.fill(20);
    setup.wait_for_count(20);
    setup.engine.set_view(Filter { text: "(".into(), regex: true, ..Filter::default() }, Sort::default());
    let why = setup.wait(|event| if let Event::FilterFailed(why) = event { Some(why) } else { None });
    assert!(why.contains("character 1"), "{why}");
    assert_eq!(setup.engine.page(0, 100).len(), 20);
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
    visit(proxy, b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    setup.wait_for_count(1);

    assert_eq!(opened(&setup, setup.engine.open_project(&path)), Ok((path.clone(), false)));
    setup.wait_for_count(21);
    let missing = opened(&setup, setup.engine.open_project(Path::new("/missing.semi")));
    assert!(missing.is_err());
    assert_eq!(setup.engine.page(0, 100).len(), 21);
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
    assert_eq!(setup.engine.page(0, 10).len(), 5);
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
    assert_eq!(setup.engine.page(0, 1)[0].state, State::Running);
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
    setup.wait(|_| setup.engine.page(0, 1).first().filter(|row| row.state == State::Aborted).map(|_| ()));
    let request = setup.engine.load_message(1, Side::Response);
    let note = setup.wait(|event| match event {
        Event::MessageReady { request: number, view, .. } if number == request => Some(view.note),
        _ => None,
    });
    assert_eq!(note, "The server closed the connection before the end");
}
