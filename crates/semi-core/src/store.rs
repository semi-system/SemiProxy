//! A project: everything that went through the proxy, in one SQLite file.
//!
//! One thread does all the writing. Whoever has something to write only waits if the disk is far behind.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::fs::{File, TryLockError};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::websocket::{self, Frames};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use semi_http::{Framing, decode_body, parse_head, request_framing};
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

const APPLICATION_ID: u32 = 0x536d_5078;
/// What a project begins with. Before that they were files of SQLite, which can still be opened.
const FORMAT: &[u8; 16] = b"SemiProxy spx 1\0";
/// Keeps other programs out, and nobody who wants to get in: it is the same for all, and everybody can read it here.
const KEY: &[u8; 32] = b"SemiProxy project, not a secret.";
const VERSION: u32 = MIGRATIONS.len() as u32;
pub const DEFAULT_BODY_LIMIT: u64 = 100 << 20;
/// How much may wait to be written, in KiB. The proxy slows down then, and does not fill the memory.
const MAX_WAITING: u32 = 64 * 1024;
const MAX_BATCH: usize = 1000;
/// And not more than this at once, in KiB: a crash takes what is not written yet with it.
const MAX_BATCH_KIB: usize = 8 * 1024;
/// How long nothing may fail before a problem counts as solved.
const SETTLED: Duration = Duration::from_millis(500);
/// How far into a page its title is looked for.
const TITLE_WITHIN: usize = 64 * 1024;

/// What every version of the file has added to the one before. A new file goes through all of them, so that there is only one way
/// to a table. Never change one that people have used.
const MIGRATIONS: [&str; 5] = [
    "
    CREATE TABLE exchange(
        id INTEGER PRIMARY KEY, host TEXT NOT NULL, port INTEGER NOT NULL, tls INTEGER NOT NULL, method TEXT NOT NULL,
        target TEXT NOT NULL, params INTEGER NOT NULL, edited INTEGER NOT NULL DEFAULT 0, status INTEGER, length INTEGER NOT NULL DEFAULT 0,
        mime TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '', notes TEXT NOT NULL DEFAULT '', color INTEGER NOT NULL DEFAULT 0,
        tls_version TEXT NOT NULL DEFAULT '', ip TEXT NOT NULL DEFAULT '', started_ms INTEGER NOT NULL, duration_ms INTEGER,
        state INTEGER NOT NULL DEFAULT 0, error TEXT, verify_error TEXT,
        request_cut INTEGER NOT NULL DEFAULT 0, response_cut INTEGER NOT NULL DEFAULT 0,
        request_head BLOB NOT NULL, response_head BLOB NOT NULL DEFAULT x'');
    CREATE TABLE body(exchange INTEGER NOT NULL, side INTEGER NOT NULL, part INTEGER NOT NULL, data BLOB NOT NULL);
    CREATE UNIQUE INDEX body_parts ON body(exchange, side, part);
    CREATE TABLE setting(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
",
    "
    ALTER TABLE exchange ADD COLUMN request_edited_head BLOB;
    ALTER TABLE exchange ADD COLUMN response_edited_head BLOB;
    CREATE TABLE repeater_tab(
        id INTEGER PRIMARY KEY, place INTEGER NOT NULL, name TEXT NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL,
        tls INTEGER NOT NULL, sni TEXT, request BLOB NOT NULL);
    CREATE TABLE repeater_entry(
        id INTEGER PRIMARY KEY, tab INTEGER NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL, tls INTEGER NOT NULL, sni TEXT,
        request BLOB NOT NULL, head BLOB NOT NULL, body BLOB NOT NULL, cut INTEGER NOT NULL, ip TEXT NOT NULL,
        tls_version TEXT NOT NULL, total_ms INTEGER NOT NULL, redirects INTEGER NOT NULL, problem TEXT, sent_ms INTEGER NOT NULL);
    CREATE INDEX repeater_entries ON repeater_entry(tab, id);
",
    "
    CREATE TABLE intruder_tab(id INTEGER PRIMARY KEY, name TEXT NOT NULL, config TEXT NOT NULL);
    CREATE TABLE attack(
        id INTEGER PRIMARY KEY, name TEXT NOT NULL, config TEXT NOT NULL, started_ms INTEGER NOT NULL, done INTEGER NOT NULL,
        total INTEGER, problem TEXT);
    CREATE TABLE attack_result(
        attack INTEGER NOT NULL, number INTEGER NOT NULL, position INTEGER, payloads TEXT NOT NULL, status INTEGER,
        length INTEGER NOT NULL, duration_ms INTEGER NOT NULL, first_byte_ms INTEGER, error TEXT, matches INTEGER NOT NULL,
        extracts TEXT NOT NULL, cut INTEGER NOT NULL, request BLOB NOT NULL, head BLOB NOT NULL, body BLOB NOT NULL);
    CREATE UNIQUE INDEX attack_results ON attack_result(attack, number);
",
    "
    CREATE TABLE ws_message(
        id INTEGER PRIMARY KEY, exchange INTEGER NOT NULL, outgoing INTEGER NOT NULL, kind INTEGER NOT NULL, time_ms INTEGER NOT NULL,
        length INTEGER NOT NULL, data BLOB NOT NULL);
",
    // Otherwise every result would have to be read to count those without an answer.
    "
    CREATE INDEX attack_failures ON attack_result(attack) WHERE status IS NULL AND error IS NOT NULL;
",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Request,
    Response,
}

/// A message as it came, or as it was passed on after somebody or something had changed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    Original,
    Edited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Done,
    /// One side has left before the end.
    Aborted,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub method: String,
    pub target: String,
    pub head: Vec<u8>,
    pub started_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finish {
    pub state: State,
    pub error: Option<String>,
    pub ip: String,
    pub tls_version: String,
    pub verify_error: Option<String>,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: u64,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub method: String,
    pub target: String,
    /// Whether the request has a query or a body.
    pub params: bool,
    pub edited: bool,
    pub status: Option<u16>,
    /// Of the body of the response as it was sent, also if not all of it is kept.
    pub length: u64,
    pub mime: String,
    pub title: String,
    pub notes: String,
    pub color: u8,
    pub tls_version: String,
    pub ip: String,
    pub started_ms: i64,
    pub duration_ms: Option<u32>,
    pub state: State,
    pub error: Option<String>,
    /// Why a browser would not trust the certificate of the server.
    pub verify_error: Option<String>,
}

impl Row {
    pub fn url(&self) -> String {
        url(self.tls, &self.host, self.port, &self.target)
    }
}

/// The address as a browser shows it.
pub(crate) fn url(tls: bool, host: &str, port: u16, target: &str) -> String {
    let (scheme, usual) = if tls { ("https", 443) } else { ("http", 80) };
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_owned() };
    let port = if port == usual { String::new() } else { format!(":{port}") };
    // The target of CONNECT already is a host and a port.
    if target.starts_with('/') { format!("{scheme}://{host}{port}{target}") } else { format!("{scheme}://{host}{port}/") }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub head: Vec<u8>,
    pub body: Vec<u8>,
    /// Whether there was more of the body than is kept.
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    InUse,
    NotAProject,
    NewerVersion(u32),
    Io(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::InUse => write!(f, "The project is open in another window"),
            StoreError::NotAProject => write!(f, "This file is not a SemiProxy project"),
            StoreError::NewerVersion(_) => write!(f, "The project was made by a newer version of SemiProxy"),
            StoreError::Io(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> StoreError {
        StoreError::Io(error.to_string())
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> StoreError {
        if error.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) {
            return StoreError::NotAProject;
        }
        StoreError::Io(error.to_string())
    }
}

pub enum Change {
    /// These rows are new or different, and can be read.
    Rows(Vec<u64>),
    /// There are more messages of WebSockets.
    Frames,
    /// Something could not be written. Told once.
    Problem(String),
    /// Everything is written again, but what was lost is lost.
    Solved,
}

type Observer = Arc<dyn Fn(Change) + Send + Sync>;

pub struct Store {
    shared: Arc<Shared>,
    jobs: mpsc::Sender<(Job, Option<OwnedSemaphorePermit>)>,
    waiting: Arc<Semaphore>,
    next: AtomicU64,
    count: AtomicU64,
    /// Gives its connection back at the end.
    writer: Mutex<Option<JoinHandle<Connection>>>,
}

struct Shared {
    place: Mutex<Place>,
    body_limit: AtomicU64,
    problem: Mutex<Option<String>>,
    observer: Mutex<Option<Observer>>,
}

/// Where the project is now. It moves with "Save as".
struct Place {
    path: PathBuf,
    temporary: bool,
    reader: Connection,
    /// Gone once the project is closed.
    lock: Option<Lock>,
}

type AfterCommit = Box<dyn FnOnce(bool) + Send>;
type Write = Box<dyn FnOnce(&Connection) -> Result<(), StoreError> + Send>;

enum Job {
    Begin(u64, Start),
    ResponseHead(u64, Vec<u8>),
    Body(u64, Side, Vec<u8>),
    Finish(u64, Finish),
    Edited(u64, Side, Vec<u8>, Option<Vec<u8>>),
    /// Something of another part. What it gives back is run once it is known whether all of it is in the file.
    Write(Box<dyn FnOnce(&Connection) -> AfterCommit + Send>),
    Later(Write),
    Annotate(u64, String, u8),
    Frames(Frames),
    Setting(String, String),
    SaveAs(PathBuf, mpsc::Sender<Result<(), StoreError>>),
    Flush(oneshot::Sender<()>),
    Close,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    /// A project that is gone once it is closed, unless it is saved.
    pub fn create_temp(folder: &Path) -> Result<Store, StoreError> {
        create_private_folder(folder)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_nanos());
        let path = folder.join(format!("temporary-{now}-{}.spx", std::process::id()));
        let lock = Lock::take(&path)?;
        let connection = connect(&path, true)?;
        connection.pragma_update(None, "application_id", APPLICATION_ID)?;
        upgrade(&connection)?;
        Store::start(path, lock, connection, true)
    }

    pub fn open(path: &Path) -> Result<Store, StoreError> {
        Store::open_as(path, false)
    }

    /// Opens what `leftovers` has found. It is still gone after closing, unless it is saved.
    pub fn recover(path: &Path) -> Result<Store, StoreError> {
        Store::open_as(path, true)
    }

    fn open_as(path: &Path, temporary: bool) -> Result<Store, StoreError> {
        check_header(path)?;
        let lock = Lock::take(path)?;
        let connection = connect(path, false)?;
        upgrade(&connection)?;
        // Nobody is working on these any more.
        connection.execute(
            "UPDATE exchange SET state = ?1, error = 'SemiProxy was closed before the end' WHERE state = ?2",
            params![State::Aborted as u8, State::Running as u8],
        )?;
        Store::start(path.to_owned(), lock, connection, temporary)
    }

    fn start(path: PathBuf, lock: Lock, connection: Connection, temporary: bool) -> Result<Store, StoreError> {
        let (last, count): (i64, i64) =
            connection.query_row("SELECT coalesce(max(id), 0), count(*) FROM exchange", [], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let reader = connect_reader(&path)?;
        let shared = Arc::new(Shared {
            place: Mutex::new(Place { path, temporary, reader, lock: Some(lock) }),
            body_limit: AtomicU64::new(DEFAULT_BODY_LIMIT),
            problem: Mutex::default(),
            observer: Mutex::default(),
        });
        let (jobs, queue) = mpsc::channel();
        let mut writer = Writer {
            shared: shared.clone(),
            connection,
            live: HashMap::new(),
            changed: BTreeSet::new(),
            frames: false,
            failed: None,
            after_commit: Vec::new(),
        };
        let writer = std::thread::Builder::new().name("store".into()).spawn(move || {
            writer.run(&queue);
            writer.connection
        })?;
        Ok(Store {
            shared,
            jobs,
            waiting: Arc::new(Semaphore::new(MAX_WAITING as usize)),
            next: AtomicU64::new(last.cast_unsigned() + 1),
            count: AtomicU64::new(count.cast_unsigned()),
            writer: Mutex::new(Some(writer)),
        })
    }

    /// Temporary projects in this folder that nobody has open: what a crash has left.
    pub fn leftovers(folder: &Path) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let mut found: Vec<_> = entries
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let ours = name.ends_with(".spx") || name.ends_with(".semi");
                name.starts_with("temporary-") && ours && check_header(path).is_ok() && Lock::take(path).is_ok()
            })
            .collect();
        found.sort();
        found
    }

    pub fn path(&self) -> PathBuf {
        locked(&self.shared.place).path.clone()
    }

    pub fn is_temporary(&self) -> bool {
        locked(&self.shared.place).temporary
    }

    /// Called from another thread after every change. There is one observer at most.
    pub fn observe(&self, observer: impl Fn(Change) + Send + Sync + 'static) {
        *locked(&self.shared.observer) = Some(Arc::new(observer));
    }

    /// Copies the project and goes on with the copy. A file that is there already is replaced.
    pub fn save_as(&self, path: &Path) -> Result<(), StoreError> {
        let (answer, result) = mpsc::channel();
        self.send(Job::SaveAs(path.to_owned(), answer), None);
        result.recv().unwrap_or_else(|_| Err(StoreError::Io("The project is closed".into())))
    }

    /// How many rows there are, also those that are not written yet.
    pub fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    pub async fn begin(&self, start: Start) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
        self.queue(start.head.len(), Job::Begin(id, start)).await;
        id
    }

    pub async fn response_head(&self, id: u64, head: Vec<u8>) {
        self.queue(head.len(), Job::ResponseHead(id, head)).await;
    }

    pub async fn body(&self, id: u64, side: Side, part: Vec<u8>) {
        self.queue(part.len(), Job::Body(id, side, part)).await;
    }

    /// What was passed on in place of the message that had come. Without a body it is still the same.
    pub async fn edited(&self, id: u64, side: Side, head: Vec<u8>, body: Option<Vec<u8>>) {
        self.queue(head.len() + body.as_ref().map_or(0, Vec::len), Job::Edited(id, side, head, body)).await;
    }

    /// What was said on a WebSocket.
    pub(crate) async fn frames(&self, frames: Frames) {
        let size = frames.messages.iter().map(|message| message.data.len()).sum();
        self.queue(size, Job::Frames(frames)).await;
    }

    /// Writes something of another part of SemiProxy, and waits for it. If it fails, nothing of it is written.
    pub fn write<T: Send + 'static>(
        &self,
        write: impl FnOnce(&Connection) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, StoreError> {
        let (answer, result) = mpsc::channel();
        let job = move |connection: &Connection| -> AfterCommit {
            let attempt = || {
                connection.execute_batch("SAVEPOINT part")?;
                let written = write(connection);
                connection.execute_batch(if written.is_ok() { "RELEASE part" } else { "ROLLBACK TO part; RELEASE part" })?;
                written
            };
            let written = attempt();
            // Whoever waits wants to read it next, and others only see what is committed.
            Box::new(move |committed| {
                let lost = || Err(StoreError::Io("It could not be written to the project".into()));
                let _ = answer.send(if committed { written } else { written.and_then(|_| lost()) });
            })
        };
        self.send(Job::Write(Box::new(job)), None);
        result.recv().unwrap_or_else(|_| Err(StoreError::Io("The project is closed".into())))
    }

    /// The same for whoever does not wait. If it fails, the user learns that something is not saved.
    pub fn write_later(&self, write: impl FnOnce(&Connection) -> Result<(), StoreError> + Send + 'static) {
        self.send(Job::Later(Box::new(write)), None);
    }

    /// Reads something of another part, on a connection of its own.
    pub fn read<T>(&self, read: impl FnOnce(&Connection) -> Result<T, StoreError>) -> Result<T, StoreError> {
        read(&connect_reader(&self.path())?)
    }

    pub async fn finish(&self, id: u64, finish: Finish) {
        self.queue(0, Job::Finish(id, finish)).await;
    }

    /// Without waiting, for where nothing can wait.
    pub fn finish_now(&self, id: u64, finish: Finish) {
        self.send(Job::Finish(id, finish), None);
    }

    pub fn annotate(&self, id: u64, notes: &str, color: u8) {
        self.send(Job::Annotate(id, notes.to_owned(), color), None);
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        self.send(Job::Setting(key.to_owned(), value.to_owned()), None);
    }

    /// Returns once everything before it is written.
    pub async fn flush(&self) {
        let (done, wait) = oneshot::channel();
        self.send(Job::Flush(done), None);
        let _ = wait.await;
    }

    /// Those of the rows that exist, in the given order.
    pub fn rows(&self, ids: &[u64]) -> Result<Vec<Row>, StoreError> {
        let place = locked(&self.shared.place);
        let mut statement = place.reader.prepare_cached(
            "SELECT id, host, port, tls, method, target, edited, status, length, mime, title, notes, color, tls_version, ip,
                    started_ms, duration_ms, state, error, params, verify_error FROM exchange WHERE id = ?1",
        )?;
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            rows.extend(statement.query_row([id.cast_signed()], read_row).optional()?);
        }
        Ok(rows)
    }

    pub fn message(&self, id: u64, side: Side) -> Result<Message, StoreError> {
        // For itself, because a large one takes its time and others want to read as well.
        message(&connect_reader(&self.path())?, id, side)
    }

    /// `None` if it was never changed.
    pub fn message_of(&self, id: u64, side: Side, version: Version) -> Result<Option<Message>, StoreError> {
        let connection = connect_reader(&self.path())?;
        match version {
            Version::Original => message(&connection, id, side).map(Some),
            Version::Edited => edited_message(&connection, id, side),
        }
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        let place = locked(&self.shared.place);
        place.reader.query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| row.get(0)).optional().ok()?
    }

    /// For bodies from now on.
    pub fn set_body_limit(&self, bytes: u64) {
        self.shared.body_limit.store(bytes, Ordering::Relaxed);
    }

    /// Why not everything could be written, if so.
    pub fn problem(&self) -> Option<String> {
        locked(&self.shared.problem).clone()
    }

    async fn queue(&self, size: usize, job: Job) {
        let share = u32::try_from(size / 1024 + 1).unwrap_or(MAX_WAITING).min(MAX_WAITING);
        let permit = self.waiting.clone().acquire_many_owned(share).await.ok();
        self.send(job, permit);
    }

    fn send(&self, job: Job, permit: Option<OwnedSemaphorePermit>) {
        // It only fails when the writer is gone, and that has been told as a problem.
        let _ = self.jobs.send((job, permit));
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.close();
    }
}

impl Store {
    /// Writes everything and lets go of the file, although somebody may still hold the store. Nothing can be read or written then.
    pub fn close(&self) {
        let Some(writer) = locked(&self.writer).take() else { return };
        self.send(Job::Close, None);
        let connection = writer.join().ok();
        let mut place = locked(&self.shared.place);
        // Only one that may write tidies up as the last, so that a single file remains.
        if let Ok(nothing) = Connection::open_in_memory() {
            place.reader = nothing;
        }
        drop(connection);
        if place.temporary {
            remove_project(&place.path);
        }
        place.lock = None;
    }
}

/// Keeps others from opening the same project. Another process sees that as well, and nothing stays behind after a crash but an
/// empty file that no longer keeps anybody.
struct Lock {
    file: Option<File>,
    path: PathBuf,
}

impl Lock {
    fn take(project: &Path) -> Result<Lock, StoreError> {
        let path = beside(project, ".lock");
        let file = File::options().write(true).create(true).truncate(false).open(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Lock { file: Some(file), path }),
            Err(TryLockError::WouldBlock) => Err(StoreError::InUse),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Windows does not remove a file that is open.
        self.file = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Projects hold what their owner has typed and what servers have trusted them with.
fn create_private_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// An empty file that only its owner can read. SQLite gives the files beside it the same permissions.
fn create_private(path: &Path) -> std::io::Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).map(drop)
}

fn beside(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

fn remove_project(path: &Path) {
    let _ = std::fs::remove_file(path);
    remove_beside(path);
}

/// What SQLite has beside a project. It must not stay for another file with the same name.
fn remove_beside(path: &Path) {
    for ending in ["-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(beside(path, ending));
    }
}

/// Looks at the file itself, because SQLite would already change it by opening it.
fn check_header(path: &Path) -> Result<(), StoreError> {
    let mut header = [0; 72];
    let mut file = File::open(path)?;
    if let Err(error) = file.read_exact(&mut header) {
        return Err(if error.kind() == std::io::ErrorKind::UnexpectedEof { StoreError::NotAProject } else { error.into() });
    }
    let older = header.starts_with(b"SQLite format 3\0") && header[68..] == APPLICATION_ID.to_be_bytes();
    if older || header.starts_with(FORMAT) { Ok(()) } else { Err(StoreError::NotAProject) }
}

fn key() -> String {
    let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    // With what stands in front of it in the file, nothing has to be computed for every connection.
    format!("x'{}{}'", hex(KEY), hex(FORMAT))
}

/// Has to come before everything else on a connection to a project in the format of its own.
pub fn unlock(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "key", key())
}

fn open(path: &Path, flags: OpenFlags) -> Result<Connection, StoreError> {
    let mut start = [0; 16];
    let older = File::open(path)?.read_exact(&mut start).is_ok() && &start == b"SQLite format 3\0";
    let connection = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    if !older {
        unlock(&connection)?;
    }
    Ok(connection)
}

fn connect(path: &Path, create: bool) -> Result<Connection, StoreError> {
    if create {
        create_private(path)?;
    }
    let connection = open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let version: u32 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > VERSION {
        return Err(StoreError::NewerVersion(version));
    }
    if create {
        // Otherwise a file never gets smaller. It has to be said before there is anything in it.
        connection.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    }
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection.set_prepared_statement_cache_capacity(32);
    Ok(connection)
}

pub(crate) fn connect_reader(path: &Path) -> Result<Connection, StoreError> {
    let connection = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(connection)
}

/// Brings a file to the newest version, all at once or not at all.
fn upgrade(connection: &Connection) -> Result<(), StoreError> {
    let version: u32 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version >= VERSION {
        return Ok(());
    }
    let steps: String = MIGRATIONS[version as usize..].concat();
    let result = connection.execute_batch(&format!("BEGIN IMMEDIATE; {steps} PRAGMA user_version = {VERSION}; COMMIT;"));
    if result.is_err() {
        let _ = connection.execute_batch("ROLLBACK");
    }
    result?;
    // Into the file itself, where `check_header` looks if it is an older one.
    connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(())
}

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        id: row.get::<_, i64>(0)?.cast_unsigned(),
        host: row.get(1)?,
        port: row.get(2)?,
        tls: row.get(3)?,
        method: row.get(4)?,
        target: row.get(5)?,
        edited: row.get(6)?,
        status: row.get(7)?,
        length: row.get::<_, i64>(8)?.cast_unsigned(),
        mime: row.get(9)?,
        title: row.get(10)?,
        notes: row.get(11)?,
        color: row.get(12)?,
        tls_version: row.get(13)?,
        ip: row.get(14)?,
        started_ms: row.get(15)?,
        duration_ms: row.get(16)?,
        state: match row.get::<_, u8>(17)? {
            0 => State::Running,
            1 => State::Done,
            2 => State::Aborted,
            _ => State::Failed,
        },
        error: row.get(18)?,
        params: row.get(19)?,
        verify_error: row.get(20)?,
    })
}

pub(crate) fn message(connection: &Connection, id: u64, side: Side) -> Result<Message, StoreError> {
    let id = id.cast_signed();
    let sql = match side {
        Side::Request => "SELECT request_head, request_cut FROM exchange WHERE id = ?1",
        Side::Response => "SELECT response_head, response_cut FROM exchange WHERE id = ?1",
    };
    let Some((head, cut)) = connection.prepare_cached(sql)?.query_row([id], |row| Ok((row.get(0)?, row.get(1)?))).optional()? else {
        return Ok(Message::default());
    };
    Ok(Message { head, body: body_of(connection, id, side as u8)?, cut })
}

pub(crate) fn edited_message(connection: &Connection, id: u64, side: Side) -> Result<Option<Message>, StoreError> {
    let id = id.cast_signed();
    let sql = match side {
        Side::Request => "SELECT request_edited_head FROM exchange WHERE id = ?1",
        Side::Response => "SELECT response_edited_head FROM exchange WHERE id = ?1",
    };
    let head: Option<Option<Vec<u8>>> = connection.prepare_cached(sql)?.query_row([id], |row| row.get(0)).optional()?;
    let Some(head) = head.flatten() else { return Ok(None) };
    let own: bool = connection
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM body WHERE exchange = ?1 AND side = ?2)")?
        .query_row(params![id, side as u8 + EDITED], |row| row.get(0))?;
    if own {
        return Ok(Some(Message { head, body: body_of(connection, id, side as u8 + EDITED)?, cut: false }));
    }
    // Only its head was changed.
    let original = message(connection, id.cast_unsigned(), side)?;
    Ok(Some(Message { head, ..original }))
}

/// Added to the side of a body that was changed.
const EDITED: u8 = 2;

fn body_of(connection: &Connection, id: i64, side: u8) -> Result<Vec<u8>, StoreError> {
    let mut body = Vec::new();
    let mut statement = connection.prepare_cached("SELECT data FROM body WHERE exchange = ?1 AND side = ?2 ORDER BY part")?;
    let mut parts = statement.query(params![id, side])?;
    while let Some(part) = parts.next()? {
        body.extend_from_slice(part.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?);
    }
    Ok(body)
}

/// What is known about an exchange that is not finished.
#[derive(Default)]
struct Live {
    sizes: [u64; 2],
    kept: [u64; 2],
    parts: [u32; 2],
    encoding: Option<Vec<u8>>,
    /// The start of a page, until its title has been looked for.
    page: Option<Vec<u8>>,
}

struct Writer {
    shared: Arc<Shared>,
    connection: Connection,
    live: HashMap<u64, Live>,
    changed: BTreeSet<u64>,
    /// Whether there were messages of WebSockets.
    frames: bool,
    /// When something could not be written the last time.
    failed: Option<Instant>,
    after_commit: Vec<AfterCommit>,
}

impl Writer {
    fn run(&mut self, queue: &mpsc::Receiver<(Job, Option<OwnedSemaphorePermit>)>) {
        while let Ok(first) = queue.recv() {
            let mut next = Some(first);
            let mut after = None;
            let mut result = self.connection.execute_batch("BEGIN").map_err(StoreError::from);
            // All that has piled up goes into one transaction, which is what makes it fast.
            let mut size = 0;
            for _ in 0..MAX_BATCH {
                if size > MAX_BATCH_KIB {
                    break;
                }
                let Some((job, permit)) = next.take().or_else(|| queue.try_recv().ok()) else { break };
                if matches!(job, Job::SaveAs(..) | Job::Flush(_) | Job::Close) {
                    after = Some(job);
                    break;
                }
                size += permit.as_ref().map_or(0, OwnedSemaphorePermit::num_permits);
                if let Err(error) = self.write(job) {
                    result = result.and(Err(error));
                }
                drop(permit);
            }
            // One that failed takes nothing else with it.
            let committed = if self.connection.is_autocommit() { Ok(()) } else { self.connection.execute_batch("COMMIT") };
            if committed.is_err() {
                let _ = self.connection.execute_batch("ROLLBACK");
            }
            for after in self.after_commit.drain(..) {
                after(committed.is_ok());
            }
            match result.and(committed.map_err(StoreError::from)) {
                Err(error) => self.report(&error),
                // Not at once: maybe only some of the work fails, and there would be a new problem after every batch.
                Ok(()) if !self.changed.is_empty() && self.failed.is_some_and(|failed| failed.elapsed() > SETTLED) => {
                    self.failed = None;
                    *locked(&self.shared.problem) = None;
                    self.tell(Change::Solved);
                }
                Ok(()) => {}
            }
            if std::mem::take(&mut self.frames) {
                self.tell(Change::Frames);
            }
            let changed = std::mem::take(&mut self.changed);
            if !changed.is_empty() {
                self.tell(Change::Rows(changed.into_iter().collect()));
            }
            match after {
                Some(Job::SaveAs(path, answer)) => {
                    let _ = answer.send(self.save_as(&path));
                }
                Some(Job::Flush(done)) => {
                    let _ = done.send(());
                }
                Some(_) => return,
                None => {}
            }
        }
    }

    fn tell(&self, change: Change) {
        // Not while it is locked: the observer may ask for something.
        let observer = locked(&self.shared.observer).clone();
        if let Some(observer) = observer {
            observer(change);
        }
    }

    fn report(&mut self, error: &StoreError) {
        self.failed = Some(Instant::now());
        let text = error.to_string();
        let first = locked(&self.shared.problem).replace(text.clone()).is_none();
        if first {
            self.tell(Change::Problem(text));
        }
    }

    fn write(&mut self, job: Job) -> Result<(), StoreError> {
        match job {
            Job::Begin(id, start) => {
                self.live.insert(id, Live::default());
                let framing = parse_head(&start.head).ok().flatten().map(|head| request_framing(&head));
                let params = start.target.contains('?') || !matches!(framing, None | Some(Ok(Framing::Empty | Framing::Length(0))));
                self.connection
                    .prepare_cached(
                        "INSERT INTO exchange(id, host, port, tls, method, target, started_ms, request_head, params)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    )?
                    .execute(params![
                        id.cast_signed(),
                        start.host,
                        start.port,
                        start.tls,
                        start.method,
                        start.target,
                        start.started_ms,
                        start.head,
                        params
                    ])?;
                self.changed.insert(id);
            }
            Job::ResponseHead(id, raw) => {
                let head = parse_head(&raw).ok().flatten();
                let status = head.as_ref().and_then(semi_http::Head::status);
                let kind = head.as_ref().and_then(|head| head.header("Content-Type")).map_or("", kind_of);
                if let Some(live) = self.live.get_mut(&id) {
                    live.encoding = head.as_ref().and_then(|head| head.header("Content-Encoding")).map(<[u8]>::to_vec);
                    live.page = (kind == "HTML").then(Vec::new);
                }
                self.connection
                    .prepare_cached("UPDATE exchange SET response_head = ?2, status = ?3, mime = ?4 WHERE id = ?1")?
                    .execute(params![id.cast_signed(), raw, status, kind])?;
                self.changed.insert(id);
            }
            Job::Body(id, side, part) => self.write_body(id, side, part)?,
            Job::Finish(id, finish) => self.write_finish(id, finish)?,
            Job::Write(write) => {
                let after = write(&self.connection);
                self.after_commit.push(after);
            }
            Job::Edited(id, side, head, body) => {
                let sql = match side {
                    Side::Request => "UPDATE exchange SET edited = 1, request_edited_head = ?2 WHERE id = ?1",
                    Side::Response => "UPDATE exchange SET edited = 1, response_edited_head = ?2 WHERE id = ?1",
                };
                self.connection.prepare_cached(sql)?.execute(params![id.cast_signed(), head])?;
                if let Some(body) = body {
                    self.connection
                        .prepare_cached("INSERT OR REPLACE INTO body(exchange, side, part, data) VALUES (?1, ?2, 1, ?3)")?
                        .execute(params![id.cast_signed(), side as u8 + EDITED, body])?;
                }
                self.changed.insert(id);
            }
            Job::Annotate(id, notes, color) => {
                self.connection.prepare_cached("UPDATE exchange SET notes = ?2, color = ?3 WHERE id = ?1")?.execute(params![
                    id.cast_signed(),
                    notes,
                    color
                ])?;
                self.changed.insert(id);
            }
            Job::Later(write) => write(&self.connection)?,
            Job::Frames(frames) => {
                websocket::write(&self.connection, frames)?;
                self.frames = true;
            }
            Job::Setting(key, value) => {
                self.connection
                    .prepare_cached("INSERT INTO setting(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2")?
                    .execute([key, value])?;
            }
            Job::SaveAs(..) | Job::Flush(_) | Job::Close => {}
        }
        Ok(())
    }

    fn write_body(&mut self, id: u64, side: Side, mut part: Vec<u8>) -> Result<(), StoreError> {
        let Some(live) = self.live.get_mut(&id) else { return Ok(()) };
        let at = side as usize;
        if let Some(page) = live.page.as_mut().filter(|page| side == Side::Response && page.len() < TITLE_WITHIN) {
            page.extend_from_slice(&part[..part.len().min(TITLE_WITHIN - page.len())]);
        }
        live.sizes[at] += part.len() as u64;
        let room = self.shared.body_limit.load(Ordering::Relaxed).saturating_sub(live.kept[at]);
        let cut = part.len() as u64 > room;
        part.truncate(usize::try_from(room).unwrap_or(usize::MAX));
        if !part.is_empty() {
            live.kept[at] += part.len() as u64;
            live.parts[at] += 1;
            self.connection.prepare_cached("INSERT INTO body(exchange, side, part, data) VALUES (?1, ?2, ?3, ?4)")?.execute(params![
                id.cast_signed(),
                side as u8,
                live.parts[at],
                part
            ])?;
        }
        if cut {
            let sql = match side {
                Side::Request => "UPDATE exchange SET request_cut = 1 WHERE id = ?1",
                Side::Response => "UPDATE exchange SET response_cut = 1 WHERE id = ?1",
            };
            self.connection.prepare_cached(sql)?.execute([id.cast_signed()])?;
        }
        if side == Side::Response {
            self.connection
                .prepare_cached("UPDATE exchange SET length = ?2 WHERE id = ?1")?
                .execute([id.cast_signed(), live.sizes[at].cast_signed()])?;
            self.changed.insert(id);
        }
        Ok(())
    }

    fn write_finish(&mut self, id: u64, finish: Finish) -> Result<(), StoreError> {
        let live = self.live.remove(&id).unwrap_or_default();
        let title = live.page.map_or(String::new(), |page| title_of(&decode_body(live.encoding.as_deref(), &page, 4 * TITLE_WITHIN).bytes));
        self.connection
            .prepare_cached(
                "UPDATE exchange SET state = ?2, error = ?3, ip = ?4, tls_version = ?5, verify_error = ?6, duration_ms = ?7, title = ?8
                 WHERE id = ?1",
            )?
            .execute(params![
                id.cast_signed(),
                finish.state as u8,
                finish.error,
                finish.ip,
                finish.tls_version,
                finish.verify_error,
                finish.duration_ms,
                title
            ])?;
        self.changed.insert(id);
        Ok(())
    }

    fn save_as(&mut self, path: &Path) -> Result<(), StoreError> {
        if locked(&self.shared.place).path == path {
            return Ok(());
        }
        let lock = Lock::take(path)?;
        let unfinished = beside(path, ".new");
        remove_project(&unfinished);
        let copied = self.copy_to(&unfinished, path);
        if copied.is_err() {
            remove_project(&unfinished);
        }
        copied?;
        let connection = connect(path, false)?;
        let reader = connect_reader(path)?;

        let old_connection = std::mem::replace(&mut self.connection, connection);
        let old = std::mem::replace(
            &mut *locked(&self.shared.place),
            Place { path: path.to_owned(), temporary: false, reader, lock: Some(lock) },
        );
        let Place { path, temporary, reader, lock } = old;
        drop(reader);
        drop(old_connection); // As in `Store::drop`.
        if temporary {
            remove_project(&path);
        }
        drop(lock);
        Ok(())
    }

    fn copy_to(&self, unfinished: &Path, path: &Path) -> Result<(), StoreError> {
        let name = unfinished.to_str().ok_or_else(|| StoreError::Io("The name of the file is not valid Unicode".into()))?;
        create_private(unfinished)?;
        self.connection.execute("ATTACH ?1 AS copy KEY ?2", [name, &key()])?;
        let copied = self.connection.execute_batch(&format!(
            "PRAGMA copy.auto_vacuum = INCREMENTAL; SELECT sqlcipher_export('copy');
             PRAGMA copy.application_id = {APPLICATION_ID}; PRAGMA copy.user_version = {VERSION};"
        ));
        self.connection.execute_batch("DETACH copy")?;
        copied?;
        File::options().write(true).open(unfinished)?.sync_all()?;
        remove_beside(path);
        // It takes the place of the old one at once, which stays if that fails.
        std::fs::rename(unfinished, path)?;
        Ok(())
    }
}

/// The kind of a body in a word, as people look for it.
pub fn kind_of(content_type: &[u8]) -> &'static str {
    let name = content_type.split(|&b| b == b';').next().unwrap_or_default().trim_ascii().to_ascii_lowercase();
    let name = str::from_utf8(&name).unwrap_or_default();
    match name {
        "" => "",
        "text/html" | "application/xhtml+xml" => "HTML",
        "text/css" => "CSS",
        "image/svg+xml" => "SVG",
        "image/png" => "PNG",
        "image/jpeg" => "JPEG",
        "image/gif" => "GIF",
        "image/webp" => "WebP",
        _ if name.ends_with("javascript") || name.ends_with("ecmascript") => "script",
        _ if name.ends_with("json") => "JSON",
        _ if name.ends_with("xml") => "XML",
        _ if name.starts_with("image/") => "image",
        _ if name.starts_with("font/") || name.contains("font") => "font",
        _ if name.starts_with("video/") => "video",
        _ if name.starts_with("audio/") => "audio",
        _ if name.starts_with("text/") => "text",
        _ => "binary",
    }
}

fn title_of(page: &[u8]) -> String {
    let lower = page.to_ascii_lowercase();
    let find = |from: usize, what: &[u8]| lower[from..].windows(what.len()).position(|part| part == what).map(|at| from + at);
    let text = find(0, b"<title").and_then(|tag| find(tag, b">")).and_then(|start| Some(&page[start + 1..find(start, b"</title")?]));
    let text = String::from_utf8_lossy(text.unwrap_or_default());
    let words: Vec<_> = text.split_whitespace().collect();
    let mut title = words.join(" ");
    for (name, sign) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
        title = title.replace(name, sign);
    }
    title.chars().take(300).collect()
}
