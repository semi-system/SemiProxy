//! Requests that somebody works on, and everything that was sent with them. All of it lives in the project.

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use semi_http::parse_head;

use crate::sender::{Sent, Target};
use crate::store::{Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: u64,
    pub name: String,
    pub target: Target,
    /// As it is in the editor.
    pub request: Vec<u8>,
}

/// One request that was sent. Its messages are read on their own, because they can be large.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub target: Target,
    pub status: Option<u16>,
    pub length: u64,
    pub cut: bool,
    pub ip: String,
    pub tls_version: String,
    pub total_ms: u32,
    pub redirects: u32,
    /// Why there is no answer, or what is wrong with it.
    pub problem: Option<String>,
    pub sent_ms: i64,
}

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_millis()).unwrap_or(i64::MAX)
}

pub(crate) fn tabs(store: &Store) -> Result<Vec<Tab>, StoreError> {
    store.read(|connection| {
        let mut statement = connection.prepare("SELECT id, name, host, port, tls, sni, request FROM repeater_tab ORDER BY place, id")?;
        let rows = statement.query_map([], |row| {
            Ok(Tab {
                id: row.get::<_, i64>(0)?.cast_unsigned(),
                name: row.get(1)?,
                target: Target { host: row.get(2)?, port: row.get(3)?, tls: row.get(4)?, sni: row.get(5)? },
                request: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    })
}

/// Without a name it gets the next number, as in Burp.
pub(crate) fn add(store: &Store, name: Option<&str>, target: &Target, request: &[u8]) -> Result<u64, StoreError> {
    let (name, target, request) = (name.map(str::to_owned), target.clone(), request.to_vec());
    store.write(move |connection| {
        let next: i64 =
            connection.query_row("SELECT coalesce(max(CAST(name AS INTEGER)), 0) + 1 FROM repeater_tab", [], |row| row.get(0))?;
        connection.execute(
            "INSERT INTO repeater_tab(place, name, host, port, tls, sni, request)
             VALUES ((SELECT coalesce(max(place), 0) + 1 FROM repeater_tab), ?1, ?2, ?3, ?4, ?5, ?6)",
            params![name.unwrap_or_else(|| next.to_string()), target.host, target.port, target.tls, target.sni, request],
        )?;
        Ok(connection.last_insert_rowid().cast_unsigned())
    })
}

pub(crate) fn save(store: &Store, tab: u64, name: &str, target: &Target, request: &[u8]) -> Result<(), StoreError> {
    let (name, target, request) = (name.to_owned(), target.clone(), request.to_vec());
    store.write(move |connection| {
        connection.execute(
            "UPDATE repeater_tab SET name = ?2, host = ?3, port = ?4, tls = ?5, sni = ?6, request = ?7 WHERE id = ?1",
            params![tab.cast_signed(), name, target.host, target.port, target.tls, target.sni, request],
        )?;
        Ok(())
    })
}

pub(crate) fn close(store: &Store, tab: u64) -> Result<(), StoreError> {
    store.write(move |connection| {
        connection.execute("DELETE FROM repeater_entry WHERE tab = ?1", [tab.cast_signed()])?;
        connection.execute("DELETE FROM repeater_tab WHERE id = ?1", [tab.cast_signed()])?;
        Ok(())
    })
}

/// What was sent, and what came of it. Nothing is kept if the tab was closed meanwhile.
pub(crate) fn remember(
    store: &Store,
    tab: u64,
    target: &Target,
    request: Vec<u8>,
    result: Result<Sent, String>,
    total_ms: u32,
) -> Result<Option<u64>, StoreError> {
    let first = target.clone();
    store.write(move |connection| {
        let there = connection.query_row("SELECT 1 FROM repeater_tab WHERE id = ?1", [tab.cast_signed()], |_| Ok(())).optional()?;
        if there.is_none() {
            return Ok(None);
        }
        let (sent, problem) = match result {
            Ok(sent) => {
                let problem = sent.problem.clone();
                (Some(sent), problem)
            }
            Err(reason) => (None, Some(reason)),
        };
        let target = sent.as_ref().map_or(&first, |sent| &sent.target);
        let nothing = Vec::new();
        connection.execute(
            "INSERT INTO repeater_entry(tab, host, port, tls, sni, request, head, body, cut, ip, tls_version, total_ms, redirects, problem, sent_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                tab.cast_signed(),
                target.host,
                target.port,
                target.tls,
                target.sni,
                // After a redirect it is not the one that was written any more.
                sent.as_ref().filter(|sent| sent.redirects > 0).map_or(&request, |sent| &sent.request),
                sent.as_ref().map_or(&nothing, |sent| &sent.head),
                sent.as_ref().map_or(&nothing, |sent| &sent.body),
                sent.as_ref().is_some_and(|sent| sent.cut),
                sent.as_ref().map_or("", |sent| &sent.ip),
                sent.as_ref().and_then(|sent| sent.tls.as_ref()).map_or("", |tls| &tls.version),
                total_ms,
                sent.as_ref().map_or(0, |sent| sent.redirects),
                problem,
                now_ms(),
            ],
        )?;
        Ok(Some(connection.last_insert_rowid().cast_unsigned()))
    })
}

pub(crate) fn entries(store: &Store, tab: u64) -> Result<Vec<u64>, StoreError> {
    store.read(|connection| {
        let mut statement = connection.prepare("SELECT id FROM repeater_entry WHERE tab = ?1 ORDER BY id")?;
        let rows = statement.query_map([tab.cast_signed()], |row| row.get::<_, i64>(0).map(i64::cast_unsigned))?;
        Ok(rows.collect::<Result<_, _>>()?)
    })
}

pub(crate) fn entry(store: &Store, id: u64) -> Result<Option<Entry>, StoreError> {
    store.read(|connection| {
        let found = connection.query_row(
            "SELECT host, port, tls, sni, head, length(body), cut, ip, tls_version, total_ms, redirects, problem, sent_ms
             FROM repeater_entry WHERE id = ?1",
            [id.cast_signed()],
            |row| {
                let head: Vec<u8> = row.get(4)?;
                Ok(Entry {
                    id,
                    target: Target { host: row.get(0)?, port: row.get(1)?, tls: row.get(2)?, sni: row.get(3)? },
                    status: parse_head(&head).ok().flatten().and_then(|head| head.status()),
                    length: row.get::<_, i64>(5)?.cast_unsigned(),
                    cut: row.get(6)?,
                    ip: row.get(7)?,
                    tls_version: row.get(8)?,
                    total_ms: row.get(9)?,
                    redirects: row.get(10)?,
                    problem: row.get(11)?,
                    sent_ms: row.get(12)?,
                })
            },
        );
        Ok(found.optional()?)
    })
}

/// The request as it was written, and the head and the body of the answer.
pub(crate) type Messages = (Vec<u8>, Vec<u8>, Vec<u8>);

pub(crate) fn messages(connection: &Connection, id: u64) -> Result<Option<Messages>, StoreError> {
    let sql = "SELECT request, head, body FROM repeater_entry WHERE id = ?1";
    Ok(connection.query_row(sql, [id.cast_signed()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).optional()?)
}
