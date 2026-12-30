use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use semi_core::store::{Change, Finish, Message, Side, Start, State, Store, StoreError};

fn start(target: &str) -> Start {
    Start {
        host: "shop.example.test".into(),
        port: 443,
        tls: true,
        method: "POST".into(),
        target: target.into(),
        head: format!("POST {target} HTTP/1.1\r\nHost:  shop.example.test\r\n\r\n").into_bytes(),
        started_ms: 1_700_000_000_123,
    }
}

fn done() -> Finish {
    Finish { state: State::Done, error: None, ip: "127.0.0.1".into(), tls_version: "TLSv1.3".into(), verify_error: None, duration_ms: 42 }
}

const HEAD: &[u8] = b"HTTP/1.1 201 Created\r\nContent-Type: text/html; charset=utf-8\r\n\r\n";
const PAGE: &[u8] = b"<html><head>\n<TITLE lang=en> Fish &amp; chips\n</title></head>";

async fn exchange(store: &Store, target: &str) -> u64 {
    let id = store.begin(start(target)).await;
    store.body(id, Side::Request, b"a=1".to_vec()).await;
    store.response_head(id, HEAD.to_vec()).await;
    for part in PAGE.chunks(7) {
        store.body(id, Side::Response, part.to_vec()).await;
    }
    store.finish(id, done()).await;
    id
}

fn new_project(path: &Path) -> Store {
    let store = Store::create_temp(path.parent().unwrap()).unwrap();
    store.save_as(path).unwrap();
    store
}

#[tokio::test]
async fn comes_back_after_reopening() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("one.semi");
    let store = new_project(&path);
    let first = exchange(&store, "/a?b").await;
    let second = exchange(&store, "/c").await;
    store.annotate(first, "look here", 3);
    store.set_setting("key", "value");
    drop(store);

    let store = Store::open(&path).unwrap();
    let rows = store.rows(&[second, first, 999]).unwrap();
    assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [second, first]);
    let row = &rows[1];
    assert_eq!((row.host.as_str(), row.port, row.tls, row.method.as_str()), ("shop.example.test", 443, true, "POST"));
    assert_eq!((row.target.as_str(), row.status, row.length), ("/a?b", Some(201), PAGE.len() as u64));
    assert_eq!((row.mime.as_str(), row.title.as_str()), ("HTML", "Fish & chips"));
    assert_eq!((row.notes.as_str(), row.color, row.edited), ("look here", 3, false));
    assert_eq!((row.tls_version.as_str(), row.ip.as_str()), ("TLSv1.3", "127.0.0.1"));
    assert_eq!((row.started_ms, row.duration_ms, row.state), (1_700_000_000_123, Some(42), State::Done));
    assert_eq!(store.message(first, Side::Request).unwrap(), Message { head: start("/a?b").head, body: b"a=1".to_vec(), cut: false });
    assert_eq!(store.message(first, Side::Response).unwrap(), Message { head: HEAD.to_vec(), body: PAGE.to_vec(), cut: false });
    assert_eq!(store.setting("key").as_deref(), Some("value"));
    assert_eq!(store.count(), 2);
    assert!(exchange(&store, "/d").await > second);
}

#[tokio::test]
async fn a_body_is_cut_at_the_limit() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::create_temp(folder.path()).unwrap();
    store.set_body_limit(1000);
    let id = store.begin(start("/")).await;
    store.response_head(id, HEAD.to_vec()).await;
    for _ in 0..3 {
        store.body(id, Side::Response, vec![b'x'; 500]).await;
    }
    store.finish(id, done()).await;
    store.flush().await;
    let message = store.message(id, Side::Response).unwrap();
    assert_eq!((message.body.len(), message.cut), (1000, true));
    assert_eq!(store.rows(&[id]).unwrap()[0].length, 1500);
    assert!(!store.message(id, Side::Request).unwrap().cut);
}

#[tokio::test]
async fn a_path_with_vietnamese_letters() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("Dự án thử").join("bản 1.semi");
    std::fs::create_dir(path.parent().unwrap()).unwrap();
    let store = new_project(&path);
    let id = exchange(&store, "/").await;
    drop(store);
    assert_eq!(Store::open(&path).unwrap().rows(&[id]).unwrap().len(), 1);
}

#[tokio::test]
async fn a_second_opening_says_in_use() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("one.semi");
    let store = new_project(&path);
    assert_eq!(Store::open(&path).err(), Some(StoreError::InUse));
    let other = Store::create_temp(folder.path()).unwrap();
    assert_eq!(other.save_as(&path).err(), Some(StoreError::InUse));
    drop(store);
    assert!(Store::open(&path).is_ok());
}

#[tokio::test]
async fn save_as_keeps_what_is_still_running() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("one.semi");
    std::fs::write(&path, "an older file that the user has agreed to replace").unwrap();
    let store = Store::create_temp(folder.path()).unwrap();
    assert!(store.is_temporary());
    let id = store.begin(start("/")).await;
    store.response_head(id, HEAD.to_vec()).await;
    store.body(id, Side::Response, b"before ".to_vec()).await;
    store.save_as(&path).unwrap();
    store.body(id, Side::Response, b"after".to_vec()).await;
    store.finish(id, done()).await;
    assert!(!store.is_temporary());
    drop(store);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.message(id, Side::Response).unwrap().body, b"before after");
    assert_eq!(store.rows(&[id]).unwrap()[0].state, State::Done);
    drop(store);
    let files: Vec<_> = std::fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(files, ["one.semi"]);
}

#[tokio::test]
async fn a_failed_save_as_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::create_temp(folder.path()).unwrap();
    let id = exchange(&store, "/").await;
    assert!(matches!(store.save_as(&folder.path().join("missing").join("one.semi")), Err(StoreError::Io(_))));
    assert!(store.is_temporary());
    assert_eq!(store.rows(&[id]).unwrap().len(), 1);
}

#[tokio::test]
async fn a_failing_disk_does_not_block() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("one.semi");
    let store = new_project(&path);
    let told = Arc::new(Mutex::new(0));
    let count = told.clone();
    store.observe(move |change| {
        if matches!(change, Change::Problem(_)) {
            *count.lock().unwrap() += 1;
        }
    });
    assert_eq!(store.problem(), None);
    rusqlite::Connection::open(&path).unwrap().execute_batch("DROP TABLE body").unwrap();
    let work = async {
        // More than may wait at any time.
        for _ in 0..200 {
            let id = store.begin(start("/")).await;
            store.body(id, Side::Request, vec![0; 1 << 20]).await;
            store.finish(id, done()).await;
        }
        store.flush().await;
    };
    tokio::time::timeout(Duration::from_secs(20), work).await.expect("it went on");
    assert!(store.problem().is_some());
    assert_eq!(*told.lock().unwrap(), 1);
}

#[tokio::test]
async fn what_is_announced_can_be_read() {
    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::create_temp(folder.path()).unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (all, weak) = (seen.clone(), Arc::downgrade(&store));
    store.observe(move |change| {
        if let (Change::Rows(ids), Some(store)) = (change, weak.upgrade()) {
            assert_eq!(store.rows(&ids).unwrap().len(), ids.len());
            all.lock().unwrap().extend(ids);
        }
    });
    let id = exchange(&store, "/").await;
    store.flush().await;
    assert!(seen.lock().unwrap().contains(&id));
}

#[tokio::test]
async fn what_a_crash_has_left_can_be_recovered() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::create_temp(folder.path()).unwrap();
    let id = store.begin(start("/")).await;
    store.flush().await;
    assert!(Store::leftovers(folder.path()).is_empty(), "it is still in use");
    // As if the computer had been turned off now.
    let copy = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(folder.path()).unwrap().flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().ends_with(".lock") {
            std::fs::copy(entry.path(), copy.path().join(name)).unwrap();
        }
    }
    let left = Store::leftovers(copy.path());
    assert_eq!(left.len(), 1);
    let store = Store::recover(&left[0]).unwrap();
    assert!(store.is_temporary());
    assert_eq!(store.rows(&[id]).unwrap()[0].state, State::Aborted);
    drop(store);
    assert!(Store::leftovers(copy.path()).is_empty());
}

#[tokio::test]
async fn knows_which_requests_have_parameters() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::create_temp(folder.path()).unwrap();
    let head =
        |line: &str, header: &str| Start { target: line.into(), head: format!("GET {line} HTTP/1.1\r\n{header}\r\n").into(), ..start("/") };
    let given = [
        (head("/", ""), false),
        (head("/?a", ""), true),
        (head("/", "Content-Length: 0\r\n"), false),
        (head("/", "Content-Length: 3\r\n"), true),
        (head("/", "Transfer-Encoding: chunked\r\n"), true),
    ];
    assert_eq!(store.count(), 0);
    for (start, expected) in given {
        let id = store.begin(start.clone()).await;
        store.flush().await;
        assert_eq!(store.rows(&[id]).unwrap()[0].params, expected, "{start:?}");
    }
    assert_eq!(store.count(), 5);
}

#[test]
fn a_text_file_is_not_a_project() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("notes.semi");
    for content in [&b""[..], b"hello", &[b'x'; 5000]] {
        std::fs::write(&path, content).unwrap();
        assert_eq!(Store::open(&path).err(), Some(StoreError::NotAProject));
        assert_eq!(std::fs::read(&path).unwrap(), content);
    }
    let other = folder.path().join("other.db");
    rusqlite::Connection::open(&other).unwrap().execute_batch("CREATE TABLE t(a)").unwrap();
    assert_eq!(Store::open(&other).err(), Some(StoreError::NotAProject));
    assert!(matches!(Store::open(&folder.path().join("missing.semi")), Err(StoreError::Io(_))));
    assert!(!folder.path().join("missing.semi").exists());
}

#[test]
fn a_newer_file_is_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("one.semi");
    drop(new_project(&path));
    rusqlite::Connection::open(&path).unwrap().execute_batch("PRAGMA user_version = 99").unwrap();
    let before = std::fs::read(&path).unwrap();
    assert_eq!(Store::open(&path).err(), Some(StoreError::NewerVersion(99)));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn kinds_have_short_names() {
    for (kind, name) in [
        ("text/html; charset=utf-8", "HTML"),
        ("application/json", "JSON"),
        ("application/problem+json", "JSON"),
        ("text/javascript", "script"),
        ("application/x-javascript", "script"),
        ("text/css", "CSS"),
        ("image/svg+xml", "SVG"),
        ("image/PNG", "PNG"),
        ("application/xml", "XML"),
        ("font/woff2", "font"),
        ("text/plain", "text"),
        ("application/octet-stream", "binary"),
        ("", ""),
    ] {
        assert_eq!(semi_core::store::kind_of(kind.as_bytes()), name, "{kind}");
    }
}
