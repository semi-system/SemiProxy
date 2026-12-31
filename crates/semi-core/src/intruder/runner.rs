//! Sends the requests of an attack on several connections, and keeps what comes back in the project.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use regex::bytes::{Regex, RegexBuilder};
use rusqlite::{Connection as Database, OptionalExtension, params};
use semi_http::{decode_body, parse_head};
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::task::JoinSet;

use super::attack::{Attack, Kind, Shot};
use super::payloads::PayloadSet;
use crate::now_ms;
use crate::proxy::connect::{Place, Server, connect};
use crate::proxy::http::is_waiting;
use crate::proxy::upstream::Route;
use crate::scope::Scope;
use crate::sender::{Answer, Failure, Redirects, SendOptions, Target, exchange, offer, prepare, send, stays_inside};
use crate::store::{Store, StoreError};

/// How much of a body is searched for matches.
const SEARCHED: usize = 16 << 20;
/// How long a text that was found may be in the table.
const LONGEST_EXTRACT: usize = 300;
/// How many results wait to be written at most.
const WAITING: usize = 2000;
const BATCH: usize = 500;
/// How much of answers may wait to be written, in KiB. An attack slows down then, and does not fill the memory.
const WAITING_KIB: u32 = 128 * 1024;

/// Something to look for in every answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Match {
    pub text: String,
    pub regex: bool,
}

/// Everything about an attack before it starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub target: Target,
    /// With a `§` on both sides of every place for a payload.
    #[serde(with = "as_base64")]
    pub request: Vec<u8>,
    pub kind: Kind,
    pub sets: Vec<PayloadSet>,
    pub connections: usize,
    /// Between two requests, on all connections together.
    pub delay_ms: u64,
    /// Added to it by chance, up to this.
    pub jitter_ms: u64,
    pub retries: u32,
    pub retry_wait_ms: u64,
    pub timeout_s: u64,
    pub update_length: bool,
    pub close_connection: bool,
    pub redirects: Redirects,
    pub matches: Vec<Match>,
    /// Expressions. The first group is what is shown, or everything without one.
    pub extracts: Vec<String>,
    /// Whether every single request has to stay in what the scope names, because somebody else than the user has written them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confined: bool,
}

mod as_base64 {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        STANDARD.decode(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl Config {
    pub fn new(target: Target, request: Vec<u8>, kind: Kind, sets: Vec<PayloadSet>) -> Config {
        Config {
            target,
            request,
            kind,
            sets,
            connections: 10,
            delay_ms: 0,
            jitter_ms: 0,
            retries: 3,
            retry_wait_ms: 2000,
            timeout_s: 60,
            update_length: true,
            close_connection: false,
            redirects: Redirects::Never,
            matches: Vec::new(),
            extracts: Vec::new(),
            confined: false,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<Config, String> {
        serde_json::from_str(text).map_err(|error| error.to_string())
    }

    /// How many requests it will send. Fails with the reason if it cannot start.
    pub fn check(&self) -> Result<Option<u64>, String> {
        self.patterns()?;
        Ok(Attack::new(&self.request, self.kind, &self.sets)?.total())
    }

    fn patterns(&self) -> Result<Patterns, String> {
        // Every one of them is a bit of a number.
        if self.matches.len() > 64 {
            return Err(format!("At most 64 texts can be looked for, and these are {}", self.matches.len()));
        }
        let build = |text: &str| {
            let regex = RegexBuilder::new(text).case_insensitive(true).multi_line(true).build();
            regex.map_err(|error| crate::filter::explain(&error))
        };
        let plain = |entry: &Match| build(&if entry.regex { entry.text.clone() } else { regex::escape(&entry.text) });
        Ok(Patterns {
            matches: self.matches.iter().map(plain).collect::<Result<_, _>>()?,
            extracts: self.extracts.iter().map(|text| build(text)).collect::<Result<_, _>>()?,
        })
    }
}

struct Patterns {
    matches: Vec<Regex>,
    extracts: Vec<Regex>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Running,
    Paused,
    /// All requests were sent.
    Done,
    /// Somebody did not want the rest, or SemiProxy was closed.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttackInfo {
    pub id: u64,
    pub name: String,
    pub phase: Phase,
    /// `None` if it cannot be counted.
    pub total: Option<u64>,
    pub sent: u64,
    pub failed: u64,
    pub started_ms: i64,
    /// Why it has ended before all were sent.
    pub problem: Option<String>,
    pub config: Config,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultRow {
    pub number: u64,
    /// The place that was attacked, from 0 on, for a sniper.
    pub position: Option<u32>,
    pub payloads: Vec<String>,
    pub status: Option<u16>,
    pub length: u64,
    pub duration_ms: u32,
    pub first_byte_ms: Option<u32>,
    pub error: Option<String>,
    /// For every [`Config::matches`].
    pub matches: Vec<bool>,
    /// For every [`Config::extracts`].
    pub extracts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultColumn {
    Number,
    /// One of them, as the others.
    Payload(usize),
    Position,
    Status,
    Length,
    Duration,
    FirstByte,
    Error,
    Matches(usize),
    Extracts(usize),
}

/// What everybody can see of an attack that is running.
pub(crate) struct Progress {
    pub phase: watch::Sender<Phase>,
    /// All results are written. They come a little later than the wish to stop.
    pub ended: AtomicBool,
    pub sent: AtomicU64,
    pub failed: AtomicU64,
    pub problem: Mutex<Option<String>>,
}

impl Progress {
    pub fn new() -> Progress {
        Progress {
            phase: watch::Sender::new(Phase::Running),
            ended: AtomicBool::new(false),
            sent: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            problem: Mutex::default(),
        }
    }

    fn stop(&self, problem: String) {
        self.problem.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(problem);
        self.phase.send_replace(Phase::Stopped);
    }
}

struct Outcome {
    /// Its share of [`WAITING_KIB`].
    room: Option<OwnedSemaphorePermit>,
    shot: Shot,
    /// What went out, with its length.
    request: Vec<u8>,
    answer: Result<Answer, String>,
    duration: Duration,
    matches: u64,
    extracts: Vec<String>,
}

struct Work {
    config: Config,
    scope: Scope,
    options: SendOptions,
    patterns: Patterns,
    attack: Mutex<Attack>,
    /// When the next request may go.
    next: Mutex<Instant>,
    progress: Arc<Progress>,
    room: Arc<Semaphore>,
}

/// Runs until everything is sent or somebody stops it. `way` leads to the server, with how much of a body is kept.
///
/// `written` is called whenever there are new results in the project.
pub(crate) async fn run(
    store: Arc<Store>,
    id: u64,
    config: Config,
    scope: Scope,
    way: (Route, u64),
    progress: Arc<Progress>,
    written: impl Fn() + Send + Sync + 'static,
) -> Result<(), String> {
    let attack = Attack::new(&config.request, config.kind, &config.sets)?;
    let options = SendOptions {
        update_length: config.update_length,
        close_connection: config.close_connection,
        redirects: config.redirects,
        timeout: Duration::from_secs(config.timeout_s.max(1)),
        body_limit: way.1,
        route: way.0,
        confined: config.confined,
    };
    let work = Arc::new(Work {
        options,
        scope,
        patterns: config.patterns()?,
        attack: Mutex::new(attack),
        next: Mutex::new(Instant::now()),
        progress: progress.clone(),
        room: Arc::new(Semaphore::new(WAITING_KIB as usize)),
        config,
    });
    let (results, mut queue) = mpsc::channel::<Outcome>(WAITING);
    let mut workers = JoinSet::new();
    for _ in 0..work.config.connections.clamp(1, 10_000) {
        workers.spawn(worker(work.clone(), results.clone()));
    }
    drop(results);

    let mut batch = Vec::new();
    while queue.recv_many(&mut batch, BATCH).await > 0 {
        let outcomes = std::mem::take(&mut batch);
        let (sent, failed) = (outcomes.len() as u64, outcomes.iter().filter(|outcome| outcome.answer.is_err()).count() as u64);
        let store = store.clone();
        let result = tokio::task::spawn_blocking(move || store.write(move |database| write(database, id, &outcomes))).await;
        if let Ok(Err(error)) = result {
            // Without its results an attack is worth nothing.
            progress.stop(format!("The results cannot be written: {error}"));
        }
        progress.sent.fetch_add(sent, Ordering::Relaxed);
        progress.failed.fetch_add(failed, Ordering::Relaxed);
        written();
    }
    while workers.join_next().await.is_some() {}
    progress.phase.send_if_modified(|phase| {
        let ended = *phase != Phase::Stopped;
        if ended {
            *phase = Phase::Done;
        }
        ended
    });
    Ok(())
}

async fn worker(work: Arc<Work>, results: mpsc::Sender<Outcome>) {
    let mut phase = work.progress.phase.subscribe();
    let mut server: Option<Server> = None;
    loop {
        // While it is paused nothing new is begun.
        let Ok(now) = phase.wait_for(|phase| *phase != Phase::Paused).await.map(|phase| *phase) else { return };
        if now != Phase::Running {
            return;
        }
        let shot = {
            let mut attack = work.attack.lock().unwrap_or_else(PoisonError::into_inner);
            match attack.next() {
                Some(Ok(shot)) => shot,
                Some(Err(problem)) => {
                    drop(attack);
                    return work.progress.stop(problem);
                }
                None => return,
            }
        };
        let stopped = phase.wait_for(|phase| *phase == Phase::Stopped);
        let mut outcome = tokio::select! {
            biased;
            _ = stopped => return,
            outcome = fire(&work, shot, &mut server) => outcome,
        };
        let size = outcome.request.len() + outcome.answer.as_ref().map_or(0, |answer| answer.head.len() + answer.body.len());
        let size = u32::try_from(size / 1024).unwrap_or(u32::MAX).clamp(1, WAITING_KIB);
        outcome.room = work.room.clone().acquire_many_owned(size).await.ok();
        if results.send(outcome).await.is_err() {
            return;
        }
    }
}

async fn fire(work: &Work, shot: Shot, server: &mut Option<Server>) -> Outcome {
    let request = prepare(&shot.request, &work.options);
    let mut tries = 0;
    let inside = if work.config.confined { stays_inside(&work.scope, &work.config.target, &request) } else { Ok(()) };
    let (answer, duration) = loop {
        if let Err(why) = &inside {
            break (Err(why.clone()), Duration::ZERO);
        }
        pace(work).await;
        let (answer, duration) = if work.config.redirects == Redirects::Never {
            on_connection(work, &request, server).await
        } else {
            let begun = Instant::now();
            (follow(work, &shot.request).await, begun.elapsed())
        };
        if answer.is_ok() || tries == work.config.retries {
            break (answer, duration);
        }
        tries += 1;
        tokio::time::sleep(Duration::from_millis(work.config.retry_wait_ms)).await;
    };
    let (matches, extracts) =
        answer.as_ref().map_or((0, vec![String::new(); work.patterns.extracts.len()]), |answer| search(&work.patterns, answer));
    Outcome { room: None, shot, request, answer, duration, matches, extracts }
}

/// Lets as much time pass between requests as was asked for, whichever connection they go on.
async fn pace(work: &Work) {
    let (delay, jitter) = (work.config.delay_ms, work.config.jitter_ms);
    if delay == 0 && jitter == 0 {
        return;
    }
    let mut chance = [0; 8];
    let _ = openssl::rand::rand_bytes(&mut chance);
    let wait = Duration::from_millis(delay + u64::from_le_bytes(chance) % (jitter + 1));
    let slot = {
        let mut next = work.next.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = (*next).max(Instant::now());
        *next = slot + wait;
        slot
    };
    tokio::time::sleep_until(slot.into()).await;
}

/// On the connection that is open, or on a new one. With the time that it took.
async fn on_connection(work: &Work, request: &[u8], server: &mut Option<Server>) -> (Result<Answer, String>, Duration) {
    let mut begun = Instant::now();
    // What a server says without being asked belongs to an earlier request, and not to this one.
    if let Some(mut open) = server.take()
        && is_waiting(&mut open.connection).await
    {
        match exchange(&mut open.connection, request, &work.options, begun).await {
            Ok(answer) => {
                if answer.keep {
                    *server = Some(open);
                }
                return (Ok(answer), begun.elapsed());
            }
            // It was not there any more, which says nothing about the request.
            Err(Failure { gone: true, .. }) => begun = Instant::now(),
            Err(Failure { why, .. }) => return (Err(why), begun.elapsed()),
        }
    }
    let target = &work.config.target;
    let place = Place { host: target.host.clone(), port: target.port, tls: target.tls };
    let answer = async {
        let mut fresh = connect(&place, target.sni.as_deref(), offer(request), &work.options.route, false).await?;
        let answer = exchange(&mut fresh.connection, request, &work.options, begun).await.map_err(|failure| failure.why)?;
        if answer.keep {
            *server = Some(fresh);
        }
        Ok(answer)
    };
    let answer = answer.await;
    (answer, begun.elapsed())
}

async fn follow(work: &Work, request: &[u8]) -> Result<Answer, String> {
    let sent = send(&work.config.target, request, &work.options, &work.scope).await?;
    Ok(Answer {
        length: sent.body.len() as u64,
        head: sent.head,
        body: sent.body,
        cut: sent.cut,
        first_byte: sent.first_byte,
        problem: sent.problem,
        keep: false,
    })
}

fn search(patterns: &Patterns, answer: &Answer) -> (u64, Vec<String>) {
    if patterns.matches.is_empty() && patterns.extracts.is_empty() {
        return (0, Vec::new());
    }
    let encoding = parse_head(&answer.head).ok().flatten().and_then(|head| head.header("Content-Encoding").map(<[u8]>::to_vec));
    let opened = encoding.map(|encoding| decode_body(Some(&encoding), &answer.body, SEARCHED).bytes);
    let body = opened.as_deref().unwrap_or(&answer.body);
    let parts = [answer.head.as_slice(), body];
    let found = patterns.matches.iter().enumerate().filter(|(_, pattern)| parts.iter().any(|part| pattern.is_match(part)));
    let matches = found.fold(0, |bits, (at, _)| bits | 1u64.checked_shl(u32::try_from(at).unwrap_or(64)).unwrap_or(0));
    let extract = |pattern: &Regex| {
        let groups = parts.iter().find_map(|part| pattern.captures(part))?;
        let group = groups.get(1).or_else(|| groups.get(0))?;
        Some(String::from_utf8_lossy(group.as_bytes()).chars().take(LONGEST_EXTRACT).collect::<String>())
    };
    (matches, patterns.extracts.iter().map(|pattern| extract(pattern).unwrap_or_default()).collect())
}

fn milliseconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

fn write(database: &Database, id: u64, outcomes: &[Outcome]) -> Result<(), StoreError> {
    // Somebody may have deleted it while the last ones were on their way.
    if !database.prepare_cached("SELECT EXISTS(SELECT 1 FROM attack WHERE id = ?1)")?.query_row([id.cast_signed()], |row| row.get(0))? {
        return Ok(());
    }
    let mut statement = database.prepare_cached(
        "INSERT INTO attack_result(attack, number, position, payloads, request, status, length, duration_ms, first_byte_ms, error, matches,
                                   extracts, head, body, cut)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
    )?;
    for outcome in outcomes {
        let shot = &outcome.shot;
        let payloads: Vec<_> = shot.payloads.iter().map(|payload| String::from_utf8_lossy(payload)).collect();
        let answer = outcome.answer.as_ref().ok();
        let status = answer.and_then(|answer| parse_head(&answer.head).ok().flatten()).and_then(|head| head.status());
        let nothing = Vec::new();
        statement.execute(params![
            id.cast_signed(),
            shot.number.cast_signed(),
            shot.position.and_then(|position| u32::try_from(position).ok()),
            serde_json::to_string(&payloads).unwrap_or_default(),
            outcome.request,
            status,
            answer.map_or(0, |answer| answer.length.cast_signed()),
            milliseconds(outcome.duration),
            answer.and_then(|answer| answer.first_byte).map(milliseconds),
            match &outcome.answer {
                Ok(answer) => answer.problem.as_ref(),
                Err(reason) => Some(reason),
            },
            outcome.matches.cast_signed(),
            serde_json::to_string(&outcome.extracts).unwrap_or_default(),
            answer.map_or(&nothing, |answer| &answer.head),
            answer.map_or(&nothing, |answer| &answer.body),
            answer.is_some_and(|answer| answer.cut),
        ])?;
    }
    Ok(())
}

// What is kept in the project.

pub(crate) fn create(store: &Store, name: &str, config: &Config, total: Option<u64>) -> Result<u64, StoreError> {
    let (name, config) = (name.to_owned(), config.to_json());
    let started_ms = now_ms();
    store.write(move |database| {
        // Not one that had results before, or those that come late would be among the new ones.
        let id: i64 = database.query_row(
            "SELECT max(coalesce((SELECT max(id) FROM attack), 0), coalesce((SELECT max(attack) FROM attack_result), 0)) + 1",
            [],
            |row| row.get(0),
        )?;
        database.execute(
            "INSERT INTO attack(id, name, config, started_ms, done, total) VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            params![id, name, config, started_ms, total.map(u64::cast_signed)],
        )?;
        Ok(id.cast_unsigned())
    })
}

pub(crate) fn finish(store: &Store, id: u64, done: bool, problem: Option<String>) -> Result<(), StoreError> {
    store.write(move |database| {
        database.execute("UPDATE attack SET done = ?2, problem = ?3 WHERE id = ?1", params![id.cast_signed(), done, problem])?;
        Ok(())
    })
}

pub(crate) fn delete(store: &Store, id: u64) -> Result<(), StoreError> {
    store.write(move |database| {
        database.execute("DELETE FROM attack_result WHERE attack = ?1", [id.cast_signed()])?;
        database.execute("DELETE FROM attack WHERE id = ?1", [id.cast_signed()])?;
        // Every step gives back a page.
        let mut vacuum = database.prepare("PRAGMA incremental_vacuum")?;
        let mut pages = vacuum.query([])?;
        while pages.next()?.is_some() {}
        Ok(())
    })
}

/// As they are in the project. One that is running looks as if it had been stopped.
pub(crate) fn attacks(store: &Store) -> Result<Vec<AttackInfo>, StoreError> {
    store.read(|database| {
        let mut statement = database.prepare(
            "SELECT id, name, config, started_ms, done, total, problem,
                    (SELECT count(*) FROM attack_result WHERE attack = attack.id),
                    (SELECT count(*) FROM attack_result WHERE attack = attack.id AND status IS NULL AND error IS NOT NULL)
             FROM attack ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| {
            let config: String = row.get(2)?;
            Ok(Config::from_json(&config).ok().map(|config| {
                Ok::<_, rusqlite::Error>(AttackInfo {
                    id: row.get::<_, i64>(0)?.cast_unsigned(),
                    name: row.get(1)?,
                    started_ms: row.get(3)?,
                    phase: if row.get(4)? { Phase::Done } else { Phase::Stopped },
                    total: row.get::<_, Option<i64>>(5)?.map(i64::cast_unsigned),
                    problem: row.get(6)?,
                    sent: row.get::<_, i64>(7)?.cast_unsigned(),
                    failed: row.get::<_, i64>(8)?.cast_unsigned(),
                    config,
                })
            }))
        })?;
        let known: Vec<_> = rows.collect::<Result<_, _>>()?;
        Ok(known.into_iter().flatten().collect::<Result<_, _>>()?)
    })
}

/// The numbers of the results in this order, of those that have all words of `text` in them.
pub(crate) fn order(store: &Store, id: u64, column: ResultColumn, descending: bool, text: &str) -> Result<Vec<u64>, StoreError> {
    // The numbers are from the program, and never from anybody else.
    let column = match column {
        ResultColumn::Number => "number".to_owned(),
        ResultColumn::Payload(at) => format!("json_extract(payloads, '$[{at}]') COLLATE NOCASE"),
        ResultColumn::Position => "position".to_owned(),
        ResultColumn::Status => "status".to_owned(),
        ResultColumn::Length => "length".to_owned(),
        ResultColumn::Duration => "duration_ms".to_owned(),
        ResultColumn::FirstByte => "first_byte_ms".to_owned(),
        ResultColumn::Error => "error".to_owned(),
        ResultColumn::Matches(at) => format!("(matches >> {}) & 1", at.min(63)),
        ResultColumn::Extracts(at) => format!("json_extract(extracts, '$[{at}]') COLLATE NOCASE"),
    };
    let direction = if descending { "DESC" } else { "ASC" };
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    store.read(|database| {
        // Without words nothing but the index has to be read.
        let shown = if words.is_empty() {
            "''"
        } else {
            "payloads || ' ' || coalesce(status, '') || ' ' || coalesce(error, '') || ' ' || extracts"
        };
        let sql = format!("SELECT number, {shown} FROM attack_result WHERE attack = ?1 ORDER BY {column} {direction}, number");
        let mut statement = database.prepare(&sql)?;
        let mut rows = statement.query([id.cast_signed()])?;
        let mut numbers = Vec::new();
        while let Some(row) = rows.next()? {
            let fits = words.is_empty() || {
                let shown = row.get::<_, String>(1)?.to_lowercase();
                words.iter().all(|word| shown.contains(word))
            };
            if fits {
                numbers.push(row.get::<_, i64>(0)?.cast_unsigned());
            }
        }
        Ok(numbers)
    })
}

pub(crate) fn rows(store: &Store, id: u64, numbers: &[u64], config: &Config) -> Result<Vec<ResultRow>, StoreError> {
    store.read(|database| {
        let mut statement = database.prepare(
            "SELECT position, payloads, status, length, duration_ms, first_byte_ms, error, matches, extracts
             FROM attack_result WHERE attack = ?1 AND number = ?2",
        )?;
        let mut found = Vec::with_capacity(numbers.len());
        for &number in numbers {
            let row = statement.query_row([id.cast_signed(), number.cast_signed()], |row| {
                let bits = row.get::<_, i64>(7)?.cast_unsigned();
                let texts = |text: String| serde_json::from_str(&text).unwrap_or_default();
                Ok(ResultRow {
                    number,
                    position: row.get(0)?,
                    payloads: texts(row.get(1)?),
                    status: row.get(2)?,
                    length: row.get::<_, i64>(3)?.cast_unsigned(),
                    duration_ms: row.get(4)?,
                    first_byte_ms: row.get(5)?,
                    error: row.get(6)?,
                    matches: (0..config.matches.len()).map(|at| bits >> at.min(63) & 1 == 1).collect(),
                    extracts: texts(row.get(8)?),
                })
            });
            found.extend(row.optional()?);
        }
        Ok(found)
    })
}

/// The request, the head and the body of the answer, whether that is cut, and what was wrong.
pub(crate) type Messages = (Vec<u8>, Vec<u8>, Vec<u8>, bool, Option<String>);

pub(crate) fn messages(store: &Store, id: u64, number: u64) -> Result<Option<Messages>, StoreError> {
    store.read(|database| {
        let sql = "SELECT request, head, body, cut, error FROM attack_result WHERE attack = ?1 AND number = ?2";
        let found = database.query_row(sql, [id.cast_signed(), number.cast_signed()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
        });
        Ok(found.optional()?)
    })
}

/// An attack that is being prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: u64,
    pub name: String,
    pub config: Config,
}

pub(crate) fn tabs(store: &Store) -> Result<Vec<Tab>, StoreError> {
    store.read(|database| {
        let mut statement = database.prepare("SELECT id, name, config FROM intruder_tab ORDER BY id")?;
        let rows = statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))?;
        let rows: Vec<_> = rows.collect::<Result<_, _>>()?;
        let tab = |(id, name, config): (i64, String, String)| {
            Some(Tab { id: id.cast_unsigned(), name, config: Config::from_json(&config).ok()? })
        };
        Ok(rows.into_iter().filter_map(tab).collect())
    })
}

pub(crate) fn add_tab(store: &Store, name: Option<&str>, config: &Config) -> Result<u64, StoreError> {
    let (name, config) = (name.map(str::to_owned), config.to_json());
    store.write(move |database| {
        let next: i64 = database.query_row("SELECT coalesce(max(CAST(name AS INTEGER)), 0) + 1 FROM intruder_tab", [], |row| row.get(0))?;
        database
            .execute("INSERT INTO intruder_tab(name, config) VALUES (?1, ?2)", params![name.unwrap_or_else(|| next.to_string()), config])?;
        Ok(database.last_insert_rowid().cast_unsigned())
    })
}

pub(crate) fn save_tab(store: &Store, id: u64, name: &str, config: &Config) {
    let (name, config) = (name.to_owned(), config.to_json());
    store.write_later(move |database| {
        database.execute("UPDATE intruder_tab SET name = ?2, config = ?3 WHERE id = ?1", params![id.cast_signed(), name, config])?;
        Ok(())
    });
}

pub(crate) fn close_tab(store: &Store, id: u64) -> Result<(), StoreError> {
    store.write(move |database| {
        database.execute("DELETE FROM intruder_tab WHERE id = ?1", [id.cast_signed()])?;
        Ok(())
    })
}
