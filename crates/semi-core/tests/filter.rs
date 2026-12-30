use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use flate2::{Compression, write::GzEncoder};
use semi_core::filter::{Cancel, Column, Filter, FilterError, Sort, mime, status};
use semi_core::sample;
use semi_core::store::{Finish, Side, Start, State, Store};

struct Given<'a> {
    method: &'a str,
    host: &'a str,
    target: &'a str,
    head: &'a str,
    body: &'a [u8],
}

async fn add(store: &Store, given: Given<'_>) -> u64 {
    let id = store
        .begin(Start {
            host: given.host.into(),
            port: 443,
            tls: true,
            method: given.method.into(),
            target: given.target.into(),
            head: format!("{} {} HTTP/1.1\r\nCookie: apple=1\r\n\r\n", given.method, given.target).into_bytes(),
            started_ms: 0,
        })
        .await;
    if !given.head.is_empty() {
        store.response_head(id, given.head.as_bytes().to_vec()).await;
    }
    store.body(id, Side::Response, given.body.to_vec()).await;
    let state = if given.head.is_empty() { State::Failed } else { State::Done };
    store
        .finish(id, Finish { state, error: None, ip: String::new(), tls_version: String::new(), verify_error: None, duration_ms: 0 })
        .await;
    id
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// Four rows, with ids from 1 on.
async fn four(folder: &Path) -> Store {
    let store = Store::create_temp(folder).unwrap();
    let json = "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\n\r\n";
    let given = [
        Given { method: "GET", host: "shop.test", target: "/Orders/1", head: json, body: &gzip(b"{\"error\":\"not_yours\"}") },
        Given {
            method: "GET",
            host: "shop.test",
            target: "/orders/2",
            head: "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
            body: b"hello",
        },
        Given { method: "POST", host: "auth.test", target: "/login", head: "HTTP/1.1 302 Found\r\n\r\n", body: b"" },
        Given { method: "GET", host: "down.test", target: "/", head: "", body: b"" },
    ];
    for given in given {
        add(&store, given).await;
    }
    store.flush().await;
    store
}

fn text(text: &str) -> Filter {
    Filter { text: text.into(), ..Filter::default() }
}

fn found(store: &Store, filter: &Filter) -> Vec<u64> {
    let ids = store.query(filter, &Sort::default(), &Cancel::default()).unwrap();
    for id in 1..=4 {
        assert_eq!(!store.matching(&[id], filter).unwrap().is_empty(), ids.contains(&id), "{filter:?} and {id}");
    }
    ids
}

#[tokio::test]
async fn words_are_all_required() {
    let folder = tempfile::tempdir().unwrap();
    let store = four(folder.path()).await;
    assert_eq!(found(&store, &text("")), [1, 2, 3, 4]);
    assert_eq!(found(&store, &text("orders")), [1, 2]);
    assert_eq!(found(&store, &text("  403   ORDERS ")), [1]);
    assert_eq!(found(&store, &text("https://shop.test/orders/2")), [2]);
    assert_eq!(found(&store, &text("post")), [3]);
    assert_eq!(found(&store, &text("nowhere")), Vec::<u64>::new());
    store.annotate(4, "ask Bình", 1);
    store.flush().await;
    assert_eq!(found(&store, &text("bình")), [4]);
}

#[tokio::test]
async fn statuses_and_kinds_narrow_it() {
    let folder = tempfile::tempdir().unwrap();
    let store = four(folder.path()).await;
    assert_eq!(found(&store, &Filter { statuses: status::CLIENT_ERROR | status::REDIRECT, ..Filter::default() }), [1, 3]);
    assert_eq!(found(&store, &Filter { statuses: status::NONE, ..Filter::default() }), [4]);
    assert_eq!(found(&store, &Filter { mimes: mime::JSON, ..Filter::default() }), [1]);
    assert_eq!(found(&store, &Filter { mimes: mime::HTML | mime::JSON, statuses: status::SUCCESS, ..Filter::default() }), [2]);
    assert_eq!(found(&store, &Filter { mimes: mime::OTHER, ..Filter::default() }), [3, 4]);
}

#[tokio::test]
async fn finds_text_in_a_compressed_body() {
    let folder = tempfile::tempdir().unwrap();
    let store = four(folder.path()).await;
    assert_eq!(found(&store, &text("NOT_YOURS")), Vec::<u64>::new());
    assert_eq!(found(&store, &Filter { bodies: true, ..text("NOT_YOURS") }), [1]);
    // One word here and the other there.
    assert_eq!(found(&store, &Filter { bodies: true, ..text("orders hello") }), [2]);
    assert_eq!(found(&store, &Filter { bodies: true, ..text("apple=1 302") }), [3]);
}

#[tokio::test]
async fn a_regex_looks_everywhere() {
    let folder = tempfile::tempdir().unwrap();
    let store = four(folder.path()).await;
    assert_eq!(found(&store, &Filter { regex: true, ..text(r"orders/\d") }), [1, 2]);
    assert_eq!(found(&store, &Filter { regex: true, bodies: true, ..text(r"not.yours|^hel+o$") }), [1, 2]);
}

#[tokio::test]
async fn a_bad_regex_says_where() {
    let folder = tempfile::tempdir().unwrap();
    let store = four(folder.path()).await;
    let error = store.query(&Filter { regex: true, ..text("ab(c") }, &Sort::default(), &Cancel::default()).unwrap_err();
    assert_eq!(error, FilterError::BadRegex("unclosed group at character 3".into()));
}

#[tokio::test]
async fn sorting_is_stable_by_id() {
    let folder = tempfile::tempdir().unwrap();
    let store = four(folder.path()).await;
    let sorted = |column, descending| store.query(&Filter::default(), &Sort { column, descending }, &Cancel::default()).unwrap();
    assert_eq!(sorted(Column::Id, true), [4, 3, 2, 1]);
    assert_eq!(sorted(Column::Host, false), [3, 4, 1, 2]);
    assert_eq!(sorted(Column::Host, true), [1, 2, 4, 3]);
    assert_eq!(sorted(Column::Status, false), [4, 2, 3, 1]);
    assert_eq!(sorted(Column::Url, false), [4, 3, 1, 2]);
    assert_eq!(sorted(Column::Method, true), [3, 1, 2, 4]);
    for column in
        [Column::Params, Column::Edited, Column::Length, Column::Mime, Column::Title, Column::Notes, Column::Tls, Column::Ip, Column::Time]
    {
        assert_eq!(sorted(column, false).len(), 4, "{column:?}");
    }
}

#[tokio::test]
async fn cancelling_stops_a_long_search() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::create_temp(folder.path()).unwrap();
    let body = gzip(&vec![b'x'; 4 << 20]);
    for _ in 0..200 {
        let head = "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n";
        add(&store, Given { method: "GET", host: "x", target: "/", head, body: &body }).await;
    }
    store.flush().await;
    let cancel = Cancel::default();
    let other = cancel.clone();
    let search = std::thread::spawn(move || {
        let filter = Filter { bodies: true, ..text("nowhere") };
        (store.query(&filter, &Sort::default(), &other), Instant::now())
    });
    std::thread::sleep(Duration::from_millis(100));
    let cancelled = Instant::now();
    cancel.cancel();
    let (result, ended) = search.join().unwrap();
    assert_eq!(result, Err(FilterError::Cancelled));
    let allowed = if cfg!(debug_assertions) { 1000 } else { 100 };
    assert!(ended - cancelled < Duration::from_millis(allowed), "{:?}", ended - cancelled);
}

#[tokio::test]
async fn a_hundred_thousand_rows_filter_quickly() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::create_temp(folder.path()).unwrap();
    // Only a program that is optimized tells how fast it is, and only such a one makes so many rows in a moment.
    let (rows, allowed) = if cfg!(debug_assertions) { (10_000, 5000) } else { (100_000, 300) };
    sample::fill(&store, rows).await;
    let begun = Instant::now();
    let ids = store.query(&text("orders 403"), &Sort { column: Column::Host, descending: true }, &Cancel::default()).unwrap();
    assert!(!ids.is_empty() && ids.len() < rows);
    assert!(begun.elapsed() < Duration::from_millis(allowed), "{:?}", begun.elapsed());
}

#[tokio::test]
async fn only_what_is_under_an_address() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::create_temp(folder.path()).unwrap();
    sample::fill(&store, 40).await;
    let under = Filter { under: "https://shop.example.test/api/v1/products".into(), ..Filter::default() };
    let ids = store.query(&under, &Sort::default(), &Cancel::default()).unwrap();
    assert_eq!(ids.len(), 4);
    assert_eq!(store.matching(&[1, ids[0], 2], &under).unwrap(), [ids[0]]);
}
