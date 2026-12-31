//! For those who wait for an answer, instead of being told by an event. None of it is for the thread of the interface.

use std::time::Instant;

use tokio::runtime::Handle;

use super::{Engine, Event, MessageView, SHOWN, locked, make_view, view_message};
use crate::intruder::runner::{self, ResultColumn, ResultRow};
use crate::repeater;
use crate::sender::{SendOptions, Sent, Target, send};
use crate::store::{Message, Side, StoreError, Version};
use crate::websocket::{self, WsFilter, WsRow};

impl Engine {
    pub fn handle(&self) -> Handle {
        self.shared.handle.clone()
    }

    /// Passes something on to the interface.
    pub fn tell(&self, event: Event) {
        self.shared.events.push(event);
    }

    /// A message as it was passed on. `None` if there is no such row.
    pub fn message(&self, id: u64, side: Side) -> Result<Option<MessageView>, StoreError> {
        let store = self.store();
        if store.rows(&[id])?.is_empty() {
            return Ok(None);
        }
        Ok(Some(match store.message_of(id, side, Version::Edited)? {
            Some(message) => MessageView { versions: true, ..make_view(message, true, None) },
            None => view_message(&store, id, side)?,
        }))
    }

    /// How many results of an attack have all these words, and some of them. What somebody looks at in a window does not change.
    pub fn attack_rows(
        &self,
        id: u64,
        column: ResultColumn,
        descending: bool,
        text: &str,
        from: usize,
        count: usize,
    ) -> Result<(usize, Vec<ResultRow>), String> {
        let store = self.store();
        let info = self.attacks().into_iter().find(|attack| attack.id == id).ok_or("There is no such attack")?;
        let failed = |error: StoreError| error.to_string();
        let numbers = runner::order(&store, id, column, descending, text).map_err(failed)?;
        let some: Vec<_> = numbers.iter().skip(from).take(count).copied().collect();
        Ok((numbers.len(), runner::rows(&store, id, &some, &info.config).map_err(failed)?))
    }

    pub fn attack_message(&self, id: u64, number: u64, side: Side) -> Result<Option<MessageView>, StoreError> {
        let Some((sent, head, body, cut, problem)) = runner::messages(&self.store(), id, number)? else { return Ok(None) };
        Ok(Some(if side == Side::Request {
            let (head, body) = semi_http::message_parts(&sent);
            make_view(Message { head: head.to_vec(), body: body.to_vec(), cut: false }, true, None)
        } else {
            make_view(Message { head, body, cut }, problem.is_none(), problem)
        }))
    }

    /// The newest messages of WebSockets before this one, with what was said.
    pub fn frames_before(
        &self,
        filter: &WsFilter,
        exchange: Option<u64>,
        before: u64,
        count: usize,
    ) -> Result<Vec<(WsRow, Vec<u8>)>, StoreError> {
        let store = self.store();
        let ids = websocket::search(&store, filter, exchange, before, count)?;
        let mut found = Vec::new();
        for row in websocket::rows(&store, &ids)? {
            let content = websocket::content(&store, row.id)?.map(|(data, _)| data).unwrap_or_default();
            found.push((row, content));
        }
        Ok(found)
    }

    /// Sends a request for a tab of the Repeater, where it is kept with its answer.
    /// Tells the number under which it is kept as well.
    pub async fn send_now(&self, tab: u64, target: &Target, request: &[u8], options: &SendOptions) -> (Option<u64>, Result<Sent, String>) {
        let store = self.store();
        let route = locked(&self.shared.config).upstream.clone();
        let options = SendOptions { route, body_limit: SHOWN as u64, ..options.clone() };
        let begun = Instant::now();
        let result = send(target, request, &options, &store.scope()).await;
        let total_ms = u32::try_from(begun.elapsed().as_millis()).unwrap_or(u32::MAX);
        let (events, kept) = (self.shared.events.clone(), result.clone());
        let (target, request) = (target.clone(), request.to_vec());
        let kept = tokio::task::spawn_blocking(move || {
            let entry = repeater::remember(&store, tab, &target, request, kept, total_ms).ok().flatten()?;
            events.push(Event::RepeaterDone { tab, entry });
            Some(entry)
        });
        (kept.await.ok().flatten(), result)
    }

    /// The target and both messages of something that was sent from the Repeater.
    pub fn entry(&self, id: u64) -> Result<Option<(Target, MessageView, MessageView)>, StoreError> {
        let store = self.store();
        let Some(entry) = repeater::entry(&store, id)? else { return Ok(None) };
        let (sent, head, body) = store.read(|connection| repeater::messages(connection, id))?.unwrap_or_default();
        let (request_head, request_body) = semi_http::message_parts(&sent);
        let request = Message { head: request_head.to_vec(), body: request_body.to_vec(), cut: false };
        let response = Message { head, body, cut: entry.cut };
        Ok(Some((entry.target, make_view(request, true, None), make_view(response, entry.problem.is_none(), entry.problem))))
    }

    /// Another one for every project that is opened: numbers of rows only mean something together with it.
    pub fn project_number(&self) -> u64 {
        locked(&self.shared.project).number
    }
}

/// An answer in the way it is shown.
pub fn view_sent(sent: &Sent) -> MessageView {
    let message = Message { head: sent.head.clone(), body: sent.body.clone(), cut: sent.cut };
    make_view(message, sent.problem.is_none(), sent.problem.clone())
}
