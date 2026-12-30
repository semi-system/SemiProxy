//! The only door between Rust and C++. Converts types and stops panics; holds no logic.

use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;

use cxx::UniquePtr;
use semi_core::browser::find_browsers as all_browsers;
use semi_core::engine::{Engine, Event, MessageView};
use semi_core::filter::{Column, Filter, Sort};
use semi_core::sample;
use semi_core::store::{Row, Side, State};

#[cxx::bridge(namespace = "semi")]
mod ffi {
    struct RowItem {
        id: u64,
        host: String,
        method: String,
        target: String,
        url: String,
        params: bool,
        edited: bool,
        /// 0 without a response.
        status: u16,
        length: u64,
        mime: String,
        title: String,
        notes: String,
        color: u8,
        tls_version: String,
        ip: String,
        started_ms: i64,
        /// -1 while it is running.
        duration_ms: i64,
        state: StateItem,
        error: String,
        /// Why the certificate of the server is not trusted, or empty.
        verify_error: String,
    }

    enum StateItem {
        Running,
        Done,
        Aborted,
        Failed,
    }

    /// The columns of the history that can be sorted by.
    enum ColumnItem {
        Id,
        Host,
        Method,
        Url,
        Params,
        Edited,
        Status,
        Length,
        Mime,
        Title,
        Notes,
        Tls,
        Ip,
        Time,
    }

    struct FilterItem {
        text: String,
        regex: bool,
        bodies: bool,
        /// Bits, as in `semi_core::filter`. 0 is all of them.
        statuses: u8,
        mimes: u8,
        column: ColumnItem,
        descending: bool,
    }

    enum EventKind {
        ViewChanged,
        RowChanged,
        Listening,
        StoreProblem,
        StoreSolved,
        FilterFailed,
        MessageReady,
        ProjectOpened,
        Failed,
    }

    struct EventItem {
        kind: EventKind,
        /// How many rows, which row, or which request.
        number: u64,
        /// What went wrong, or the file of the project.
        text: String,
        response: bool,
        temporary: bool,
        head: Vec<u8>,
        body: Vec<u8>,
        pretty: Vec<u8>,
        listeners: Vec<ListenItem>,
    }

    struct ListenItem {
        /// Where it listens, or should.
        address: String,
        port: u16,
        /// Empty if it does.
        error: String,
    }

    struct BrowserItem {
        name: String,
        path: String,
    }

    unsafe extern "C++" {
        include!("UiWaker.h");
        #[namespace = ""]
        type UiWaker;
        fn wake(self: &UiWaker);
    }

    extern "Rust" {
        fn core_version() -> String;
        fn find_browsers() -> Vec<BrowserItem>;

        type Core;
        fn open_core(waker: UniquePtr<UiWaker>, folder: &str) -> Result<Box<Core>>;
        fn poll(self: &Core) -> Vec<EventItem>;
        fn set_view(self: &Core, filter: FilterItem);
        fn page(self: &Core, from: u64, count: u32) -> Vec<RowItem>;
        /// How many rows there are without a filter.
        fn total(self: &Core) -> u64;
        /// -1 if the row is not in the view.
        fn position(self: &Core, id: u64) -> i64;
        fn load_message(self: &Core, id: u64, response: bool) -> u64;
        fn annotate(self: &Core, id: u64, notes: &str, color: u8);
        fn copy_as_curl(self: &Core, id: u64) -> Result<String>;
        fn listen(self: &Core, addresses: Vec<String>) -> Result<()>;
        fn set_passthrough(self: &Core, hosts: Vec<String>);
        fn set_body_limit(self: &Core, bytes: u64);
        fn new_project(self: &Core) -> u64;
        fn open_project(self: &Core, path: &str) -> u64;
        fn recover(self: &Core, path: &str) -> u64;
        fn save_as(self: &Core, path: &str) -> u64;
        fn project_path(self: &Core) -> String;
        fn is_temporary(self: &Core) -> bool;
        fn leftovers(self: &Core) -> Vec<String>;
        fn discard_leftovers(self: &Core);
        fn export_certificate(self: &Core, path: &str) -> Result<()>;
        /// The first browser that is found if the path is empty.
        fn open_browser(self: &Core, path: &str) -> Result<()>;
        /// Made-up rows, to look at and to test with.
        fn add_samples(self: &Core, rows: u32);
    }
}

use ffi::{BrowserItem, ColumnItem, EventItem, EventKind, FilterItem, ListenItem, RowItem, StateItem};

struct Waker(UniquePtr<ffi::UiWaker>);

// SAFETY: `UiWaker::wake` is documented as callable from any thread and locks its own state; nothing else is ever called.
unsafe impl Send for Waker {}
// SAFETY: As above.
unsafe impl Sync for Waker {}

impl Waker {
    fn wake(&self) {
        if let Some(waker) = self.0.as_ref() {
            waker.wake();
        }
    }
}

struct Core(Engine);

/// A panic must not run into C++, which would end the application.
fn guard<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|_| "Something went wrong inside SemiProxy".to_owned())
}

fn guarded<T, E: ToString>(run: impl FnOnce() -> Result<T, E>) -> Result<T, String> {
    guard(run)?.map_err(|error| error.to_string())
}

fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

fn find_browsers() -> Vec<BrowserItem> {
    let item = |path: &Path, name: String| BrowserItem { name, path: path.to_string_lossy().into_owned() };
    guard(|| all_browsers().into_iter().map(|browser| item(&browser.path, browser.name)).collect()).unwrap_or_default()
}

fn open_core(waker: UniquePtr<ffi::UiWaker>, folder: &str) -> Result<Box<Core>, String> {
    let waker = Waker(waker);
    guarded(|| Engine::start(Path::new(folder), Arc::new(move || waker.wake()))).map(|engine| Box::new(Core(engine)))
}

impl Core {
    fn poll(&self) -> Vec<EventItem> {
        guard(|| self.0.poll().into_iter().map(event_item).collect()).unwrap_or_default()
    }

    fn set_view(&self, filter: FilterItem) {
        let column = match filter.column {
            ColumnItem::Host => Column::Host,
            ColumnItem::Method => Column::Method,
            ColumnItem::Url => Column::Url,
            ColumnItem::Params => Column::Params,
            ColumnItem::Edited => Column::Edited,
            ColumnItem::Status => Column::Status,
            ColumnItem::Length => Column::Length,
            ColumnItem::Mime => Column::Mime,
            ColumnItem::Title => Column::Title,
            ColumnItem::Notes => Column::Notes,
            ColumnItem::Tls => Column::Tls,
            ColumnItem::Ip => Column::Ip,
            ColumnItem::Time => Column::Time,
            _ => Column::Id,
        };
        let sort = Sort { column, descending: filter.descending };
        let FilterItem { text, regex, bodies, statuses, mimes, .. } = filter;
        let _ = guard(|| self.0.set_view(Filter { text, regex, bodies, statuses, mimes }, sort));
    }

    fn page(&self, from: u64, count: u32) -> Vec<RowItem> {
        guard(|| self.0.page(from, count).into_iter().map(row_item).collect()).unwrap_or_default()
    }

    fn total(&self) -> u64 {
        guard(|| self.0.store().count()).unwrap_or(0)
    }

    fn position(&self, id: u64) -> i64 {
        guard(|| self.0.position(id)).ok().flatten().and_then(|at| i64::try_from(at).ok()).unwrap_or(-1)
    }

    fn load_message(&self, id: u64, response: bool) -> u64 {
        guard(|| self.0.load_message(id, if response { Side::Response } else { Side::Request })).unwrap_or(0)
    }

    fn annotate(&self, id: u64, notes: &str, color: u8) {
        let _ = guard(|| self.0.annotate(id, notes, color));
    }

    fn copy_as_curl(&self, id: u64) -> Result<String, String> {
        guarded(|| self.0.copy_as_curl(id))
    }

    fn listen(&self, addresses: Vec<String>) -> Result<(), String> {
        guarded(|| {
            let parse = |text: &String| text.parse::<SocketAddr>().map_err(|_| format!("{text} is not an address with a port"));
            self.0.listen(addresses.iter().map(parse).collect::<Result<_, _>>()?);
            Ok::<_, String>(())
        })
    }

    fn set_passthrough(&self, hosts: Vec<String>) {
        let _ = guard(|| self.0.set_passthrough(hosts));
    }

    fn set_body_limit(&self, bytes: u64) {
        let _ = guard(|| self.0.set_body_limit(bytes));
    }

    fn new_project(&self) -> u64 {
        guard(|| self.0.new_project()).unwrap_or(0)
    }

    fn open_project(&self, path: &str) -> u64 {
        guard(|| self.0.open_project(Path::new(path))).unwrap_or(0)
    }

    fn recover(&self, path: &str) -> u64 {
        guard(|| self.0.recover(Path::new(path))).unwrap_or(0)
    }

    fn save_as(&self, path: &str) -> u64 {
        guard(|| self.0.save_as(Path::new(path))).unwrap_or(0)
    }

    fn project_path(&self) -> String {
        guard(|| self.0.store().path().to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn is_temporary(&self) -> bool {
        guard(|| self.0.store().is_temporary()).unwrap_or(true)
    }

    fn leftovers(&self) -> Vec<String> {
        guard(|| self.0.leftovers().iter().map(|path| path.to_string_lossy().into_owned()).collect()).unwrap_or_default()
    }

    fn discard_leftovers(&self) {
        let _ = guard(|| self.0.discard_leftovers());
    }

    fn export_certificate(&self, path: &str) -> Result<(), String> {
        guarded(|| self.0.export_certificate(Path::new(path)))
    }

    fn open_browser(&self, path: &str) -> Result<(), String> {
        guarded(|| self.0.open_browser(Some(path).filter(|path| !path.is_empty()).map(Path::new)))
    }

    fn add_samples(&self, rows: u32) {
        let _ = guard(|| self.0.block_on(sample::fill(&self.0.store(), rows as usize)));
    }
}

fn row_item(row: Row) -> RowItem {
    RowItem {
        id: row.id,
        url: row.url(),
        host: row.host,
        method: row.method,
        target: row.target,
        params: row.params,
        edited: row.edited,
        status: row.status.unwrap_or(0),
        length: row.length,
        mime: row.mime,
        title: row.title,
        notes: row.notes,
        color: row.color,
        tls_version: row.tls_version,
        ip: row.ip,
        started_ms: row.started_ms,
        duration_ms: row.duration_ms.map_or(-1, i64::from),
        state: match row.state {
            State::Running => StateItem::Running,
            State::Done => StateItem::Done,
            State::Aborted => StateItem::Aborted,
            State::Failed => StateItem::Failed,
        },
        error: row.error.unwrap_or_default(),
        verify_error: row.verify_error.unwrap_or_default(),
    }
}

fn event_item(event: Event) -> EventItem {
    let mut item = EventItem {
        kind: EventKind::ViewChanged,
        number: 0,
        text: String::new(),
        response: false,
        temporary: false,
        head: Vec::new(),
        body: Vec::new(),
        pretty: Vec::new(),
        listeners: Vec::new(),
    };
    match event {
        Event::ViewChanged { count } => item.number = count,
        Event::RowChanged(id) => {
            item.kind = EventKind::RowChanged;
            item.number = id;
        }
        Event::Listening(results) => {
            item.kind = EventKind::Listening;
            item.listeners = results
                .into_iter()
                .map(|result| {
                    let address = result.bound.as_ref().unwrap_or(&result.wanted);
                    ListenItem { address: address.ip().to_string(), port: address.port(), error: result.bound.err().unwrap_or_default() }
                })
                .collect();
        }
        Event::StoreProblem(text) => {
            item.kind = EventKind::StoreProblem;
            item.text = text;
        }
        Event::StoreSolved => item.kind = EventKind::StoreSolved,
        Event::FilterFailed(text) => {
            item.kind = EventKind::FilterFailed;
            item.text = text;
        }
        Event::MessageReady { request, side, view } => {
            let MessageView { head, body, pretty, note } = view;
            item.kind = EventKind::MessageReady;
            item.number = request;
            item.response = side == Side::Response;
            (item.head, item.body, item.pretty, item.text) = (head, body, pretty, note);
        }
        Event::ProjectOpened { request, path, temporary } => {
            item.kind = EventKind::ProjectOpened;
            item.number = request;
            item.text = path.to_string_lossy().into_owned();
            item.temporary = temporary;
        }
        Event::Failed { request, text } => {
            item.kind = EventKind::Failed;
            item.number = request;
            item.text = text;
        }
    }
    item
}
