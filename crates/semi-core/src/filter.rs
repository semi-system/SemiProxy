//! Which rows of a project are shown, and in which order.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use regex::bytes::{Regex, RegexBuilder};
use rusqlite::{Connection, OptionalExtension};
use semi_http::{decode_body, parse_head};

use crate::scope::Scope;
use crate::site::is_under;
use crate::store::{Message, Side, Store, StoreError, connect_reader, edited_message, message, url};

/// The classes of status codes, as bits of [`Filter::statuses`].
pub mod status {
    pub const INFORMATION: u8 = 1;
    pub const SUCCESS: u8 = 2;
    pub const REDIRECT: u8 = 4;
    pub const CLIENT_ERROR: u8 = 8;
    pub const SERVER_ERROR: u8 = 16;
    /// There is no response, or not yet.
    pub const NONE: u8 = 32;
}

/// The kinds of bodies, as bits of [`Filter::mimes`].
pub mod mime {
    pub const HTML: u8 = 1;
    pub const SCRIPT: u8 = 2;
    pub const CSS: u8 = 4;
    pub const JSON: u8 = 8;
    pub const XML: u8 = 16;
    pub const IMAGE: u8 = 32;
    pub const TEXT: u8 = 64;
    pub const OTHER: u8 = 128;
}

/// How much of a compressed body is searched.
const SEARCHED: usize = 64 << 20;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Words that all have to be there, or one regular expression. Upper and lower case are the same.
    pub text: String,
    pub regex: bool,
    /// Whether to look into the messages, and not only at what the table shows.
    pub bodies: bool,
    /// Bits of [`status`]. 0 is all of them.
    pub statuses: u8,
    /// Bits of [`mime`]. 0 is all of them.
    pub mimes: u8,
    /// Leaves out what the scope of the project does not have.
    pub in_scope: bool,
    /// Only this address and what is below it, or everything if it is empty.
    pub under: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Column {
    #[default]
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

/// Rows that are the same in this column stay in the order in which they came.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

/// Stops a search from another thread.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterError {
    /// What is wrong with it, and where.
    BadRegex(String),
    Cancelled,
    Store(StoreError),
}

impl From<StoreError> for FilterError {
    fn from(error: StoreError) -> FilterError {
        FilterError::Store(error)
    }
}

impl From<rusqlite::Error> for FilterError {
    fn from(error: rusqlite::Error) -> FilterError {
        FilterError::Store(error.into())
    }
}

/// A filter that is ready to be asked.
struct Matcher {
    patterns: Vec<Regex>,
    bodies: bool,
    statuses: u8,
    mimes: u8,
    scope: Option<Scope>,
    under: String,
}

const COLUMNS: &str = "id, host, port, tls, method, target, status, mime, title, notes";

impl Matcher {
    fn new(filter: &Filter, scope: Option<Scope>) -> Result<Matcher, FilterError> {
        let build = |pattern: &str| RegexBuilder::new(pattern).case_insensitive(true).multi_line(true).build();
        let patterns = if filter.regex {
            if filter.text.is_empty() { vec![] } else { vec![build(&filter.text).map_err(|error| FilterError::BadRegex(explain(&error)))?] }
        } else {
            let words = filter.text.split_whitespace().map(|word| build(&regex::escape(word)));
            words.collect::<Result<_, _>>().map_err(|error| FilterError::BadRegex(explain(&error)))?
        };
        Ok(Matcher { patterns, bodies: filter.bodies, statuses: filter.statuses, mimes: filter.mimes, scope, under: filter.under.clone() })
    }

    fn accepts(&self, connection: &Connection, row: &rusqlite::Row<'_>) -> Result<bool, FilterError> {
        let status: Option<u16> = row.get(6)?;
        let class = match status {
            Some(100..=199) => status::INFORMATION,
            Some(200..=299) => status::SUCCESS,
            Some(300..=399) => status::REDIRECT,
            Some(400..=499) => status::CLIENT_ERROR,
            Some(_) => status::SERVER_ERROR,
            None => status::NONE,
        };
        if self.statuses != 0 && self.statuses & class == 0 {
            return Ok(false);
        }
        if self.mimes != 0 && self.mimes & group(row.get_ref(7)?.as_str().unwrap_or_default()) == 0 {
            return Ok(false);
        }
        let text = |at: usize| -> rusqlite::Result<&str> { Ok(row.get_ref(at)?.as_str()?) };
        let address = || Ok::<_, rusqlite::Error>(url(row.get(3)?, text(1)?, row.get(2)?, text(5)?));
        if !self.under.is_empty() && !is_under(&address()?, &self.under) {
            return Ok(false);
        }
        if let Some(scope) = &self.scope
            && !scope.contains(&address()?)
        {
            return Ok(false);
        }
        if self.patterns.is_empty() {
            return Ok(true);
        }
        let shown = format!(
            "{} {} {}\n{}\n{}",
            text(4)?,
            address()?,
            status.map_or(String::new(), |status| status.to_string()),
            text(8)?,
            text(9)?
        );
        let mut missing: Vec<_> = self.patterns.iter().filter(|pattern| !pattern.is_match(shown.as_bytes())).collect();
        if missing.is_empty() || !self.bodies {
            return Ok(missing.is_empty());
        }
        let id = row.get::<_, i64>(0)?.cast_unsigned();
        for side in [Side::Request, Side::Response] {
            let Message { head, body, .. } = message(connection, id, side)?;
            let encoding = parse_head(&head).ok().flatten().and_then(|head| head.header("Content-Encoding").map(<[u8]>::to_vec));
            let body = if encoding.is_some() { decode_body(encoding.as_deref(), &body, SEARCHED).bytes } else { body };
            missing.retain(|pattern| !pattern.is_match(&head) && !pattern.is_match(&body));
            if let Some(edited) = edited_message(connection, id, side)? {
                missing.retain(|pattern| !pattern.is_match(&edited.head) && !pattern.is_match(&edited.body));
            }
            if missing.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn group(kind: &str) -> u8 {
    match kind {
        "HTML" => mime::HTML,
        "script" => mime::SCRIPT,
        "CSS" => mime::CSS,
        "JSON" => mime::JSON,
        "XML" => mime::XML,
        "SVG" | "PNG" | "JPEG" | "GIF" | "WebP" | "image" => mime::IMAGE,
        "text" => mime::TEXT,
        _ => mime::OTHER,
    }
}

/// The library draws a picture of some lines. This is the same in one line.
pub(crate) fn explain(error: &regex::Error) -> String {
    let text = error.to_string();
    let what = text.lines().find_map(|line| line.strip_prefix("error: ")).unwrap_or("the expression is too large");
    let place = text.lines().find(|line| line.trim_start().starts_with('^')).and_then(|line| line.find('^'));
    match place {
        // It is indented by four spaces.
        Some(place) if place >= 4 => format!("{what} at character {}", place - 3),
        _ => what.to_owned(),
    }
}

impl Store {
    /// What the user of this project works on.
    pub fn scope(&self) -> Scope {
        self.setting("scope").and_then(|text| Scope::from_json(&text)).unwrap_or_default()
    }

    /// The ids of the rows that the filter lets through. It reads from the file for itself, so that nobody has to wait for it.
    pub fn query(&self, filter: &Filter, sort: &Sort, cancel: &Cancel) -> Result<Vec<u64>, FilterError> {
        let matcher = Matcher::new(filter, filter.in_scope.then(|| self.scope()))?;
        let connection = connect_reader(&self.path())?;
        let column = match sort.column {
            Column::Id => "id",
            Column::Host => "host COLLATE NOCASE",
            Column::Method => "method",
            Column::Url => "target COLLATE NOCASE",
            Column::Params => "params",
            Column::Edited => "edited",
            Column::Status => "status",
            Column::Length => "length",
            Column::Mime => "mime COLLATE NOCASE",
            Column::Title => "title COLLATE NOCASE",
            Column::Notes => "notes COLLATE NOCASE",
            Column::Tls => "tls_version",
            Column::Ip => "ip",
            Column::Time => "duration_ms",
        };
        let direction = if sort.descending { "DESC" } else { "ASC" };
        let mut statement = connection.prepare(&format!("SELECT {COLUMNS} FROM exchange ORDER BY {column} {direction}, id"))?;
        let mut rows = statement.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            if cancel.is_cancelled() {
                return Err(FilterError::Cancelled);
            }
            if matcher.accepts(&connection, row)? {
                found.push(row.get::<_, i64>(0)?.cast_unsigned());
            }
        }
        Ok(found)
    }

    /// Those of the given rows that the filter lets through, in the same order.
    pub fn matching(&self, ids: &[u64], filter: &Filter) -> Result<Vec<u64>, FilterError> {
        let matcher = Matcher::new(filter, filter.in_scope.then(|| self.scope()))?;
        let connection = connect_reader(&self.path())?;
        let mut statement = connection.prepare(&format!("SELECT {COLUMNS} FROM exchange WHERE id = ?1"))?;
        let mut found = Vec::new();
        for &id in ids {
            let accepted = statement.query_row([id.cast_signed()], |row| Ok(matcher.accepts(&connection, row))).optional()?;
            if accepted.unwrap_or(Ok(false))? {
                found.push(id);
            }
        }
        Ok(found)
    }
}
