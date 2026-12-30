//! The hosts and folders of everything that was seen, as a tree.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::{OptionalExtension, Row};

use crate::store::{Store, StoreError, connect_reader, url};

/// New requests are put into the tree together.
const EVERY: Duration = Duration::from_millis(100);
/// Below so many folders the rest of a path is one name.
const DEEPEST: usize = 40;

/// Whether an address is this one, or something below it. A query does not make it another one.
pub fn is_under(address: &str, above: &str) -> bool {
    address.strip_prefix(above).is_some_and(|rest| rest.is_empty() || above.ends_with('/') || rest.starts_with(['/', '?', '#']))
}

#[derive(Debug, Default)]
pub struct Site {
    top: Node,
}

#[derive(Debug, Default)]
struct Node {
    children: BTreeMap<String, Node>,
    /// It was asked for itself, and not only something below it.
    requested: bool,
    /// Something here or below is in scope.
    in_scope: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteItem {
    pub name: String,
    pub url: String,
    pub has_children: bool,
    pub requested: bool,
}

impl Site {
    pub fn add(&mut self, address: &str, in_scope: bool) {
        let end = address.find(['?', '#']).unwrap_or(address.len());
        let host = address.find("://").map_or(0, |at| at + 3);
        let host = address[host..end].find('/').map_or(end, |at| host + at);
        // The last one is empty for a folder, which stands for itself.
        let path = address[host..end].strip_prefix('/').unwrap_or_default();
        let path = path.strip_suffix('/').unwrap_or(path);
        let mut node = self.top.children.entry(address[..host].to_owned()).or_default();
        node.in_scope |= in_scope;
        if !path.is_empty() {
            for name in path.splitn(DEEPEST, '/') {
                node = node.children.entry(name.to_owned()).or_default();
                node.in_scope |= in_scope;
            }
        }
        node.requested = true;
    }

    /// What is below the node to which these names lead, in the order of the names. Without names these are the hosts.
    pub fn children(&self, names: &[String], in_scope_only: bool) -> Vec<SiteItem> {
        let mut node = &self.top;
        for name in names {
            let Some(next) = node.children.get(name) else { return Vec::new() };
            node = next;
        }
        let above = names.join("/");
        let item = |(name, node): (&String, &Node)| SiteItem {
            name: name.clone(),
            url: if names.is_empty() { name.clone() } else { format!("{above}/{name}") },
            has_children: node.children.values().any(|child| child.in_scope || !in_scope_only),
            requested: node.requested,
        };
        node.children.iter().filter(|(_, node)| node.in_scope || !in_scope_only).map(item).collect()
    }
}

pub(crate) enum SiteWork {
    /// The project they belong to, and rows that may be new.
    Rows(u64, Vec<u64>),
    Project(u64, Arc<Store>),
    Scope,
    Stop,
}

/// Keeps the tree complete, on a thread of its own.
pub(crate) struct Keeper {
    pub site: Arc<Mutex<Site>>,
    pub project: u64,
    pub store: Arc<Store>,
    /// Told whether the tree is another one, and has not only grown.
    pub changed: Box<dyn Fn(bool) + Send>,
}

impl Keeper {
    pub fn run(mut self, queue: &Receiver<SiteWork>) {
        let mut seen: Vec<bool> = Vec::new();
        let mut waiting: Vec<u64> = Vec::new();
        let mut anew = true;
        let mut due = Some(Instant::now());
        loop {
            let work = match due {
                Some(at) => queue.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => queue.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match work {
                Ok(SiteWork::Rows(project, ids)) => {
                    if project == self.project {
                        waiting.extend(ids);
                        due.get_or_insert(Instant::now() + EVERY);
                    }
                }
                Ok(SiteWork::Project(project, store)) => {
                    (self.project, self.store) = (project, store);
                    anew = true;
                    due = Some(Instant::now());
                }
                Ok(SiteWork::Scope) => {
                    anew = true;
                    due = Some(Instant::now());
                }
                Ok(SiteWork::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    due = None;
                    let remade = std::mem::take(&mut anew);
                    if remade {
                        seen.clear();
                        waiting.clear();
                    }
                    // What cannot be read now is there when the project is opened again.
                    if self.read(remade, &mut seen, &mut waiting).unwrap_or(false) || remade {
                        (self.changed)(remade);
                    }
                }
            }
        }
    }

    /// Puts all rows into a new tree, or those that wait into the one that is there. Tells whether there was anything new.
    fn read(&self, all: bool, seen: &mut Vec<bool>, waiting: &mut Vec<u64>) -> Result<bool, StoreError> {
        const COLUMNS: &str = "SELECT id, tls, host, port, target, method FROM exchange";
        let scope = self.store.scope();
        let mut anew = Site::default();
        let mut found = Vec::new();
        {
            let connection = connect_reader(&self.store.path())?;
            if all {
                let mut statement = connection.prepare(COLUMNS)?;
                let mut rows = statement.query([])?;
                while let Some(row) = rows.next()? {
                    if let Some(address) = take(row, seen)? {
                        anew.add(&address, scope.contains(&address));
                    }
                }
            } else {
                let mut statement = connection.prepare(&format!("{COLUMNS} WHERE id = ?1"))?;
                for id in waiting.drain(..) {
                    if !seen.get(place(id)).is_some_and(|seen| *seen) {
                        found.extend(statement.query_row([id.cast_signed()], |row| take(row, seen)).optional()?.flatten());
                    }
                }
            }
        }
        let mut site = self.site.lock().unwrap_or_else(PoisonError::into_inner);
        if all {
            *site = anew;
        }
        for address in &found {
            site.add(address, scope.contains(address));
        }
        Ok(!found.is_empty())
    }
}

fn place(id: u64) -> usize {
    usize::try_from(id).unwrap_or(usize::MAX)
}

/// The address of a row that was not there before. Tunnels have none.
fn take(row: &Row<'_>, seen: &mut Vec<bool>) -> rusqlite::Result<Option<String>> {
    let id = place(row.get::<_, i64>(0)?.cast_unsigned());
    if seen.len() <= id {
        seen.resize(id + 1, false);
    }
    if std::mem::replace(&mut seen[id], true) || row.get_ref(5)?.as_str()? == "CONNECT" {
        return Ok(None);
    }
    Ok(Some(url(row.get(1)?, row.get_ref(2)?.as_str()?, row.get(3)?, row.get_ref(4)?.as_str()?)))
}
