//! Messages that wait until somebody has looked at them.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::oneshot;

use crate::replace::{Ready, Rules};
use crate::scope::Scope;
use crate::store::Side;

/// Larger ones pass. Nobody edits them by hand, and all of it has to be in memory.
pub(crate) const LARGEST: usize = 32 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterceptConfig {
    pub enabled: bool,
    /// Also responses, and not only requests.
    pub responses: bool,
    pub in_scope_only: bool,
    /// Leaves out pictures, fonts, styles and scripts.
    pub skip_static: bool,
}

impl Default for InterceptConfig {
    fn default() -> InterceptConfig {
        InterceptConfig { enabled: false, responses: false, in_scope_only: false, skip_static: true }
    }
}

/// A message that waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub id: u64,
    /// The row that it belongs to.
    pub exchange: u64,
    pub side: Side,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    /// Of the body as it is shown.
    pub length: u64,
    pub since_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Forward {
        /// The whole message if it was changed. Its length is made to fit.
        edited: Option<Vec<u8>>,
        /// Whether the response to this request waits as well.
        hold_response: bool,
    },
    Drop,
}

const PASS: Verdict = Verdict::Forward { edited: None, hold_response: false };

type Observer = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub struct Interceptor {
    state: Mutex<State>,
    observer: Mutex<Option<Observer>>,
}

#[derive(Default)]
struct State {
    config: InterceptConfig,
    scope: Scope,
    rules: Rules,
    ready: Arc<Ready>,
    queue: BTreeMap<u64, Waiting>,
    last: u64,
}

struct Waiting {
    held: Held,
    content: Vec<u8>,
    answer: oneshot::Sender<Verdict>,
}

/// What a message is asked for before it has to wait.
pub(crate) struct Question<'a> {
    pub side: Side,
    pub url: &'a str,
    /// The short name of what is in the body, for a response.
    pub kind: &'a str,
}

const STATIC: [&str; 22] = [
    "gif", "jpg", "jpeg", "png", "webp", "avif", "ico", "svg", "bmp", "css", "js", "mjs", "map", "woff", "woff2", "ttf", "otf", "eot",
    "mp4", "webm", "mp3", "ogg",
];

fn is_static(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default();
    name.rsplit_once('.').is_some_and(|(_, end)| STATIC.contains(&end.to_ascii_lowercase().as_str()))
}

impl Interceptor {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self) {
        let observer = self.observer.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(observer) = observer {
            observer();
        }
    }

    /// Called from other threads whenever the queue changes.
    pub fn observe(&self, observer: impl Fn() + Send + Sync + 'static) {
        *self.observer.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(observer));
    }

    pub fn config(&self) -> InterceptConfig {
        self.state().config.clone()
    }

    /// Turning it off lets everything go that waits.
    pub fn configure(&self, config: InterceptConfig) {
        let enabled = config.enabled;
        self.state().config = config;
        if !enabled {
            self.forward_all();
        }
    }

    pub fn set_scope(&self, scope: Scope) {
        self.state().scope = scope;
    }

    /// What is changed in every message, before it may have to wait.
    pub fn set_rules(&self, rules: Rules) {
        let mut state = self.state();
        state.ready = Arc::new(rules.ready());
        state.rules = rules;
    }

    pub fn rules(&self) -> Rules {
        self.state().rules.clone()
    }

    pub(crate) fn rules_for(&self, url: &str) -> Arc<Ready> {
        let state = self.state();
        if state.rules.in_scope_only && !state.scope.contains(url) { Arc::default() } else { state.ready.clone() }
    }

    /// Everything that waits, the oldest first.
    pub fn held(&self) -> Vec<Held> {
        self.state().queue.values().map(|waiting| waiting.held.clone()).collect()
    }

    /// The message as it is shown and can be edited: its head and its body, without chunks and not compressed.
    pub fn content(&self, id: u64) -> Option<Vec<u8>> {
        self.state().queue.get(&id).map(|waiting| waiting.content.clone())
    }

    /// Whether it was still waiting.
    pub fn answer(&self, id: u64, verdict: Verdict) -> bool {
        let Some(waiting) = self.state().queue.remove(&id) else { return false };
        let taken = waiting.answer.send(verdict).is_ok();
        self.tell();
        taken
    }

    pub fn forward_all(&self) {
        let all = std::mem::take(&mut self.state().queue);
        if all.is_empty() {
            return;
        }
        for waiting in all.into_values() {
            let _ = waiting.answer.send(PASS);
        }
        self.tell();
    }

    pub(crate) fn wants(&self, question: &Question<'_>) -> bool {
        let state = self.state();
        let config = &state.config;
        if !config.enabled || (question.side == Side::Response && !config.responses) {
            return false;
        }
        if config.skip_static {
            let plain = question.side == Side::Request || matches!(question.kind, "" | "HTML" | "JSON" | "XML" | "text");
            if is_static(question.url) || !plain {
                return false;
            }
        }
        !config.in_scope_only || state.scope.contains(question.url)
    }

    /// Puts a message into the queue. It leaves it with the ticket, whatever happens.
    pub(crate) fn hold(self: &Arc<Self>, mut held: Held, content: Vec<u8>) -> Ticket {
        let (answer, verdict) = oneshot::channel();
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        held.since_ms = i64::try_from(since.as_millis()).unwrap_or(i64::MAX);
        let mut state = self.state();
        state.last += 1;
        held.id = state.last;
        let id = held.id;
        if state.config.enabled {
            state.queue.insert(id, Waiting { held, content, answer });
        } else {
            // It was turned off while the message was still being read.
            let _ = answer.send(PASS);
        }
        drop(state);
        self.tell();
        Ticket { id, verdict, interceptor: self.clone() }
    }
}

pub(crate) struct Ticket {
    id: u64,
    verdict: oneshot::Receiver<Verdict>,
    interceptor: Arc<Interceptor>,
}

impl Ticket {
    pub async fn verdict(&mut self) -> Verdict {
        (&mut self.verdict).await.unwrap_or(PASS)
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.interceptor.state().queue.remove(&self.id).is_some() {
            self.interceptor.tell();
        }
    }
}
