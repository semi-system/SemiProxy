//! The only door between Rust and C++. Converts types and stops panics; holds no logic.

use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use cxx::UniquePtr;
use semi_core::browser::find_browsers as all_browsers;
use semi_core::codec::Codec;
use semi_core::compare::{Difference, Span, Unit};
use semi_core::engine::{Engine, Event, MessageView, Table};
use semi_core::filter::{Column, Filter, Sort};
use semi_core::intruder::attack::Kind;
use semi_core::intruder::lists;
use semi_core::intruder::payloads::PayloadSet;
use semi_core::intruder::runner::{self, AttackInfo, Config, Phase, ResultColumn, ResultRow};
use semi_core::intruder::template;
use semi_core::proxy::intercept::{Held, InterceptConfig, Verdict};
use semi_core::proxy::upstream::{Upstream, UpstreamKind};
use semi_core::repeater::Tab;
use semi_core::replace::Rules;
use semi_core::sample;
use semi_core::scope::{Scope, ScopeRule};
use semi_core::sender::{Redirects, SendOptions, Target};
use semi_core::site;
use semi_core::store::{Row, Side, State, Version};
use semi_core::websocket::{FrameKind, WsFilter, WsRow};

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
        in_scope: bool,
        column: ColumnItem,
        descending: bool,
        /// Only this address and what is below it, or everything if it is empty.
        under: String,
    }

    /// The table of the history, or the one of the site map.
    enum TableItem {
        History,
        SiteMap,
    }

    enum FrameKindItem {
        Text,
        Binary,
        Close,
        Ping,
        Pong,
    }

    /// A message of a WebSocket.
    struct FrameItem {
        id: u64,
        exchange: u64,
        url: String,
        outgoing: bool,
        kind: FrameKindItem,
        length: u64,
        time_ms: i64,
    }

    struct SiteItem {
        name: String,
        url: String,
        has_children: bool,
        requested: bool,
    }

    enum EventKind {
        ViewChanged,
        SiteChanged,
        FramesChanged,
        RowChanged,
        Listening,
        StoreProblem,
        StoreSolved,
        FilterFailed,
        HeldChanged,
        RepeaterDone,
        AttackChanged,
        MessageReady,
        RepeaterTabAdded,
        AiCalled,
        Compared,
        ProjectOpened,
        Failed,
    }

    struct EventItem {
        kind: EventKind,
        table: TableItem,
        /// Whether the site map is another one.
        remade: bool,
        /// How many rows, which row, which request, or which tab.
        number: u64,
        /// The new entry of a tab.
        entry: u64,
        /// What went wrong, or the file of the project.
        text: String,
        response: bool,
        /// Whether there is an original and an edited version of the message.
        versions: bool,
        temporary: bool,
        head: Vec<u8>,
        body: Vec<u8>,
        pretty: Vec<u8>,
        listeners: Vec<ListenItem>,
        spans: Vec<SpanItem>,
        /// What an AI has done.
        tool: String,
        detail: String,
    }

    enum DifferenceItem {
        Same,
        Changed,
        Removed,
        Added,
    }

    /// The same place in both texts, with where it ends. It begins where the one before ends.
    struct SpanItem {
        difference: DifferenceItem,
        left_end: u64,
        right_end: u64,
    }

    struct ListenItem {
        /// Where it listens, or should.
        address: String,
        port: u16,
        /// Empty if it does.
        error: String,
    }

    /// Another proxy on the way to the servers.
    struct UpstreamItem {
        /// Empty if there is none.
        host: String,
        port: u16,
        socks: bool,
        user: String,
        password: String,
        /// Hosts that are reached without it.
        except: Vec<String>,
    }

    struct BrowserItem {
        name: String,
        path: String,
    }

    /// Which messages wait in Intercept.
    struct InterceptItem {
        enabled: bool,
        responses: bool,
        in_scope_only: bool,
        skip_static: bool,
    }

    struct HeldItem {
        id: u64,
        exchange: u64,
        response: bool,
        method: String,
        url: String,
        /// 0 for a request.
        status: u16,
        length: u64,
        since_ms: i64,
    }

    struct ScopeItem {
        enabled: bool,
        include: bool,
        text: String,
        regex: bool,
    }

    struct TargetItem {
        host: String,
        port: u16,
        tls: bool,
        /// Whether the TLS handshake names something else than the host. Then `sni` may be empty for nothing at all.
        other_sni: bool,
        sni: String,
    }

    struct TabItem {
        id: u64,
        name: String,
        target: TargetItem,
        request: Vec<u8>,
    }

    struct EntryItem {
        id: u64,
        target: TargetItem,
        /// 0 without an answer.
        status: u16,
        length: u64,
        tls_version: String,
        ip: String,
        total_ms: u32,
        redirects: u32,
        problem: String,
        sent_ms: i64,
    }

    enum RedirectItem {
        Never,
        SameHost,
        InScope,
        Always,
    }

    struct SendItem {
        update_length: bool,
        close_connection: bool,
        redirects: RedirectItem,
    }

    struct IntruderItem {
        id: u64,
        name: String,
        /// JSON, as `semi_core::intruder::runner::Config` reads and writes it.
        config: String,
    }

    enum PhaseItem {
        Running,
        Paused,
        Done,
        Stopped,
    }

    struct AttackItem {
        id: u64,
        name: String,
        phase: PhaseItem,
        /// -1 if it cannot be counted.
        total: i64,
        sent: u64,
        failed: u64,
        started_ms: i64,
        problem: String,
        config: String,
    }

    struct ResultItem {
        number: u64,
        /// -1 if it is not a sniper.
        position: i32,
        payloads: Vec<String>,
        status: u16,
        length: u64,
        duration_ms: u32,
        /// -1 without an answer.
        first_byte_ms: i64,
        error: String,
        matches: Vec<bool>,
        extracts: Vec<String>,
    }

    /// The columns of the results that can be sorted by.
    enum ResultColumnItem {
        Number,
        Payload,
        Position,
        Status,
        Length,
        Duration,
        FirstByte,
        Error,
        Matches,
        Extracts,
    }

    enum CodecItem {
        Url,
        UrlAll,
        Html,
        Base64,
        Hex,
        Gzip,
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
        fn set_view(self: &Core, table: TableItem, filter: FilterItem);
        fn site_children(self: &Core, names: Vec<String>, in_scope_only: bool) -> Vec<SiteItem>;
        fn frames_filter(self: &Core, text: &str, in_scope: bool);
        fn frames_page(self: &Core, from: u64, count: u32) -> Vec<FrameItem>;
        fn load_frame(self: &Core, id: u64) -> u64;
        fn page(self: &Core, table: TableItem, from: u64, count: u32) -> Vec<RowItem>;
        /// How many rows there are without a filter.
        fn total(self: &Core) -> u64;
        /// -1 if the row is not in the view.
        fn position(self: &Core, table: TableItem, id: u64) -> i64;
        /// `edited` is the message as it was passed on, if it was changed.
        fn load_message(self: &Core, id: u64, response: bool, edited: bool) -> u64;
        fn annotate(self: &Core, id: u64, notes: &str, color: u8);
        fn copy_as_curl(self: &Core, id: u64) -> Result<String>;
        fn listen(self: &Core, addresses: Vec<String>) -> Result<()>;
        fn set_passthrough(self: &Core, hosts: Vec<String>);
        fn set_servers(self: &Core, http2: bool, upstream: UpstreamItem);
        /// Lets an AI on this computer in, from now on with these rights.
        fn ai_start(self: &Core, port: u16, token: &str, send: bool, hide: bool) -> Result<()>;
        fn ai_stop(self: &Core);
        fn ai_token() -> String;
        /// Talks through the input and output of this program until its input ends. `folder` is the one with the data of SemiProxy.
        fn ai_bridge(folder: &str) -> Result<()>;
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
        fn configure_intercept(self: &Core, config: InterceptItem);
        fn held(self: &Core) -> Vec<HeldItem>;
        fn held_content(self: &Core, id: u64) -> Vec<u8>;
        /// `edited` only counts if it is `changed`.
        fn forward(self: &Core, id: u64, changed: bool, edited: &[u8], hold_response: bool);
        fn drop_held(self: &Core, id: u64);
        fn forward_all(self: &Core);

        fn scope(self: &Core) -> Vec<ScopeItem>;
        fn set_scope(self: &Core, rules: Vec<ScopeItem>);
        /// What is wrong with a rule, or nothing.
        fn scope_problem(rule: ScopeItem) -> String;
        /// `Rules` as JSON.
        fn replace_rules(self: &Core) -> String;
        fn set_replace_rules(self: &Core, rules: &str);
        /// Why the first of these rules that does nothing does nothing.
        fn replace_problem(rules: &str) -> String;
        fn in_scope(self: &Core, url: &str) -> bool;

        fn repeater_tabs(self: &Core) -> Vec<TabItem>;
        /// Without a name it gets the next number.
        fn repeater_add(self: &Core, name: &str, target: TargetItem, request: &[u8]) -> Result<u64>;
        fn repeater_from(self: &Core, id: u64, edited: bool) -> Result<u64>;
        fn repeater_save(self: &Core, tab: &TabItem) -> Result<()>;
        fn repeater_close(self: &Core, tab: u64) -> Result<()>;
        fn repeater_send(self: &Core, tab: &TabItem, options: SendItem);
        fn repeater_cancel(self: &Core, tab: u64);
        fn repeater_entries(self: &Core, tab: u64) -> Vec<u64>;
        fn repeater_entry(self: &Core, id: u64) -> Result<EntryItem>;
        fn load_entry(self: &Core, id: u64, response: bool) -> u64;

        fn intruder_tabs(self: &Core) -> Vec<IntruderItem>;
        /// Without a name it gets the next number.
        fn intruder_add(self: &Core, name: &str, config: &str) -> Result<u64>;
        fn intruder_from(self: &Core, id: u64, edited: bool) -> Result<u64>;
        fn intruder_save(self: &Core, tab: &IntruderItem) -> Result<()>;
        fn intruder_close(self: &Core, id: u64) -> Result<()>;
        /// How many requests it will send, or -1 if that cannot be counted. Fails if it cannot start.
        fn intruder_check(config: &str) -> Result<i64>;
        /// How many payloads a set has, or -1 if that cannot be counted.
        fn payload_count(set: &str) -> Result<i64>;
        fn list_names() -> Vec<String>;
        fn list_items(name: &str) -> Vec<String>;
        /// For a request that may be worth attacking. Marks are set by themselves.
        fn intruder_config(target: TargetItem, request: &[u8]) -> String;
        fn auto_mark(request: &[u8]) -> Vec<u8>;
        fn clear_marks(request: &[u8]) -> Vec<u8>;
        fn hash_names() -> Vec<String>;
        /// In hex, or nothing if the name is not known.
        fn hash(name: &str, bytes: &[u8]) -> String;
        /// Undoes whatever `bytes` seems to be written in. Tells which it was, or fails if it is nothing that can be told.
        fn guess(bytes: &[u8], codec: &mut CodecItem) -> Result<Vec<u8>>;
        fn compare(self: &Core, left: &[u8], right: &[u8], words: bool) -> u64;

        fn attack_start(self: &Core, name: &str, config: &str) -> Result<u64>;
        fn attack_set_phase(self: &Core, id: u64, phase: PhaseItem);
        fn attacks(self: &Core) -> Vec<AttackItem>;
        fn attack(self: &Core, id: u64) -> Result<AttackItem>;
        fn attack_open(self: &Core, id: u64) -> Result<()>;
        fn attack_close(self: &Core, id: u64);
        fn attack_delete(self: &Core, id: u64) -> Result<()>;
        fn attack_view(self: &Core, id: u64, column: ResultColumnItem, index: u32, descending: bool, text: &str);
        fn attack_count(self: &Core, id: u64) -> u64;
        fn attack_page(self: &Core, id: u64, from: u64, count: u32) -> Vec<ResultItem>;
        fn load_result(self: &Core, id: u64, number: u64, response: bool) -> u64;

        fn encode(codec: CodecItem, bytes: &[u8]) -> Vec<u8>;
        fn decode(codec: CodecItem, bytes: &[u8]) -> Result<Vec<u8>>;

        /// Made-up rows, to look at and to test with.
        fn add_samples(self: &Core, rows: u32);
    }
}

use ffi::{
    AttackItem, BrowserItem, CodecItem, ColumnItem, DifferenceItem, EntryItem, EventItem, EventKind, FilterItem, FrameItem, FrameKindItem,
    HeldItem, InterceptItem, IntruderItem, ListenItem, PhaseItem, RedirectItem, ResultColumnItem, ResultItem, RowItem, ScopeItem, SendItem,
    SiteItem, SpanItem, StateItem, TabItem, TableItem, TargetItem, UpstreamItem,
};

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

/// The engine, and the server for an AI if it is on.
struct Core(Arc<Engine>, Mutex<Option<semi_mcp::Server>>, PathBuf);

impl Drop for Core {
    fn drop(&mut self) {
        // It uses the engine, which has to be the last to go.
        drop(self.1.get_mut().unwrap_or_else(PoisonError::into_inner).take());
    }
}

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
    semi_mcp::forget_place(Path::new(folder));
    guarded(|| Engine::start(Path::new(folder), Arc::new(move || waker.wake())))
        .map(|engine| Box::new(Core(Arc::new(engine), Mutex::default(), PathBuf::from(folder))))
}

impl Core {
    fn poll(&self) -> Vec<EventItem> {
        guard(|| self.0.poll().into_iter().map(event_item).collect()).unwrap_or_default()
    }

    fn frames_filter(&self, text: &str, in_scope: bool) {
        let _ = guard(|| self.0.frames_filter(WsFilter { text: text.to_owned(), in_scope }));
    }

    fn frames_page(&self, from: u64, count: u32) -> Vec<FrameItem> {
        guard(|| self.0.frames_page(from, count).into_iter().map(frame_item).collect()).unwrap_or_default()
    }

    fn load_frame(&self, id: u64) -> u64 {
        guard(|| self.0.load_frame(id)).unwrap_or(0)
    }

    fn site_children(&self, names: Vec<String>, in_scope_only: bool) -> Vec<SiteItem> {
        let item = |item: site::SiteItem| {
            let site::SiteItem { name, url, has_children, requested } = item;
            SiteItem { name, url, has_children, requested }
        };
        guard(|| self.0.site_children(&names, in_scope_only).into_iter().map(item).collect()).unwrap_or_default()
    }

    fn set_view(&self, shown: TableItem, filter: FilterItem) {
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
        let FilterItem { text, regex, bodies, statuses, mimes, in_scope, under, .. } = filter;
        let _ = guard(|| self.0.set_view(table(shown), Filter { text, regex, bodies, statuses, mimes, in_scope, under }, sort));
    }

    fn page(&self, shown: TableItem, from: u64, count: u32) -> Vec<RowItem> {
        guard(|| self.0.page(table(shown), from, count).into_iter().map(row_item).collect()).unwrap_or_default()
    }

    fn total(&self) -> u64 {
        guard(|| self.0.store().count()).unwrap_or(0)
    }

    fn position(&self, shown: TableItem, id: u64) -> i64 {
        guard(|| self.0.position(table(shown), id)).ok().flatten().and_then(|at| i64::try_from(at).ok()).unwrap_or(-1)
    }

    fn load_message(&self, id: u64, response: bool, edited: bool) -> u64 {
        guard(|| self.0.load_version(id, side(response), version(edited))).unwrap_or(0)
    }

    fn compare(&self, left: &[u8], right: &[u8], words: bool) -> u64 {
        let unit = if words { Unit::Words } else { Unit::Bytes };
        guard(|| self.0.compare(left.to_vec(), right.to_vec(), unit)).unwrap_or(0)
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

    fn ai_start(&self, port: u16, token: &str, send: bool, hide: bool) -> Result<(), String> {
        guarded(|| {
            let mut server = self.1.lock().unwrap_or_else(PoisonError::into_inner);
            // It may be the one that has the port.
            drop(server.take());
            *server = Some(semi_mcp::Server::start(&self.0, &self.2, port, token, semi_mcp::Rights { send, hide })?);
            Ok::<_, String>(())
        })
    }

    fn ai_stop(&self) {
        let _ = guard(|| drop(self.1.lock().unwrap_or_else(PoisonError::into_inner).take()));
    }

    fn set_servers(&self, http2: bool, upstream: UpstreamItem) {
        let UpstreamItem { host, port, socks, user, password, except } = upstream;
        let kind = if socks { UpstreamKind::Socks5 } else { UpstreamKind::Http };
        let route = (!host.is_empty()).then(|| Arc::new(Upstream { kind, host, port, user, password, except }));
        let _ = guard(|| self.0.set_servers(http2, route));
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

    fn configure_intercept(&self, config: InterceptItem) {
        let InterceptItem { enabled, responses, in_scope_only, skip_static } = config;
        let _ = guard(|| self.0.interceptor().configure(InterceptConfig { enabled, responses, in_scope_only, skip_static }));
    }

    fn held(&self) -> Vec<HeldItem> {
        let item = |held: Held| HeldItem {
            id: held.id,
            exchange: held.exchange,
            response: held.side == Side::Response,
            method: held.method,
            url: held.url,
            status: held.status.unwrap_or(0),
            length: held.length,
            since_ms: held.since_ms,
        };
        guard(|| self.0.interceptor().held().into_iter().map(item).collect()).unwrap_or_default()
    }

    fn held_content(&self, id: u64) -> Vec<u8> {
        guard(|| self.0.interceptor().content(id)).ok().flatten().unwrap_or_default()
    }

    fn forward(&self, id: u64, changed: bool, edited: &[u8], hold_response: bool) {
        let verdict = Verdict::Forward { edited: changed.then(|| edited.to_vec()), hold_response };
        let _ = guard(|| self.0.interceptor().answer(id, verdict));
    }

    fn drop_held(&self, id: u64) {
        let _ = guard(|| self.0.interceptor().answer(id, Verdict::Drop));
    }

    fn forward_all(&self) {
        let _ = guard(|| self.0.interceptor().forward_all());
    }

    fn scope(&self) -> Vec<ScopeItem> {
        let item = |rule: ScopeRule| ScopeItem { enabled: rule.enabled, include: rule.include, text: rule.text, regex: rule.regex };
        guard(|| self.0.scope().rules.into_iter().map(item).collect()).unwrap_or_default()
    }

    fn set_scope(&self, rules: Vec<ScopeItem>) {
        let _ = guard(|| self.0.set_scope(Scope { rules: rules.into_iter().map(scope_rule).collect() }));
    }

    fn replace_rules(&self) -> String {
        guard(|| self.0.replace_rules().to_json()).unwrap_or_default()
    }

    fn set_replace_rules(&self, rules: &str) {
        let _ = guard(|| Rules::from_json(rules).map(|rules| self.0.set_replace_rules(rules)));
    }

    fn in_scope(&self, url: &str) -> bool {
        guard(|| self.0.scope().contains(url)).unwrap_or(false)
    }

    fn repeater_tabs(&self) -> Vec<TabItem> {
        let item = |tab: Tab| TabItem { id: tab.id, name: tab.name, target: target_item(tab.target), request: tab.request };
        guard(|| self.0.repeater_tabs().into_iter().map(item).collect()).unwrap_or_default()
    }

    fn repeater_add(&self, name: &str, target: TargetItem, request: &[u8]) -> Result<u64, String> {
        guarded(|| self.0.repeater_add(Some(name).filter(|name| !name.is_empty()), &target_of(&target), request))
    }

    fn repeater_from(&self, id: u64, edited: bool) -> Result<u64, String> {
        guarded(|| self.0.repeater_from(id, version(edited)))
    }

    fn repeater_save(&self, tab: &TabItem) -> Result<(), String> {
        guarded(|| self.0.repeater_save(tab.id, &tab.name, &target_of(&tab.target), &tab.request))
    }

    fn repeater_close(&self, tab: u64) -> Result<(), String> {
        guarded(|| self.0.repeater_close(tab))
    }

    fn repeater_send(&self, tab: &TabItem, options: SendItem) {
        let redirects = match options.redirects {
            RedirectItem::SameHost => Redirects::SameHost,
            RedirectItem::InScope => Redirects::InScope,
            RedirectItem::Always => Redirects::Always,
            _ => Redirects::Never,
        };
        let options = SendOptions {
            update_length: options.update_length,
            close_connection: options.close_connection,
            redirects,
            ..SendOptions::default()
        };
        let _ = guard(|| self.0.repeater_send(tab.id, &target_of(&tab.target), &tab.request, &options));
    }

    fn repeater_cancel(&self, tab: u64) {
        let _ = guard(|| self.0.repeater_cancel(tab));
    }

    fn repeater_entries(&self, tab: u64) -> Vec<u64> {
        guard(|| self.0.repeater_entries(tab)).unwrap_or_default()
    }

    fn repeater_entry(&self, id: u64) -> Result<EntryItem, String> {
        let entry = guard(|| self.0.repeater_entry(id))?.ok_or("The entry is gone")?;
        Ok(EntryItem {
            id: entry.id,
            target: target_item(entry.target),
            status: entry.status.unwrap_or(0),
            length: entry.length,
            tls_version: entry.tls_version,
            ip: entry.ip,
            total_ms: entry.total_ms,
            redirects: entry.redirects,
            problem: entry.problem.unwrap_or_default(),
            sent_ms: entry.sent_ms,
        })
    }

    fn load_entry(&self, id: u64, response: bool) -> u64 {
        guard(|| self.0.load_entry(id, side(response))).unwrap_or(0)
    }

    fn intruder_tabs(&self) -> Vec<IntruderItem> {
        let item = |tab: runner::Tab| IntruderItem { id: tab.id, name: tab.name, config: tab.config.to_json() };
        guard(|| self.0.intruder_tabs().into_iter().map(item).collect()).unwrap_or_default()
    }

    fn intruder_add(&self, name: &str, config: &str) -> Result<u64, String> {
        let config = Config::from_json(config)?;
        guarded(|| self.0.intruder_add(Some(name).filter(|name| !name.is_empty()), &config))
    }

    fn intruder_from(&self, id: u64, edited: bool) -> Result<u64, String> {
        guarded(|| self.0.intruder_from(id, version(edited)))
    }

    fn intruder_save(&self, tab: &IntruderItem) -> Result<(), String> {
        let config = Config::from_json(&tab.config)?;
        guarded(|| self.0.intruder_save(tab.id, &tab.name, &config))
    }

    fn intruder_close(&self, id: u64) -> Result<(), String> {
        guarded(|| self.0.intruder_close(id))
    }

    fn attack_start(&self, name: &str, config: &str) -> Result<u64, String> {
        let config = Config::from_json(config)?;
        guarded(|| self.0.attack_start(name, &config))
    }

    fn attack_set_phase(&self, id: u64, phase: PhaseItem) {
        let phase = match phase {
            PhaseItem::Running => Phase::Running,
            PhaseItem::Paused => Phase::Paused,
            _ => Phase::Stopped,
        };
        let _ = guard(|| self.0.attack_set_phase(id, phase));
    }

    fn attacks(&self) -> Vec<AttackItem> {
        guard(|| self.0.attacks().into_iter().map(attack_item).collect()).unwrap_or_default()
    }

    fn attack(&self, id: u64) -> Result<AttackItem, String> {
        guard(|| self.0.attack(id))?.map(attack_item).ok_or_else(|| "The attack is gone".to_owned())
    }

    fn attack_open(&self, id: u64) -> Result<(), String> {
        guarded(|| self.0.attack_open(id))
    }

    fn attack_close(&self, id: u64) {
        let _ = guard(|| self.0.attack_close(id));
    }

    fn attack_delete(&self, id: u64) -> Result<(), String> {
        guarded(|| self.0.attack_delete(id))
    }

    fn attack_view(&self, id: u64, column: ResultColumnItem, index: u32, descending: bool, text: &str) {
        let index = usize::try_from(index).unwrap_or(0);
        let column = match column {
            ResultColumnItem::Payload => ResultColumn::Payload(index),
            ResultColumnItem::Position => ResultColumn::Position,
            ResultColumnItem::Status => ResultColumn::Status,
            ResultColumnItem::Length => ResultColumn::Length,
            ResultColumnItem::Duration => ResultColumn::Duration,
            ResultColumnItem::FirstByte => ResultColumn::FirstByte,
            ResultColumnItem::Error => ResultColumn::Error,
            ResultColumnItem::Matches => ResultColumn::Matches(index),
            ResultColumnItem::Extracts => ResultColumn::Extracts(index),
            _ => ResultColumn::Number,
        };
        let _ = guard(|| self.0.attack_view(id, column, descending, text));
    }

    fn attack_count(&self, id: u64) -> u64 {
        guard(|| self.0.attack_count(id)).unwrap_or(0)
    }

    fn attack_page(&self, id: u64, from: u64, count: u32) -> Vec<ResultItem> {
        guard(|| self.0.attack_page(id, from, count).into_iter().map(result_item).collect()).unwrap_or_default()
    }

    fn load_result(&self, id: u64, number: u64, response: bool) -> u64 {
        guard(|| self.0.load_result(id, number, side(response))).unwrap_or(0)
    }

    fn add_samples(&self, rows: u32) {
        let _ = guard(|| self.0.block_on(sample::fill(&self.0.store(), rows as usize)));
    }
}

fn side(response: bool) -> Side {
    if response { Side::Response } else { Side::Request }
}

fn version(edited: bool) -> Version {
    if edited { Version::Edited } else { Version::Original }
}

fn scope_rule(rule: ScopeItem) -> ScopeRule {
    ScopeRule { enabled: rule.enabled, include: rule.include, text: rule.text, regex: rule.regex }
}

fn replace_problem(rules: &str) -> String {
    let problem = || Some(Rules::from_json(rules)?.problems().into_iter().next()?.1);
    guard(problem).ok().flatten().unwrap_or_default()
}

fn scope_problem(rule: ScopeItem) -> String {
    guard(|| Scope { rules: vec![scope_rule(rule)] }.problems().pop().map(|(_, problem)| problem)).ok().flatten().unwrap_or_default()
}

fn target_item(target: Target) -> TargetItem {
    let other_sni = target.sni.is_some();
    TargetItem { host: target.host, port: target.port, tls: target.tls, other_sni, sni: target.sni.unwrap_or_default() }
}

fn target_of(item: &TargetItem) -> Target {
    Target { host: item.host.clone(), port: item.port, tls: item.tls, sni: item.other_sni.then(|| item.sni.clone()) }
}

fn codec(item: CodecItem) -> Codec {
    match item {
        CodecItem::UrlAll => Codec::UrlAll,
        CodecItem::Html => Codec::Html,
        CodecItem::Base64 => Codec::Base64,
        CodecItem::Hex => Codec::Hex,
        CodecItem::Gzip => Codec::Gzip,
        _ => Codec::Url,
    }
}

fn encode(item: CodecItem, bytes: &[u8]) -> Vec<u8> {
    guard(|| semi_core::codec::encode(codec(item), bytes)).unwrap_or_default()
}

fn decode(item: CodecItem, bytes: &[u8]) -> Result<Vec<u8>, String> {
    guarded(|| semi_core::codec::decode(codec(item), bytes))
}

fn attack_item(info: AttackInfo) -> AttackItem {
    AttackItem {
        id: info.id,
        name: info.name,
        phase: match info.phase {
            Phase::Running => PhaseItem::Running,
            Phase::Paused => PhaseItem::Paused,
            Phase::Done => PhaseItem::Done,
            Phase::Stopped => PhaseItem::Stopped,
        },
        total: info.total.and_then(|total| i64::try_from(total).ok()).unwrap_or(-1),
        sent: info.sent,
        failed: info.failed,
        started_ms: info.started_ms,
        problem: info.problem.unwrap_or_default(),
        config: info.config.to_json(),
    }
}

fn result_item(row: ResultRow) -> ResultItem {
    ResultItem {
        number: row.number,
        position: row.position.and_then(|position| i32::try_from(position).ok()).unwrap_or(-1),
        payloads: row.payloads,
        status: row.status.unwrap_or(0),
        length: row.length,
        duration_ms: row.duration_ms,
        first_byte_ms: row.first_byte_ms.map_or(-1, i64::from),
        error: row.error.unwrap_or_default(),
        matches: row.matches,
        extracts: row.extracts,
    }
}

fn intruder_check(config: &str) -> Result<i64, String> {
    let config = Config::from_json(config)?;
    Ok(guarded(|| config.check())?.and_then(|total| i64::try_from(total).ok()).unwrap_or(-1))
}

fn payload_count(set: &str) -> Result<i64, String> {
    let set: PayloadSet = PayloadSet::from_json(set)?;
    Ok(guarded(|| set.count())?.and_then(|count| i64::try_from(count).ok()).unwrap_or(-1))
}

fn list_names() -> Vec<String> {
    lists::names().map(str::to_owned).collect()
}

fn list_items(name: &str) -> Vec<String> {
    lists::items(name).into_iter().map(str::to_owned).collect()
}

fn intruder_config(target: TargetItem, request: &[u8]) -> String {
    Config::new(target_of(&target), template::auto_mark(request), Kind::Sniper, vec![PayloadSet::usual()]).to_json()
}

fn auto_mark(request: &[u8]) -> Vec<u8> {
    guard(|| template::auto_mark(request)).unwrap_or_else(|_| request.to_vec())
}

fn clear_marks(request: &[u8]) -> Vec<u8> {
    guard(|| template::clear_marks(request)).unwrap_or_else(|_| request.to_vec())
}

fn ai_token() -> String {
    semi_mcp::new_token()
}

fn ai_bridge(folder: &str) -> Result<(), String> {
    guarded(|| semi_mcp::bridge::run(Path::new(folder), std::io::stdin().lock(), std::io::stdout().lock()))
}

fn hash(name: &str, bytes: &[u8]) -> String {
    guard(|| semi_core::codec::hashes(name, bytes)).ok().flatten().unwrap_or_default()
}

fn guess(bytes: &[u8], item: &mut CodecItem) -> Result<Vec<u8>, String> {
    let (codec, decoded) = guard(|| semi_core::codec::guess(bytes))?.ok_or("This does not look like something that was encoded")?;
    *item = match codec {
        Codec::Url => CodecItem::Url,
        Codec::UrlAll => CodecItem::UrlAll,
        Codec::Html => CodecItem::Html,
        Codec::Base64 => CodecItem::Base64,
        Codec::Hex => CodecItem::Hex,
        Codec::Gzip => CodecItem::Gzip,
    };
    Ok(decoded)
}

fn hash_names() -> Vec<String> {
    semi_core::codec::hash_names().iter().map(|name| (*name).to_owned()).collect()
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

fn table(item: TableItem) -> Table {
    if item == TableItem::SiteMap { Table::SiteMap } else { Table::History }
}

fn table_item(table: Table) -> TableItem {
    match table {
        Table::History => TableItem::History,
        Table::SiteMap => TableItem::SiteMap,
    }
}

fn frame_item(row: WsRow) -> FrameItem {
    let kind = match row.kind {
        FrameKind::Text => FrameKindItem::Text,
        FrameKind::Binary => FrameKindItem::Binary,
        FrameKind::Close => FrameKindItem::Close,
        FrameKind::Ping => FrameKindItem::Ping,
        FrameKind::Pong => FrameKindItem::Pong,
    };
    FrameItem { id: row.id, exchange: row.exchange, url: row.url, outgoing: row.outgoing, kind, length: row.length, time_ms: row.time_ms }
}

fn span_item(span: Span) -> SpanItem {
    let difference = match span.difference {
        Difference::Same => DifferenceItem::Same,
        Difference::Changed => DifferenceItem::Changed,
        Difference::Removed => DifferenceItem::Removed,
        Difference::Added => DifferenceItem::Added,
    };
    SpanItem { difference, left_end: span.left.end as u64, right_end: span.right.end as u64 }
}

fn event_item(event: Event) -> EventItem {
    let mut item = EventItem {
        kind: EventKind::ViewChanged,
        table: TableItem::History,
        remade: false,
        number: 0,
        entry: 0,
        text: String::new(),
        response: false,
        versions: false,
        temporary: false,
        head: Vec::new(),
        body: Vec::new(),
        pretty: Vec::new(),
        listeners: Vec::new(),
        spans: Vec::new(),
        tool: String::new(),
        detail: String::new(),
    };
    match event {
        Event::ViewChanged { table, count } => {
            item.table = table_item(table);
            item.number = count;
        }
        Event::FramesChanged { count } => {
            item.kind = EventKind::FramesChanged;
            item.number = count;
        }
        Event::SiteChanged { remade } => {
            item.kind = EventKind::SiteChanged;
            item.remade = remade;
        }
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
        Event::FilterFailed(table, text) => {
            item.table = table_item(table);
            item.kind = EventKind::FilterFailed;
            item.text = text;
        }
        Event::HeldChanged => item.kind = EventKind::HeldChanged,
        Event::AttackChanged(id) => {
            item.kind = EventKind::AttackChanged;
            item.number = id;
        }
        Event::RepeaterDone { tab, entry } => {
            item.kind = EventKind::RepeaterDone;
            item.number = tab;
            item.entry = entry;
        }
        Event::MessageReady { request, side, view } => {
            let MessageView { head, body, pretty, note, versions } = view;
            item.versions = versions;
            item.kind = EventKind::MessageReady;
            item.number = request;
            item.response = side == Side::Response;
            (item.head, item.body, item.pretty, item.text) = (head, body, pretty, note);
        }
        Event::RepeaterTabAdded(tab) => {
            item.kind = EventKind::RepeaterTabAdded;
            item.number = tab;
        }
        Event::AiCalled { tool, detail, problem } => {
            item.kind = EventKind::AiCalled;
            (item.tool, item.detail) = (tool, detail);
            item.text = problem.unwrap_or_default();
        }
        Event::Compared { request, spans } => {
            item.kind = EventKind::Compared;
            item.number = request;
            item.spans = spans.into_iter().map(span_item).collect();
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
