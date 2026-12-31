//! Puts everything together for the interface. Nothing here makes the interface wait for the network, and results come as events.

pub mod direct;

use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use semi_http::{Problem, decode_body, fit_length, message_parts, parse_head, pretty_body};
use tokio::runtime::{Handle, Runtime};
use tokio::sync::Notify;
use tokio::task::AbortHandle;

use crate::browser::{self, BrowserError};
use crate::ca::CertAuthority;
use crate::compare::{Span, Unit, compare};
use crate::curl::to_curl;
use crate::filter::{Cancel, Column, Filter, FilterError, Sort};
use crate::intruder::attack::Kind;
use crate::intruder::payloads::PayloadSet;
use crate::intruder::runner::{self, AttackInfo, Config, Phase, Progress, ResultColumn, ResultRow};
use crate::intruder::template::auto_mark;
use crate::now_ms;
use crate::proxy::intercept::Interceptor;
use crate::proxy::upstream::Route;
use crate::proxy::{ListenResult, Proxy, ProxyConfig, Services};
use crate::repeater::{self, Entry, Tab};
use crate::replace::Rules;
use crate::scope::Scope;
use crate::sender::{SendOptions, Target, send};
use crate::site::{Keeper, Site, SiteItem, SiteWork};
use crate::store::{Change, DEFAULT_BODY_LIMIT, Message, Row, Side, State, Store, StoreError, Version};
use crate::websocket::{self, WsFilter, WsRow, WsWork};

/// The interface is not woken more often than it can draw something new.
const WAKE_EVERY: Duration = Duration::from_millis(33);
/// In an order that is not the one of arrival, everything is sorted again for new rows, but not more often.
const SORT_EVERY: Duration = Duration::from_secs(1);
/// How much a compressed body may become to be shown.
const SHOWN: usize = 64 << 20;
/// People wait for it.
const COMPARE_WITHIN: Duration = Duration::from_secs(3);
const STOP_WITHIN: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Rows were added to the view or taken from it, or are in another order.
    ViewChanged {
        table: Table,
        count: u64,
    },
    /// There is more in the site map, or it is another one.
    SiteChanged {
        remade: bool,
    },
    /// This row shows something else now.
    RowChanged(u64),
    Listening(Vec<ListenResult>),
    /// Not everything can be written any more.
    StoreProblem(String),
    /// It can again, but what was lost in between is lost.
    StoreSolved,
    FilterFailed(Table, String),
    /// Messages of WebSockets were added to the table, or there are others in it.
    FramesChanged {
        count: u64,
        remade: bool,
    },
    /// Other messages wait in Intercept than before.
    HeldChanged,
    /// Something was sent, and is now the last entry of its tab. The entry is 0 if it could not be kept.
    RepeaterDone {
        tab: u64,
        entry: u64,
    },
    /// There is a new tab in the Repeater that the interface has not asked for.
    RepeaterTabAdded(u64),
    /// An AI has done something, which may have failed.
    AiCalled {
        tool: String,
        detail: String,
        problem: Option<String>,
    },
    /// An attack has new results, or has ended, or its results are in another order.
    AttackChanged(u64),
    MessageReady {
        request: u64,
        side: Side,
        view: MessageView,
    },
    /// What is different between two texts.
    Compared {
        request: u64,
        spans: Vec<Span>,
    },
    ProjectOpened {
        request: u64,
        path: PathBuf,
        temporary: bool,
    },
    Failed {
        request: u64,
        text: String,
    },
}

/// The tables with the rows of the project. Each has its own filter and order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    History,
    SiteMap,
}

const TABLES: [Table; 2] = [Table::History, Table::SiteMap];

/// A message in all the ways it is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageView {
    pub head: Vec<u8>,
    /// As it was sent.
    pub body: Vec<u8>,
    /// Not compressed, and with one value in a line if it is JSON.
    pub pretty: Vec<u8>,
    /// Why something is missing, or empty.
    pub note: String,
    /// Whether there are two versions of it: as it came, and as it was passed on.
    pub versions: bool,
}

pub struct Engine {
    shared: Arc<Shared>,
    runtime: Option<Runtime>,
    threads: Vec<JoinHandle<()>>,
}

struct Shared {
    folder: PathBuf,
    ca: Arc<CertAuthority>,
    interceptor: Arc<Interceptor>,
    handle: Handle,
    project: Mutex<Project>,
    /// Whoever holds it is the only one to change the project, until the one before is closed.
    changing: Mutex<()>,
    /// The number of the project that the interface has heard of. Until then its tabs are those of the one before.
    known: AtomicU64,
    /// Whoever holds it is the only one to start or stop the proxy.
    proxy: tokio::sync::Mutex<Option<Proxy>>,
    config: Mutex<ProxyConfig>,
    /// Where the proxy listens now.
    bound: Mutex<Option<SocketAddr>>,
    body_limit: AtomicU64,
    events: Arc<Events>,
    /// In the order of [`TABLES`].
    tables: [Shown; 2],
    site: Arc<Mutex<Site>>,
    site_work: mpsc::Sender<SiteWork>,
    /// The messages of WebSockets that are shown.
    frames: Arc<Mutex<Vec<u64>>>,
    frames_work: mpsc::Sender<WsWork>,
    frames_asked: Mutex<(WsFilter, Cancel)>,
    requests: AtomicU64,
    /// What the tabs of the repeater are waiting for.
    sending: Mutex<HashMap<u64, AbortHandle>>,
    /// The attacks that run, or whose results somebody looks at.
    attacks: Mutex<HashMap<u64, Arc<OpenAttack>>>,
}

/// A table, and the thread that keeps it.
struct Shown {
    view: Arc<View>,
    work: mpsc::Sender<Work>,
    asked: Mutex<(Filter, Sort)>,
}

struct Project {
    /// Tells it from those that were open before, which may still have something to say.
    number: u64,
    store: Arc<Store>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    /// Begins with a temporary project. `wake` is called from other threads when there are events.
    pub fn start(folder: &Path, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Engine, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|error| error.to_string())?;
        let ca = CertAuthority::load_or_create(folder).map_err(|error| error.to_string())?;
        let store = Arc::new(Store::create_temp(&folder.join("temporary")).map_err(|error| error.to_string())?);
        let events = Arc::new(Events { wake, handle: runtime.handle().clone(), waiting: Mutex::default() });
        let (site_work, site_queue) = mpsc::channel();
        let (frames_work, frames_queue) = mpsc::channel();
        let queues = TABLES.map(|_| mpsc::channel());
        let tables = [0, 1].map(|at: usize| Shown { view: Arc::default(), work: queues[at].0.clone(), asked: Mutex::default() });
        let shared = Arc::new(Shared {
            folder: folder.to_owned(),
            ca: Arc::new(ca),
            interceptor: Arc::default(),
            handle: runtime.handle().clone(),
            project: Mutex::new(Project { number: 0, store: store.clone() }),
            changing: Mutex::default(),
            known: AtomicU64::new(0),
            proxy: tokio::sync::Mutex::new(None),
            config: Mutex::default(),
            bound: Mutex::default(),
            body_limit: AtomicU64::new(DEFAULT_BODY_LIMIT),
            events: events.clone(),
            tables,
            site: Arc::default(),
            site_work,
            frames: Arc::default(),
            frames_work,
            frames_asked: Mutex::default(),
            requests: AtomicU64::new(1),
            sending: Mutex::default(),
            attacks: Mutex::default(),
        });
        shared.watch(&store, 0);
        let told = events.clone();
        shared.interceptor.observe(move || told.add(|waiting| waiting.held = true));
        let mut threads = Vec::new();
        for (table, (_, queue)) in TABLES.into_iter().zip(queues) {
            let mut viewer = Viewer {
                table,
                events: events.clone(),
                view: shared.tables[table as usize].view.clone(),
                project: 0,
                store: store.clone(),
                filter: Filter::default(),
                sort: Sort::default(),
                cancel: Cancel::default(),
                sort_at: None,
            };
            threads.push(std::thread::Builder::new().name("view".into()).spawn(move || viewer.run(&queue)));
        }
        let told = shared.events.clone();
        let changed = Box::new(move |count, remade| told.push(Event::FramesChanged { count, remade }));
        let keeper = websocket::Keeper { shown: shared.frames.clone(), project: 0, store: store.clone(), changed };
        threads.push(std::thread::Builder::new().name("websockets".into()).spawn(move || keeper.run(&frames_queue)));
        let changed = Box::new(move |remade| events.push(Event::SiteChanged { remade }));
        let keeper = Keeper { site: shared.site.clone(), project: 0, store, changed };
        threads.push(std::thread::Builder::new().name("site map".into()).spawn(move || keeper.run(&site_queue)));
        let threads = threads.into_iter().collect::<Result<_, _>>().map_err(|error| error.to_string())?;
        Ok(Engine { shared, runtime: Some(runtime), threads })
    }

    /// Everything that has happened since the last time.
    pub fn poll(&self) -> Vec<Event> {
        let events = self.shared.events.take();
        // From now on the interface means the tabs of this project.
        if events.iter().any(|event| matches!(event, Event::ProjectOpened { .. })) {
            self.shared.known.store(locked(&self.shared.project).number, Ordering::SeqCst);
        }
        events
    }

    /// The project whose tabs the interface shows. `None` while there is another one that it has not heard of.
    fn store_of_tabs(&self) -> Option<Arc<Store>> {
        let project = locked(&self.shared.project);
        (project.number == self.shared.known.load(Ordering::SeqCst)).then(|| project.store.clone())
    }

    pub fn store(&self) -> Arc<Store> {
        locked(&self.shared.project).store.clone()
    }

    /// Listens there from now on, and nowhere else.
    pub fn listen(&self, addresses: Vec<SocketAddr>) {
        locked(&self.shared.config).listen = addresses;
        let shared = self.shared.clone();
        self.shared.handle.spawn(async move { shared.listen().await });
    }

    pub fn set_passthrough(&self, hosts: Vec<String>) {
        locked(&self.shared.config).passthrough.clone_from(&hosts);
        let shared = self.shared.clone();
        self.shared.handle.spawn(async move {
            if let Some(proxy) = &*shared.proxy.lock().await {
                proxy.set_passthrough(hosts);
            }
        });
    }

    /// How servers are spoken to from now on, by the proxy and by everybody else.
    pub fn set_servers(&self, http2: bool, upstream: Route) {
        {
            let mut config = locked(&self.shared.config);
            config.http2 = http2;
            config.upstream.clone_from(&upstream);
        }
        let shared = self.shared.clone();
        self.shared.handle.spawn(async move {
            if let Some(proxy) = &*shared.proxy.lock().await {
                proxy.set_http2(http2);
                proxy.set_upstream(upstream);
            }
        });
    }

    pub fn set_body_limit(&self, bytes: u64) {
        self.shared.body_limit.store(bytes, Ordering::Relaxed);
        self.store().set_body_limit(bytes);
    }

    pub fn set_view(&self, table: Table, filter: Filter, sort: Sort) {
        let shown = &self.shared.tables[table as usize];
        *locked(&shown.asked) = (filter.clone(), sort);
        let cancel = shown.view.next_search();
        let _ = shown.work.send(Work::View(filter, sort, cancel));
    }

    /// Shows only these messages of WebSockets.
    pub fn frames_filter(&self, filter: WsFilter) {
        let cancel = Cancel::default();
        let before = std::mem::replace(&mut *locked(&self.shared.frames_asked), (filter.clone(), cancel.clone()));
        before.1.cancel();
        let _ = self.shared.frames_work.send(WsWork::Filter(filter, cancel));
    }

    pub fn frames_page(&self, from: u64, count: u32) -> Vec<WsRow> {
        let ids: Vec<_> = {
            let shown = locked(&self.shared.frames);
            shown.iter().skip(usize::try_from(from).unwrap_or(usize::MAX)).take(count as usize).copied().collect()
        };
        websocket::rows(&self.store(), &ids).unwrap_or_default()
    }

    /// Brings a message of a WebSocket with [`Event::MessageReady`].
    pub fn load_frame(&self, id: u64) -> u64 {
        let store = self.store();
        self.in_background(move |shared, request| {
            let found = websocket::content(&store, id).map_err(|error| error.to_string())?.ok_or("The message is gone")?;
            let (body, whole) = found;
            let pretty = pretty_body(&body);
            let note = if whole { String::new() } else { "Only the start of it is kept".into() };
            let view = MessageView { body, pretty, note, ..MessageView::default() };
            shared.events.push(Event::MessageReady { request, side: Side::Response, view });
            Ok(())
        })
    }

    /// What is below a place in the site map, to which these names lead.
    pub fn site_children(&self, names: &[String], in_scope_only: bool) -> Vec<SiteItem> {
        locked(&self.shared.site).children(names, in_scope_only)
    }

    pub fn interceptor(&self) -> &Interceptor {
        &self.shared.interceptor
    }

    /// The scope of the project.
    pub fn scope(&self) -> Scope {
        self.store().scope()
    }

    pub fn set_scope(&self, scope: Scope) {
        let text = scope.to_json();
        // Everybody who looks it up has to find the new one.
        let _ = self.store().write(move |connection| {
            connection.execute("INSERT INTO setting(key, value) VALUES ('scope', ?1) ON CONFLICT(key) DO UPDATE SET value = ?1", [text])?;
            Ok(())
        });
        self.shared.interceptor.set_scope(scope);
        for table in TABLES {
            let (filter, sort) = locked(&self.shared.tables[table as usize].asked).clone();
            if filter.in_scope {
                self.set_view(table, filter, sort);
            }
        }
        let _ = self.shared.site_work.send(SiteWork::Scope);
        let (filter, _) = locked(&self.shared.frames_asked).clone();
        if filter.in_scope {
            self.frames_filter(filter);
        }
    }

    /// The rules of the project that change every message on its way.
    pub fn replace_rules(&self) -> Rules {
        self.shared.interceptor.rules()
    }

    pub fn set_replace_rules(&self, rules: Rules) {
        self.store().set_setting("replace", &rules.to_json());
        self.shared.interceptor.set_rules(rules);
    }

    pub fn intruder_tabs(&self) -> Vec<runner::Tab> {
        runner::tabs(&self.store()).unwrap_or_default()
    }

    /// A tab with the request of a row. What may be worth attacking is marked in it.
    pub fn intruder_from(&self, id: u64, version: Version) -> Result<u64, StoreError> {
        let (target, request) = self.request_of(id, version)?;
        self.intruder_add(None, &Config::new(target, auto_mark(&request), Kind::Sniper, vec![PayloadSet::usual()]))
    }

    /// Without a name it gets the next number.
    pub fn intruder_add(&self, name: Option<&str>, config: &Config) -> Result<u64, StoreError> {
        runner::add_tab(&self.store(), name, config)
    }

    pub fn intruder_save(&self, id: u64, name: &str, config: &Config) -> Result<(), StoreError> {
        if let Some(store) = self.store_of_tabs() {
            runner::save_tab(&store, id, name, config);
        }
        Ok(())
    }

    pub fn intruder_close(&self, id: u64) -> Result<(), StoreError> {
        self.store_of_tabs().map_or(Ok(()), |store| runner::close_tab(&store, id))
    }

    /// Fails with the reason if there is nothing that could be sent.
    pub fn attack_start(&self, name: &str, config: &Config) -> Result<u64, String> {
        let total = config.check()?;
        let store = self.store();
        let id = runner::create(&store, name, config, total).map_err(|error| error.to_string())?;
        let progress = Arc::new(Progress::new());
        let info = AttackInfo {
            id,
            name: name.to_owned(),
            phase: Phase::Running,
            total,
            sent: 0,
            failed: 0,
            started_ms: now_ms(),
            problem: None,
            config: config.clone(),
        };
        let attack = Arc::new(OpenAttack::new(store.clone(), info, Some(progress.clone())));
        locked(&self.shared.attacks).insert(id, attack.clone());
        attack.clone().keep_view(id, &self.shared);
        let (scope, config, shared) = (store.scope(), config.clone(), self.shared.clone());
        let way = (locked(&self.shared.config).upstream.clone(), self.shared.body_limit.load(Ordering::Relaxed));
        let task = self.shared.handle.spawn(async move {
            let told = attack.clone();
            let result = runner::run(store.clone(), id, config, scope, way, progress.clone(), move || told.dirty.notify_one()).await;
            progress.ended.store(true, Ordering::Release);
            let problem = result.err().or_else(|| locked(&progress.problem).clone());
            let done = *progress.phase.borrow() == Phase::Done;
            let _ = tokio::task::spawn_blocking(move || runner::finish(&store, id, done, problem)).await;
            attack.dirty.notify_one();
            shared.events.push(Event::AttackChanged(id));
        });
        if let Some(attack) = locked(&self.shared.attacks).get(&id) {
            *locked(&attack.task) = Some(task);
        }
        Ok(id)
    }

    pub fn attack_set_phase(&self, id: u64, phase: Phase) {
        let progress = locked(&self.shared.attacks).get(&id).and_then(|attack| attack.progress.clone());
        if let Some(progress) = progress {
            // What has ended does not begin again.
            progress.phase.send_if_modified(|now| {
                let changes = matches!(now, Phase::Running | Phase::Paused) && *now != phase;
                if changes {
                    *now = phase;
                }
                changes
            });
            self.shared.events.push(Event::AttackChanged(id));
        }
    }

    /// All attacks of the project, the oldest first.
    pub fn attacks(&self) -> Vec<AttackInfo> {
        let open = locked(&self.shared.attacks).clone();
        let all = runner::attacks(&self.store()).unwrap_or_default();
        all.into_iter().map(|info| open.get(&info.id).map_or(info, |attack| attack.info())).collect()
    }

    /// This is quick for one that is open, as somebody asks for it again and again.
    pub fn attack(&self, id: u64) -> Option<AttackInfo> {
        let open = locked(&self.shared.attacks).get(&id).map(|attack| attack.info());
        open.or_else(|| self.attacks().into_iter().find(|info| info.id == id))
    }

    /// Makes the results of an attack from before ready to be looked at.
    pub fn attack_open(&self, id: u64) -> Result<(), String> {
        if locked(&self.shared.attacks).contains_key(&id) {
            return Ok(());
        }
        let info = self.attack(id).ok_or("The attack is gone")?;
        let attack = Arc::new(OpenAttack::new(self.store(), info, None));
        locked(&self.shared.attacks).insert(id, attack.clone());
        attack.dirty.notify_one();
        attack.keep_view(id, &self.shared);
        Ok(())
    }

    /// Nobody looks at it any more. One that is running is stopped.
    pub fn attack_close(&self, id: u64) {
        self.attack_set_phase(id, Phase::Stopped);
        locked(&self.shared.attacks).remove(&id);
    }

    pub fn attack_delete(&self, id: u64) -> Result<(), StoreError> {
        // What it still writes would stay behind.
        if let Some(attack) = locked(&self.shared.attacks).remove(&id) {
            self.shared.handle.block_on(end_attacks(HashMap::from([(id, attack)])));
        }
        runner::delete(&self.store(), id)
    }

    /// Shows the results in this order, and only those with all words of `text`.
    pub fn attack_view(&self, id: u64, column: ResultColumn, descending: bool, text: &str) {
        if let Some(attack) = locked(&self.shared.attacks).get(&id) {
            *locked(&attack.order) = (column, descending, text.to_owned());
            attack.ready.store(false, Ordering::SeqCst);
            attack.dirty.notify_one();
        }
    }

    /// Whether the view is what was asked for last.
    pub fn attack_view_is_ready(&self, id: u64) -> bool {
        locked(&self.shared.attacks).get(&id).is_some_and(|attack| attack.ready.load(Ordering::SeqCst))
    }

    /// How many results there are in the view.
    pub fn attack_count(&self, id: u64) -> u64 {
        locked(&self.shared.attacks).get(&id).map_or(0, |attack| locked(&attack.numbers).len() as u64)
    }

    pub fn attack_page(&self, id: u64, from: u64, count: u32) -> Vec<ResultRow> {
        let Some(attack) = locked(&self.shared.attacks).get(&id).cloned() else { return Vec::new() };
        let numbers: Vec<_> = {
            let numbers = locked(&attack.numbers);
            let from = usize::try_from(from).unwrap_or(usize::MAX).min(numbers.len());
            numbers[from..numbers.len().min(from.saturating_add(count as usize))].to_vec()
        };
        runner::rows(&attack.store, id, &numbers, &attack.info.config).unwrap_or_default()
    }

    /// Brings a message of a result with [`Event::MessageReady`].
    pub fn load_result(&self, id: u64, number: u64, side: Side) -> u64 {
        let store = self.store();
        self.in_background(move |shared, request| {
            let found = runner::messages(&store, id, number).map_err(|error| error.to_string())?.ok_or("The result is gone")?;
            let (sent, head, body, cut, problem) = found;
            let view = if side == Side::Request {
                let (head, body) = message_parts(&sent);
                make_view(Message { head: head.to_vec(), body: body.to_vec(), cut: false }, true, None)
            } else {
                make_view(Message { head, body, cut }, problem.is_none(), problem)
            };
            shared.events.push(Event::MessageReady { request, side, view });
            Ok(())
        })
    }

    pub fn repeater_tabs(&self) -> Vec<Tab> {
        repeater::tabs(&self.store()).unwrap_or_default()
    }

    /// Without a name it gets the next number.
    pub fn repeater_add(&self, name: Option<&str>, target: &Target, request: &[u8]) -> Result<u64, StoreError> {
        repeater::add(&self.store(), name, target, request)
    }

    /// A tab with the request of a row, ready to be sent.
    pub fn repeater_from(&self, id: u64, version: Version) -> Result<u64, StoreError> {
        let (target, request) = self.request_of(id, version)?;
        repeater::add(&self.store(), None, &target, &request)
    }

    /// The request of a row so that it can be sent again, and where it went.
    pub fn request_of(&self, id: u64, version: Version) -> Result<(Target, Vec<u8>), StoreError> {
        let store = self.store();
        let row = store.rows(&[id])?.pop().ok_or_else(|| StoreError::Io("The request is gone".into()))?;
        let message = request_in(&store, id, version)?;
        let target = Target { host: row.host, port: row.port, tls: row.tls, sni: None };
        Ok((target, fit_length(&[message.head, message.body].concat())))
    }

    pub fn repeater_save(&self, tab: u64, name: &str, target: &Target, request: &[u8]) -> Result<(), StoreError> {
        if let Some(store) = self.store_of_tabs() {
            repeater::save(&store, tab, name, target, request);
        }
        Ok(())
    }

    pub fn repeater_close(&self, tab: u64) -> Result<(), StoreError> {
        self.repeater_cancel(tab);
        self.store_of_tabs().map_or(Ok(()), |store| repeater::close(&store, tab))
    }

    /// Ends with [`Event::RepeaterDone`], unless it is cancelled. A tab only waits for its last request.
    pub fn repeater_send(&self, tab: u64, target: &Target, request: &[u8], options: &SendOptions) {
        let Some(store) = self.store_of_tabs() else { return };
        let shared = self.shared.clone();
        let (target, request) = (target.clone(), request.to_vec());
        let route = locked(&shared.config).upstream.clone();
        let options = SendOptions { body_limit: shared.body_limit.load(Ordering::Relaxed), route, ..options.clone() };
        let task = self.shared.handle.spawn(async move {
            let begun = Instant::now();
            let result = send(&target, &request, &options, &store.scope()).await;
            let total_ms = u32::try_from(begun.elapsed().as_millis()).unwrap_or(u32::MAX);
            let events = shared.events.clone();
            let _ = tokio::task::spawn_blocking(move || match repeater::remember(&store, tab, &target, request, result, total_ms) {
                Ok(Some(entry)) => events.push(Event::RepeaterDone { tab, entry }),
                Ok(None) => {}
                Err(error) => {
                    events.push(Event::StoreProblem(error.to_string()));
                    events.push(Event::RepeaterDone { tab, entry: 0 });
                }
            })
            .await;
        });
        if let Some(before) = locked(&self.shared.sending).insert(tab, task.abort_handle()) {
            before.abort();
        }
    }

    pub fn repeater_cancel(&self, tab: u64) {
        if let Some(sending) = locked(&self.shared.sending).remove(&tab) {
            sending.abort();
        }
    }

    /// Everything that was sent from a tab, the oldest first.
    pub fn repeater_entries(&self, tab: u64) -> Vec<u64> {
        repeater::entries(&self.store(), tab).unwrap_or_default()
    }

    pub fn repeater_entry(&self, id: u64) -> Option<Entry> {
        repeater::entry(&self.store(), id).ok().flatten()
    }

    /// Brings a message of an entry with [`Event::MessageReady`].
    pub fn load_entry(&self, id: u64, side: Side) -> u64 {
        let store = self.store();
        self.in_background(move |shared, request| {
            let failed = |error: StoreError| error.to_string();
            let entry = repeater::entry(&store, id).map_err(failed)?.ok_or("The entry is gone")?;
            let (sent, head, body) = store.read(|connection| repeater::messages(connection, id)).map_err(failed)?.unwrap_or_default();
            let view = if side == Side::Request {
                let (head, body) = message_parts(&sent);
                make_view(Message { head: head.to_vec(), body: body.to_vec(), cut: false }, true, None)
            } else {
                make_view(Message { head, body, cut: entry.cut }, entry.problem.is_none(), entry.problem)
            };
            shared.events.push(Event::MessageReady { request, side, view });
            Ok(())
        })
    }

    /// Some rows of the current view.
    pub fn page(&self, table: Table, from: u64, count: u32) -> Vec<Row> {
        let ids: Vec<_> = {
            let ids = locked(&self.shared.tables[table as usize].view.ids);
            let from = usize::try_from(from).unwrap_or(usize::MAX).min(ids.len());
            ids[from..ids.len().min(from.saturating_add(count as usize))].to_vec()
        };
        self.store().rows(&ids).unwrap_or_default()
    }

    /// The place of a row in the current view.
    pub fn position(&self, table: Table, id: u64) -> Option<u64> {
        locked(&self.shared.tables[table as usize].view.ids).iter().position(|&other| other == id).map(|at| at as u64)
    }

    /// Brings a message with [`Event::MessageReady`]. Returns the number of the request.
    pub fn load_message(&self, id: u64, side: Side) -> u64 {
        self.load_version(id, side, Version::Original)
    }

    /// The same for a message as it was passed on, or as it came if it was not changed.
    pub fn load_version(&self, id: u64, side: Side, version: Version) -> u64 {
        let store = self.store();
        self.in_background(move |shared, request| {
            let edited = store.message_of(id, side, Version::Edited).map_err(|error| error.to_string())?;
            let versions = edited.is_some();
            let view = match edited {
                Some(message) if version == Version::Edited => make_view(message, true, None),
                _ => view_message(&store, id, side).map_err(|error| error.to_string())?,
            };
            let view = MessageView { versions, ..view };
            shared.events.push(Event::MessageReady { request, side, view });
            Ok(())
        })
    }

    /// Ends with [`Event::Compared`].
    pub fn compare(&self, left: Vec<u8>, right: Vec<u8>, unit: Unit) -> u64 {
        self.in_background(move |shared, request| {
            let spans = compare(&left, &right, unit, COMPARE_WITHIN);
            shared.events.push(Event::Compared { request, spans });
            Ok(())
        })
    }

    pub fn annotate(&self, id: u64, notes: &str, color: u8) {
        self.store().annotate(id, notes, color);
    }

    pub fn new_project(&self) -> u64 {
        self.in_background(|shared, request| shared.change_project(request, Store::create_temp))
    }

    pub fn open_project(&self, path: &Path) -> u64 {
        let path = path.to_owned();
        self.in_background(move |shared, request| {
            let same = || Some(path.canonicalize().ok()? == locked(&shared.project).store.path().canonicalize().ok()?);
            if same() == Some(true) {
                // It would be in its own way.
                shared.events.push(Event::ProjectOpened { request, path, temporary: false });
                return Ok(());
            }
            shared.change_project(request, |_| Store::open(&path))
        })
    }

    /// Opens one of the `leftovers`. It stays temporary.
    pub fn recover(&self, path: &Path) -> u64 {
        let path = path.to_owned();
        self.in_background(move |shared, request| shared.change_project(request, |_| Store::recover(&path)))
    }

    pub fn save_as(&self, path: &Path) -> u64 {
        let (store, path) = (self.store(), path.to_owned());
        self.in_background(move |shared, request| {
            store.save_as(&path).map_err(|error| error.to_string())?;
            shared.events.push(Event::ProjectOpened { request, path, temporary: false });
            Ok(())
        })
    }

    /// Temporary projects that a crash has left.
    pub fn leftovers(&self) -> Vec<PathBuf> {
        Store::leftovers(&self.shared.folder.join("temporary"))
    }

    /// Deletes them.
    pub fn discard_leftovers(&self) {
        for path in self.leftovers() {
            // Closing a temporary project is what deletes it.
            drop(Store::recover(&path));
        }
    }

    /// As PEM or as DER, by the end of the name. Never with the key.
    pub fn export_certificate(&self, path: &Path) -> std::io::Result<()> {
        let pem = path.extension().is_some_and(|end| end.eq_ignore_ascii_case("pem"));
        std::fs::write(path, if pem { self.shared.ca.certificate_pem() } else { self.shared.ca.certificate_der() })
    }

    /// A request as a command for the shell.
    pub fn copy_as_curl(&self, id: u64, version: Version) -> Result<String, StoreError> {
        let store = self.store();
        let row = store.rows(&[id])?.pop().ok_or_else(|| StoreError::Io("The request is gone".into()))?;
        let request = request_in(&store, id, version)?;
        // It may have been changed as well.
        let head = parse_head(&request.head).ok().flatten();
        let target = head.as_ref().and_then(|head| head.request()).map_or(row.target.as_bytes(), |(_, target, _)| target);
        let url = crate::store::url(row.tls, &row.host, row.port, &String::from_utf8_lossy(target));
        Ok(to_curl(&url, &request))
    }

    /// By this a browser recognizes our authority.
    pub fn spki_hash(&self) -> String {
        self.shared.ca.spki_hash()
    }

    /// Opens the given browser, or the first that is found. If it is open already, it gets another window.
    pub fn open_browser(&self, program: Option<&Path>) -> Result<(), BrowserError> {
        let proxy = locked(&self.shared.bound).ok_or(BrowserError::NotListening)?;
        let program = match program {
            Some(program) => program.to_owned(),
            None => browser::find_browsers().into_iter().next().ok_or(BrowserError::NoneFound)?.path,
        };
        let profile = browser::profile(&self.shared.folder, proxy);
        browser::start(&program, browser::arguments(proxy, &profile, &self.spki_hash()), &profile)
    }

    /// Waits for something, for tools and tests.
    pub fn block_on<T>(&self, work: impl Future<Output = T>) -> T {
        self.shared.handle.block_on(work)
    }

    /// Ends all connections and writes what is left.
    pub fn stop(self) {
        drop(self);
    }

    /// Does something that takes time, and tells if it fails. Returns the number of the request.
    fn in_background(&self, work: impl FnOnce(&Shared, u64) -> Result<(), String> + Send + 'static) -> u64 {
        let request = self.shared.requests.fetch_add(1, Ordering::Relaxed);
        let shared = self.shared.clone();
        self.shared.handle.spawn_blocking(move || {
            let result = catch_unwind(AssertUnwindSafe(|| work(&shared, request)));
            if let Err(text) = result.unwrap_or_else(|_| Err("Something went wrong inside SemiProxy".into())) {
                shared.events.push(Event::Failed { request, text });
            }
        });
        request
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let Some(runtime) = self.runtime.take() else { return };
        for shown in &self.shared.tables {
            shown.view.next_search();
        }
        runtime.block_on(async {
            let attacks = std::mem::take(&mut *locked(&self.shared.attacks));
            let stop = async {
                end_attacks(attacks).await;
                if let Some(proxy) = self.shared.proxy.lock().await.take() {
                    proxy.stop().await;
                }
            };
            let _ = tokio::time::timeout(STOP_WITHIN, stop).await;
        });
        for shown in &self.shared.tables {
            let _ = shown.work.send(Work::Stop);
        }
        let _ = self.shared.site_work.send(SiteWork::Stop);
        let _ = self.shared.frames_work.send(WsWork::Stop);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        runtime.shutdown_timeout(Duration::from_secs(1));
        // With `shared` the last one who knows the store goes, and closing it writes everything.
    }
}

impl Shared {
    fn change_project(&self, request: u64, open: impl FnOnce(&Path) -> Result<Store, StoreError>) -> Result<(), String> {
        let _only = locked(&self.changing);
        // Before anything is closed: if this fails, everything stays as it is.
        let store = Arc::new(open(&self.folder.join("temporary")).map_err(|error| error.to_string())?);
        store.set_body_limit(self.body_limit.load(Ordering::Relaxed));
        let (path, temporary) = (store.path(), store.is_temporary());
        // Before the other one is there: this takes a moment, in which people still work with this one.
        let attacks = std::mem::take(&mut *locked(&self.attacks));
        self.handle.block_on(end_attacks(attacks));
        let (old, attacks) = {
            let mut project = locked(&self.project);
            let number = project.number + 1;
            let old = std::mem::replace(&mut *project, Project { number, store: store.clone() });
            for shown in &self.tables {
                shown.view.next_search();
                locked(&shown.view.ids).clear();
            }
            *locked(&self.site) = Site::default();
            locked(&self.frames).clear();
            for (_, sending) in locked(&self.sending).drain() {
                sending.abort();
            }
            self.interceptor.set_scope(store.scope());
            self.interceptor.set_rules(store.setting("replace").and_then(|text| Rules::from_json(&text)).unwrap_or_default());
            let attacks = std::mem::take(&mut *locked(&self.attacks));
            // Before anything of the new one is told, which would be taken for the old one otherwise.
            self.events.push(Event::ProjectOpened { request, path, temporary });
            for shown in &self.tables {
                let _ = shown.work.send(Work::Project(number, store.clone()));
            }
            let _ = self.site_work.send(SiteWork::Project(number, store.clone()));
            let _ = self.frames_work.send(WsWork::Project(number, store.clone()));
            self.watch(&store, number);
            (old, attacks)
        };
        // One may have been started in the meantime.
        self.handle.block_on(end_attacks(attacks));
        self.handle.block_on(self.restart_proxy());
        // Somebody may still hold it, but its file can be opened again.
        old.store.close();
        Ok(())
    }

    /// Ends everything and starts again, for another project.
    async fn restart_proxy(&self) {
        if let Some(old) = self.proxy.lock().await.take() {
            old.stop().await;
        }
        self.listen().await;
    }

    async fn listen(&self) {
        let mut proxy = self.proxy.lock().await;
        let config = locked(&self.config).clone();
        let results = if let Some(proxy) = &mut *proxy {
            proxy.listen(config.listen).await
        } else {
            let store = locked(&self.project).store.clone();
            let services = Services { store, ca: self.ca.clone(), interceptor: self.interceptor.clone() };
            let (started, results) = Proxy::start(config, services).await;
            *proxy = Some(started);
            results
        };
        // A port that the system has chosen stays the same for the next project.
        let mut config = locked(&self.config);
        for (address, result) in config.listen.iter_mut().zip(&results) {
            if let Ok(bound) = result.bound {
                *address = bound;
            }
        }
        drop(config);
        *locked(&self.bound) = results.iter().find_map(|result| result.bound.clone().ok());
        self.events.push(Event::Listening(results));
    }

    fn watch(&self, store: &Store, number: u64) {
        let (events, site, frames) = (self.events.clone(), self.site_work.clone(), self.frames_work.clone());
        let tables = [0, 1].map(|at: usize| self.tables[at].work.clone());
        store.observe(move |change| match change {
            Change::Rows(ids) => {
                for table in &tables {
                    let _ = table.send(Work::Rows(number, ids.clone()));
                }
                let _ = site.send(SiteWork::Rows(number, ids));
            }
            Change::Frames => drop(frames.send(WsWork::More(number))),
            Change::Problem(text) => events.push(Event::StoreProblem(text)),
            Change::Solved => events.push(Event::StoreSolved),
        });
    }
}

/// An attack that runs, or whose results somebody looks at.
struct OpenAttack {
    store: Arc<Store>,
    /// As it was when it was started or opened.
    info: AttackInfo,
    /// Only if it was started now, and not in a session before.
    progress: Option<Arc<Progress>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    order: Mutex<(ResultColumn, bool, String)>,
    /// The results as they are shown.
    numbers: Mutex<Vec<u64>>,
    ready: AtomicBool,
    dirty: Notify,
}

/// The table of an attack is not made anew more often than this.
const ORDER_EVERY: Duration = Duration::from_millis(250);

impl OpenAttack {
    fn new(store: Arc<Store>, info: AttackInfo, progress: Option<Arc<Progress>>) -> OpenAttack {
        OpenAttack {
            store,
            info,
            progress,
            task: Mutex::default(),
            order: Mutex::new((ResultColumn::Number, false, String::new())),
            numbers: Mutex::default(),
            ready: AtomicBool::new(false),
            dirty: Notify::new(),
        }
    }

    fn info(&self) -> AttackInfo {
        let mut info = self.info.clone();
        if let Some(progress) = &self.progress {
            let ended = progress.ended.load(Ordering::Acquire);
            info.phase = match *progress.phase.borrow() {
                Phase::Stopped if !ended => Phase::Running,
                phase => phase,
            };
            info.sent = progress.sent.load(Ordering::Relaxed);
            info.failed = progress.failed.load(Ordering::Relaxed);
            info.problem = locked(&progress.problem).clone();
        }
        info
    }

    /// Puts the results in order again whenever there are new ones, as long as somebody has it open.
    fn keep_view(self: Arc<Self>, id: u64, shared: &Arc<Shared>) {
        let (attack, events) = (Arc::downgrade(&self), shared.events.clone());
        shared.handle.spawn(async move {
            loop {
                let Some(open) = attack.upgrade() else { return };
                let waited = tokio::time::timeout(Duration::from_secs(1), open.dirty.notified()).await;
                if waited.is_err() {
                    continue; // Only to see whether it is still open.
                }
                let _ = tokio::task::spawn_blocking(move || {
                    let (column, descending, text) = locked(&open.order).clone();
                    if let Ok(numbers) = runner::order(&open.store, id, column, descending, &text) {
                        *locked(&open.numbers) = numbers;
                    }
                    let same = *locked(&open.order) == (column, descending, text);
                    open.ready.store(same, Ordering::SeqCst);
                })
                .await;
                events.push(Event::AttackChanged(id));
                tokio::time::sleep(ORDER_EVERY).await;
            }
        });
    }
}

/// Stops them, and waits until their last results are written.
async fn end_attacks(attacks: HashMap<u64, Arc<OpenAttack>>) {
    for attack in attacks.values() {
        if let Some(progress) = &attack.progress {
            progress.phase.send_if_modified(|phase| {
                let running = matches!(phase, Phase::Running | Phase::Paused);
                if running {
                    *phase = Phase::Stopped;
                }
                running
            });
        }
    }
    for attack in attacks.into_values() {
        let task = locked(&attack.task).take();
        if let Some(task) = task {
            let _ = tokio::time::timeout(STOP_WITHIN, task).await;
        }
    }
}

/// A request in this version, or as it came if it was not changed.
fn request_in(store: &Store, id: u64, version: Version) -> Result<Message, StoreError> {
    match store.message_of(id, Side::Request, version)? {
        Some(message) => Ok(message),
        None => store.message(id, Side::Request),
    }
}

fn view_message(store: &Store, id: u64, side: Side) -> Result<MessageView, StoreError> {
    let message = store.message(id, side)?;
    let row = store.rows(&[id])?.pop();
    let done = row.as_ref().is_some_and(|row| row.state == State::Done);
    let error = row.filter(|_| side == Side::Response).and_then(|row| row.error);
    Ok(make_view(message, done, error))
}

/// `done` if there is nothing more to come, and `problem` is what is known to be wrong already.
fn make_view(message: Message, done: bool, problem: Option<String>) -> MessageView {
    let encoding = parse_head(&message.head).ok().flatten().and_then(|head| head.header("Content-Encoding").map(<[u8]>::to_vec));
    let decoded = decode_body(encoding.as_deref(), &message.body, SHOWN);
    let mut notes = Vec::new();
    if message.cut {
        notes.push(format!("Only the first {} are kept", amount(message.body.len())));
    }
    match decoded.problem {
        // Of a part nothing else can be expected.
        Some(Problem::Corrupt) if done && !message.cut => notes.push("The compressed body is damaged".into()),
        Some(Problem::TooLarge) => notes.push(format!("Only the first {} are shown", amount(SHOWN))),
        Some(Problem::UnknownEncoding(name)) => notes.push(format!("Compressed with {name}, which SemiProxy cannot open")),
        _ => {}
    }
    notes.extend(problem);
    MessageView { head: message.head, pretty: pretty_body(&decoded.bytes), body: message.body, note: notes.join(". "), versions: false }
}

fn amount(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        _ => format!("{} MB", bytes / 1_048_576),
    }
}

/// What the interface has not fetched yet.
struct Events {
    wake: Arc<dyn Fn() + Send + Sync>,
    handle: Handle,
    waiting: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    events: Vec<Event>,
    rows: BTreeSet<u64>,
    /// In the order of [`TABLES`].
    counts: [Option<u64>; 2],
    held: bool,
    /// It was woken, and has not come yet.
    woken: bool,
    /// It will be woken in a moment.
    timer: bool,
    last: Option<Instant>,
}

impl Events {
    fn push(self: &Arc<Self>, event: Event) {
        self.add(|waiting| waiting.events.push(event));
    }

    fn add(self: &Arc<Self>, change: impl FnOnce(&mut Waiting)) {
        let mut waiting = locked(&self.waiting);
        change(&mut waiting);
        if waiting.woken || waiting.timer {
            return;
        }
        let rest = waiting.last.map_or(Duration::ZERO, |last| WAKE_EVERY.saturating_sub(last.elapsed()));
        if rest.is_zero() {
            waiting.woken = true;
            waiting.last = Some(Instant::now());
            drop(waiting);
            (self.wake)();
        } else {
            waiting.timer = true;
            let events = self.clone();
            self.handle.spawn(async move {
                tokio::time::sleep(rest).await;
                {
                    let mut waiting = locked(&events.waiting);
                    waiting.timer = false;
                    waiting.woken = true;
                    waiting.last = Some(Instant::now());
                }
                (events.wake)();
            });
        }
    }

    fn take(&self) -> Vec<Event> {
        let mut waiting = locked(&self.waiting);
        waiting.woken = false;
        let mut events = std::mem::take(&mut waiting.events);
        if std::mem::take(&mut waiting.held) {
            events.push(Event::HeldChanged);
        }
        for (table, count) in TABLES.into_iter().zip(&mut waiting.counts) {
            events.extend(count.take().map(|count| Event::ViewChanged { table, count }));
        }
        events.extend(std::mem::take(&mut waiting.rows).into_iter().map(Event::RowChanged));
        events
    }
}

/// The rows that are shown, as the interface sees them.
#[derive(Default)]
struct View {
    ids: Mutex<Vec<u64>>,
    search: Mutex<Cancel>,
}

impl View {
    /// Whatever is being searched is not wanted any more.
    fn next_search(&self) -> Cancel {
        let mut search = locked(&self.search);
        search.cancel();
        *search = Cancel::default();
        search.clone()
    }
}

enum Work {
    View(Filter, Sort, Cancel),
    /// The project they belong to, and rows that are new or different.
    Rows(u64, Vec<u64>),
    Project(u64, Arc<Store>),
    Stop,
}

/// Keeps the view as the filter wants it, on a thread of its own.
struct Viewer {
    table: Table,
    events: Arc<Events>,
    view: Arc<View>,
    project: u64,
    store: Arc<Store>,
    filter: Filter,
    sort: Sort,
    cancel: Cancel,
    /// When everything has to be sorted again.
    sort_at: Option<Instant>,
}

impl Viewer {
    fn run(&mut self, queue: &mpsc::Receiver<Work>) {
        let mut next = None;
        loop {
            let work = match (next.take(), self.sort_at) {
                (Some(work), _) => work,
                (None, None) => match queue.recv() {
                    Ok(work) => work,
                    Err(_) => return,
                },
                (None, Some(at)) => match queue.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(work) => work,
                    Err(RecvTimeoutError::Timeout) => {
                        self.search();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            match work {
                Work::View(filter, sort, cancel) => {
                    let before = (std::mem::replace(&mut self.filter, filter), std::mem::replace(&mut self.sort, sort));
                    self.cancel = cancel;
                    if !self.search() {
                        (self.filter, self.sort) = before;
                    }
                }
                Work::Rows(project, mut ids) => {
                    // Everything that has piled up at once.
                    while let Ok(more) = queue.try_recv() {
                        match more {
                            Work::Rows(other, more) if other == project => ids.extend(more),
                            other => {
                                next = Some(other);
                                break;
                            }
                        }
                    }
                    if project == self.project {
                        self.update(ids);
                    }
                }
                Work::Project(number, store) => {
                    self.project = number;
                    self.store = store;
                    self.cancel = Cancel::default();
                    self.search();
                }
                Work::Stop => return,
            }
        }
    }

    /// Looks through everything. Tells whether the filter can be used at all.
    fn search(&mut self) -> bool {
        self.sort_at = None;
        match self.store.query(&self.filter, &self.sort, &self.cancel) {
            Ok(ids) => {
                let count = ids.len() as u64;
                *locked(&self.view.ids) = ids;
                self.events.add(|waiting| waiting.counts[self.table as usize] = Some(count));
                true
            }
            // Another search is already waiting.
            Err(FilterError::Cancelled) => true,
            Err(FilterError::BadRegex(text)) => {
                self.events.push(Event::FilterFailed(self.table, text));
                false
            }
            Err(FilterError::Store(error)) => {
                self.events.push(Event::FilterFailed(self.table, error.to_string()));
                false
            }
        }
    }

    fn update(&mut self, mut changed: Vec<u64>) {
        changed.sort_unstable();
        changed.dedup();
        if self.sort.column != Column::Id {
            // Soon, but together with those that come until then.
            self.sort_at.get_or_insert(Instant::now() + SORT_EVERY);
            self.events.add(|waiting| waiting.rows.extend(changed));
            return;
        }
        let accepted = if self.filter == Filter::default() {
            changed.clone()
        } else {
            match self.store.matching(&changed, &self.filter) {
                Ok(accepted) => accepted,
                Err(_) => return,
            }
        };
        let descending = self.sort.descending;
        let mut ids = locked(&self.view.ids);
        let find = |ids: &[u64], id: u64| if descending { ids.binary_search_by(|other| id.cmp(other)) } else { ids.binary_search(&id) };
        let before = ids.len();
        let mut moved = false;
        for &id in &changed {
            match (find(&ids, id), accepted.binary_search(&id).is_ok()) {
                (Err(at), true) => {
                    ids.insert(at, id);
                    moved = true;
                }
                (Ok(at), false) => {
                    ids.remove(at);
                    moved = true;
                }
                _ => {}
            }
        }
        let count = ids.len();
        drop(ids);
        self.events.add(|waiting| {
            if moved || count != before {
                waiting.counts[self.table as usize] = Some(count as u64);
            }
            waiting.rows.extend(accepted);
        });
    }
}
