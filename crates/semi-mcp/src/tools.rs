//! What an AI can do.

use std::sync::{Arc, Weak};

use semi_core::codec::{self, Codec};
use semi_core::compare::{Difference, Unit, compare};
use semi_core::engine::direct::view_sent;
use semi_core::engine::{Engine, Event, MessageView};
use semi_core::filter::{Cancel, Column, Filter, Sort, mime, status};
use semi_core::intruder::attack::Kind;
use semi_core::intruder::lists;
use semi_core::intruder::payloads::{PayloadSet, SIGNS};
use semi_core::intruder::runner::{Config, Match, Phase, ResultColumn};
use semi_core::intruder::template::clear_marks;
use semi_core::sender::{Redirects, SendOptions, Target, prepare, stays_inside};
use semi_core::store::{Side, State};
use semi_core::websocket::WsFilter;
use semi_http::parse_head;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::Rights;
use crate::secrets::Secrets;
use crate::stopped;

/// How much text an answer has if nobody asks for more, and at most.
const USUAL: usize = 20_000;
const MOST: usize = 200_000;
/// An attack that an AI starts is not larger than this.
const MOST_REQUESTS: u64 = 10_000;
/// The tab of the Repeater in which the user sees what was sent.
const TAB: &str = "AI";

pub(crate) struct Tools {
    pub engine: Weak<Engine>,
    pub rights: Rights,
    pub secrets: Secrets,
    /// Set when the server is turned off, or the program is closed.
    pub stop: watch::Receiver<bool>,
    /// Ends a search that nobody waits for any more.
    pub cancel: Cancel,
    /// Nobody can tell from the outside what the marks of projects are made of.
    pub key: [u8; 32],
}

type Outcome = Result<Value, String>;

const SENDING: [&str; 4] = ["send_request", "create_repeater_tab", "start_attack", "stop_attack"];

fn tool(name: &str, title: &str, about: &str, properties: Value, required: &[&str]) -> Value {
    let sends = SENDING.contains(&name);
    json!({
        "name": name,
        "title": title,
        "description": about,
        "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
        "annotations": {
            "title": title,
            "readOnlyHint": !sends,
            "destructiveHint": matches!(name, "send_request" | "start_attack"),
            "openWorldHint": matches!(name, "send_request" | "start_attack"),
        },
    })
}

impl Tools {
    pub fn list(&self) -> Vec<Value> {
        let number = |about: &str| json!({ "type": "integer", "minimum": 0, "description": about });
        let text = |about: &str| json!({ "type": "string", "description": about });
        let flag = |about: &str| json!({ "type": "boolean", "description": about });
        let url = "The whole address, such as https://example.com/api/items?page=1";
        let part = json!({
            "offset": number("The first character of each body to return. Use next_offset of the answer before"),
            "max_chars": number("How many characters of each body to return, 20000 if not given"),
        });
        let with = |mut properties: Value| {
            for (name, value) in part.as_object().into_iter().flatten() {
                properties[name] = value.clone();
            }
            properties
        };
        let all = vec![
            tool(
                "get_scope",
                "Scope and rights",
                "What the user is working on, and what you are allowed to do. Begin here.",
                json!({}),
                &[],
            ),
            tool(
                "search_history",
                "Search the HTTP history",
                "Requests that went through the proxy, the newest first. Returns one line for each; read them with get_exchange.",
                json!({
                    "text": text("Words that all have to be there, in any order, without regard to case"),
                    "regex": flag("text is one regular expression instead"),
                    "bodies": flag("Look into headers and bodies as well, which is slower"),
                    "under": text("Only this address and what is below it, such as https://example.com/api"),
                    "statuses": { "type": "array", "items": { "enum": ["1xx", "2xx", "3xx", "4xx", "5xx", "none"] } },
                    "types": { "type": "array", "items": { "enum": ["html", "script", "css", "json", "xml", "image", "text", "other"] } },
                    "in_scope": flag("Only what is in scope"),
                    "before_id": text("Only older ones than this id, to go on with the next page"),
                    "limit": number("50 if not given, 200 at most"),
                }),
                &[],
            ),
            tool(
                "get_exchange",
                "Read a request and its response",
                "Both messages of a row of the history, not compressed.",
                with(json!({ "id": text("From search_history") })),
                &["id"],
            ),
            tool(
                "site_map",
                "Hosts and folders",
                "What is directly below a place in the tree of everything that was seen. Without a path these are the hosts.",
                json!({
                    "path": { "type": "array", "items": { "type": "string" }, "description": "Names from the top, such as [\"https://example.com\", \"api\"]" },
                    "in_scope": flag("Only what is in scope"),
                }),
                &[],
            ),
            tool(
                "websocket_messages",
                "Messages of WebSockets",
                "What was said on WebSockets, the newest first.",
                json!({
                    "text": text("Words that all have to be in the message or its address"),
                    "exchange_id": text("Only of the connection that began with this request"),
                    "before_id": text("Only older ones than this id"),
                    "limit": number("50 if not given, 200 at most"),
                }),
                &[],
            ),
            tool(
                "attack_results",
                "Results of Intruder",
                "Without an id all attacks of the project. With one its results, or with a number as well both messages of that result.",
                with(json!({
                    "attack_id": text("From the list, or from start_attack"),
                    "number": number("A result, to read its messages"),
                    "text": text("Only results with all these words, such as a payload or 200"),
                    "sort": { "enum": ["number", "payload", "status", "length", "duration", "error"] },
                    "descending": flag("The largest first"),
                    "from": number("How many results to leave out at the start"),
                    "limit": number("50 if not given, 200 at most"),
                })),
                &[],
            ),
            tool(
                "get_sent",
                "Read what was sent",
                "Both messages of something that was sent with send_request, without sending it again.",
                with(json!({ "entry_id": text("From send_request") })),
                &["entry_id"],
            ),
            tool(
                "convert",
                "Encode, decode, hash",
                "Changes how a text is written. guess finds out how it was encoded.",
                json!({
                    "text": text("What to change"),
                    "as": { "enum": ["encode", "decode", "hash", "guess"] },
                    "with": text("url, url_all, html, base64, hex or gzip; or a hash such as MD5 or SHA-256. Bytes that are no text come back in hex"),
                }),
                &["text", "as"],
            ),
            tool(
                "compare",
                "Compare two responses",
                "What is different between the responses of two rows of the history.",
                json!({ "first_id": text("From search_history"), "second_id": text("From search_history") }),
                &["first_id", "second_id"],
            ),
            tool(
                "send_request",
                "Send a request",
                "Sends one request and returns the response. Only to what is in scope. It is kept in the tab AI of Repeater.",
                json!({
                    "url": text(url),
                    "max_chars": number("How many characters of the answer to return, 20000 if not given. The rest is read with get_sent"),
                    "method": text("GET if not given"),
                    "headers": { "type": "array", "items": { "type": "string" }, "description": "Lines such as \"Accept: */*\". Host and Content-Length are added if they are missing" },
                    "body": text("The body as text"),
                    "raw": text("The whole request as it should go out, in place of method, headers and body. Its path begins with /, and the url still says where to"),
                    "follow_redirects": flag("Follow redirects inside of the scope"),
                    "http2": flag("Use HTTP/2"),
                }),
                &["url"],
            ),
            tool(
                "create_repeater_tab",
                "Put a request into Repeater",
                "Gives the user a request to look at, change and send. Nothing is sent.",
                json!({ "url": text(url), "raw": text("The whole request"), "name": text("For the tab") }),
                &["url", "raw"],
            ),
            tool(
                "start_attack",
                "Start an attack of Intruder",
                "Sends many versions of a request, 10000 at most, only to what is in scope. Returns at once; read what comes with attack_results.",
                json!({
                    "url": text(url),
                    "raw": text("The whole request, with § on both sides of every place for a payload"),
                    "type": { "enum": ["sniper", "battering_ram", "pitchfork", "cluster_bomb"], "description": "sniper if not given: one set, one place after the other. pitchfork and cluster_bomb need a set for every place" },
                    "payloads": {
                        "type": "array",
                        "description": "One set, or one for every place",
                        "items": {
                            "type": "object",
                            "properties": {
                                "items": { "type": "array", "items": { "type": "string" } },
                                "numbers": { "type": "object", "properties": { "from": { "type": "integer" }, "to": { "type": "integer" }, "step": { "type": "integer" }, "digits": { "type": "integer" } } },
                                "list": { "enum": lists::names().collect::<Vec<_>>() },
                            },
                        },
                    },
                    "url_encode": flag("Encode what has a meaning in an address, true if not given"),
                    "connections": number("At the same time, 5 if not given, 50 at most"),
                    "delay_ms": number("Between two requests"),
                    "matches": { "type": "array", "items": { "type": "string" }, "description": "Texts to look for in every answer" },
                    "extracts": { "type": "array", "items": { "type": "string" }, "description": "Regular expressions whose first group is shown for every answer" },
                }),
                &["url", "raw", "payloads"],
            ),
            tool(
                "stop_attack",
                "Stop an attack",
                "Only one that you have started. What was sent already stays.",
                json!({ "attack_id": text("From start_attack") }),
                &["attack_id"],
            ),
        ];
        // What is not allowed is not offered.
        all.into_iter().filter(|tool| self.rights.send || !SENDING.contains(&tool["name"].as_str().unwrap_or_default())).collect()
    }

    /// `None` if there is no such tool.
    pub async fn call(self: &Arc<Tools>, name: &str, arguments: &Value) -> Option<Outcome> {
        let engine = self.engine.upgrade()?;
        let sends = SENDING.contains(&name);
        let outcome = if sends && !self.rights.send {
            Err("The user only lets you read. They can allow sending in the settings of SemiProxy".to_owned())
        } else if name == "send_request" {
            let mut stop = self.stop.clone();
            tokio::select! {
                outcome = self.send_request(&engine, arguments) => outcome,
                () = stopped(&mut stop) => Err("SemiProxy was closed".into()),
            }
        } else {
            let run = match name {
                "get_scope" => Tools::get_scope,
                "search_history" => Tools::search_history,
                "get_exchange" => Tools::get_exchange,
                "site_map" => Tools::site_map,
                "websocket_messages" => Tools::websocket_messages,
                "attack_results" => Tools::attack_results,
                "convert" => Tools::convert,
                "compare" => Tools::compare,
                "create_repeater_tab" => Tools::create_repeater_tab,
                "start_attack" => Tools::start_attack,
                "stop_attack" => Tools::stop_attack,
                "get_sent" => Tools::get_sent,
                _ => return None,
            };
            let before = engine.project_number();
            let (tools, inside, arguments) = (self.clone(), engine.clone(), arguments.clone());
            let run = tokio::task::spawn_blocking(move || run(&tools, &inside, &arguments));
            let outcome = run.await.unwrap_or_else(|_| Err("Something went wrong inside SemiProxy".into()));
            // What was read may be of both.
            if !sends && engine.project_number() != before { Err("Another project was opened just now. Ask again".into()) } else { outcome }
        };
        // The user sees what is done in their name, but not what was hidden.
        let detail = ["url", "text", "id", "attack_id", "path"].iter().find_map(|key| arguments.get(key)).map(|value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        });
        let detail = detail.unwrap_or_default().chars().take(200).collect();
        engine.tell(Event::AiCalled { tool: name.to_owned(), detail, problem: outcome.as_ref().err().cloned() });
        Some(outcome)
    }

    fn hide(&self, host: &str, text: &str) -> String {
        if self.rights.hide { self.secrets.hide(host, text) } else { text.to_owned() }
    }

    fn hide_all<'a>(&self, texts: impl IntoIterator<Item = (&'a str, &'a str)>) -> std::vec::IntoIter<String> {
        let texts = texts.into_iter();
        let hidden = if self.rights.hide { self.secrets.hide_all(texts) } else { texts.map(|(_, text)| text.to_owned()).collect() };
        hidden.into_iter()
    }

    fn hide_value(&self, host: &str, value: &str) -> String {
        if self.rights.hide { self.secrets.hide_value(host, value) } else { value.to_owned() }
    }

    /// Tells the projects apart that are opened one after the other, also if SemiProxy was started again.
    fn project(&self, engine: &Engine) -> String {
        let sum = openssl::sha::sha256(&[&self.key[..], &engine.project_number().to_be_bytes()].concat());
        sum[..3].iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The number that the user sees, with its project: whoever keeps it for long would mean something else in another one.
    fn id(&self, engine: &Engine, number: u64) -> Value {
        json!(format!("{number}@{}", self.project(engine)))
    }

    /// The number of an id. Without a project it comes from the user, and is one of what is open.
    fn given(&self, engine: &Engine, arguments: &Value, name: &str) -> Result<Option<u64>, String> {
        let text = match &arguments[name] {
            Value::Null => return Ok(None),
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let (number, project) = text.split_once('@').map_or((text.as_str(), None), |(number, project)| (number, Some(project)));
        if project.is_some_and(|project| project != self.project(engine)) {
            return Err(format!(
                "{text} is of another project, or from before SemiProxy was started again. Nothing was done. Search again"
            ));
        }
        number.trim().parse().map(Some).map_err(|_| format!("{name} is not an id: {text}"))
    }

    fn needed(&self, engine: &Engine, arguments: &Value, name: &str) -> Result<u64, String> {
        self.given(engine, arguments, name)?.ok_or_else(|| format!("{name} is missing"))
    }

    /// A request as it goes out, with everything that was hidden, and whether there was anything.
    fn request(&self, engine: &Engine, target: &Target, text: &str) -> Result<(Vec<u8>, bool), String> {
        let scope = engine.scope();
        let related = |other: &str| {
            [other, &target.host].iter().all(|host| scope.names(&format!("https://{host}/")) || scope.names(&format!("http://{host}/")))
        };
        let (text, secret) = self.secrets.reveal(&target.host, text, &related)?;
        // Whoever writes text mostly has line ends without a carriage return.
        let request = if text.contains("\r\n") {
            text.into_bytes()
        } else {
            let (head, body) = text.split_once("\n\n").unwrap_or((&text, ""));
            format!("{}\r\n\r\n{body}", head.trim_end().replace('\n', "\r\n")).into_bytes()
        };
        if secret {
            // The server, or one behind it, may hand it on to whoever is named here.
            let host = parse_head(&request).ok().flatten().and_then(|head| head.header("Host").map(<[u8]>::to_vec)).unwrap_or_default();
            let named = Target::from_url(&format!("http://{}/", String::from_utf8_lossy(&host))).map(|(named, _)| named.host);
            if named.is_some_and(|named| !named.eq_ignore_ascii_case(&target.host)) {
                return Err(
                    "The Host header names another host than the url, so the hidden values were not filled in and nothing was sent".into(),
                );
            }
        }
        Ok((request, secret))
    }

    /// Both parts of a message, or as much of them as was asked for.
    fn show(&self, host: &str, view: &MessageView, arguments: &Value) -> Value {
        let head = self.hide(host, &String::from_utf8_lossy(&view.head));
        let mut shown = json!({ "head": head.trim_end() });
        if !view.note.is_empty() {
            shown["note"] = json!(view.note);
        }
        let body = String::from_utf8_lossy(&view.pretty);
        if view.pretty.is_empty() {
            return shown;
        }
        if view.pretty.contains(&0) || body.matches('\u{fffd}').count() > view.pretty.len() / 20 {
            shown["body_note"] = json!(format!("{} bytes that are no text", view.pretty.len()));
            return shown;
        }
        let (offset, most) = (whole(arguments, "offset").unwrap_or(0), whole(arguments, "max_chars").unwrap_or(USUAL).min(MOST));
        // Hidden first, or a secret that is cut in two would not be found.
        let body = self.hide(host, &body);
        let total = body.chars().count();
        shown["body"] = json!(body.chars().skip(offset).take(most).collect::<String>());
        shown["body_chars"] = json!(total);
        if offset + most < total {
            shown["next_offset"] = json!(offset + most);
        }
        shown
    }

    fn get_scope(&self, engine: &Engine, _: &Value) -> Outcome {
        let rules = engine.scope().rules.into_iter().filter(|rule| rule.enabled);
        let rules: Vec<_> = rules
            .map(|rule| json!({ "rule": if rule.include { "include" } else { "exclude" }, "address": rule.text, "regex": rule.regex }))
            .collect();
        let store = engine.store();
        Ok(json!({
            "scope": rules,
            "you_may_send": self.rights.send,
            "secrets_are_hidden": self.rights.hide,
            "project": if store.is_temporary() { "temporary".into() } else { store.path().file_stem().unwrap_or_default().to_string_lossy().into_owned() },
            "requests_in_history": store.count(),
        }))
    }

    fn search_history(&self, engine: &Engine, arguments: &Value) -> Outcome {
        const STATUSES: [(&str, u8); 6] = [
            ("1xx", status::INFORMATION),
            ("2xx", status::SUCCESS),
            ("3xx", status::REDIRECT),
            ("4xx", status::CLIENT_ERROR),
            ("5xx", status::SERVER_ERROR),
            ("none", status::NONE),
        ];
        const TYPES: [(&str, u8); 8] = [
            ("html", mime::HTML),
            ("script", mime::SCRIPT),
            ("css", mime::CSS),
            ("json", mime::JSON),
            ("xml", mime::XML),
            ("image", mime::IMAGE),
            ("text", mime::TEXT),
            ("other", mime::OTHER),
        ];
        let filter = Filter {
            text: text(arguments, "text").to_owned(),
            regex: flag(arguments, "regex"),
            bodies: flag(arguments, "bodies"),
            statuses: bits(arguments, "statuses", &STATUSES)?,
            mimes: bits(arguments, "types", &TYPES)?,
            in_scope: flag(arguments, "in_scope"),
            under: text(arguments, "under").to_owned(),
        };
        let store = engine.store();
        let ids = store.query(&filter, &Sort { column: Column::Id, descending: true }, &self.cancel).map_err(|error| match error {
            semi_core::filter::FilterError::BadRegex(why) => format!("The regular expression is wrong: {why}"),
            other => format!("{other:?}"),
        })?;
        let before = self.given(engine, arguments, "before_id")?.unwrap_or(u64::MAX);
        let some: Vec<_> = ids.iter().copied().filter(|id| *id < before).take(limit(arguments)).collect();
        let rows = store.rows(&some).map_err(|error| error.to_string())?;
        let urls: Vec<_> = rows.iter().map(semi_core::store::Row::url).collect();
        let texts =
            rows.iter().zip(&urls).flat_map(|(row, url)| [url, &row.title, &row.notes].map(|text| (row.host.as_str(), text.as_str())));
        let mut hidden = self.hide_all(texts);
        let mut next = || hidden.next().unwrap_or_default();
        let rows = rows.iter().map(|row| {
            let mut shown = json!({
                "id": self.id(engine, row.id),
                "method": row.method,
                "url": next(),
                "status": row.status,
                "length": row.length,
                "type": row.mime,
                "time_ms": row.started_ms,
            });
            for (name, value) in [("title", next()), ("notes", next())] {
                if !value.is_empty() {
                    shown[name] = json!(value);
                }
            }
            if row.edited {
                shown["edited"] = json!(true);
            }
            if let Some(error) = row.error.as_ref().filter(|_| row.state != State::Done) {
                shown["error"] = json!(error);
            }
            shown
        });
        let rows: Vec<_> = rows.collect();
        let mut answer = json!({ "found": ids.len(), "requests": rows });
        if let Some(last) = some.last().filter(|last| ids.last() < Some(last)) {
            answer["next_before_id"] = self.id(engine, *last);
        }
        Ok(answer)
    }

    fn get_exchange(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let id = self.needed(engine, arguments, "id")?;
        let failed = |error: semi_core::store::StoreError| error.to_string();
        let row = engine.store().rows(&[id]).map_err(failed)?.pop().ok_or("There is no request with this id in the project")?;
        let mut answer = json!({ "id": self.id(engine, id), "url": self.hide(&row.host, &row.url()), "tls": row.tls_version, "ip": row.ip, "duration_ms": row.duration_ms });
        for (name, side) in [("request", Side::Request), ("response", Side::Response)] {
            if let Some(view) = engine.message(id, side).map_err(failed)? {
                answer[name] = self.show(&row.host, &view, arguments);
            }
        }
        Ok(answer)
    }

    fn site_map(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let mut path = strings(arguments, "path");
        let host = path.first().and_then(|site| Target::from_url(site)).map(|(target, _)| target.host).unwrap_or_default();
        for name in &mut path {
            // It may be one that was hidden in the answer before.
            *name = self.secrets.reveal(&host, name, &|_| false)?.0;
        }
        let mut children = engine.site_children(&path, flag(arguments, "in_scope"));
        children.truncate(1000);
        let mut hidden = self.hide_all(children.iter().flat_map(|item| [(host.as_str(), item.name.as_str()), (&host, &item.url)]));
        let mut next = || hidden.next().unwrap_or_default();
        let shown = children
            .iter()
            .map(|item| json!({ "name": next(), "url": next(), "has_children": item.has_children, "requested": item.requested }));
        Ok(json!({ "children": shown.collect::<Vec<_>>() }))
    }

    fn websocket_messages(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let filter = WsFilter { text: text(arguments, "text").to_owned(), in_scope: false };
        let before = self.given(engine, arguments, "before_id")?.unwrap_or(u64::MAX);
        let exchange = self.given(engine, arguments, "exchange_id")?;
        let found = engine.frames_before(&filter, exchange, before, limit(arguments)).map_err(|error| error.to_string())?;
        let texts: Vec<_> = found
            .into_iter()
            .map(|(row, data)| {
                let host = Target::from_url(&row.url).map(|(target, _)| target.host).unwrap_or_default();
                let said = String::from_utf8(data).unwrap_or_else(|bytes| format!("({} bytes that are no text)", bytes.as_bytes().len()));
                (host, row, said)
            })
            .collect();
        let mut hidden =
            self.hide_all(texts.iter().flat_map(|(host, row, said)| [&row.url, said].map(|text| (host.as_str(), text.as_str()))));
        let mut next = || hidden.next().unwrap_or_default();
        let shown = texts.iter().map(|(_, row, _)| {
            json!({
                "id": self.id(engine, row.id),
                "exchange_id": self.id(engine, row.exchange),
                "url": next(),
                "direction": if row.outgoing { "to_server" } else { "to_client" },
                "type": format!("{:?}", row.kind).to_lowercase(),
                "length": row.length,
                "time_ms": row.time_ms,
                "message": next().chars().take(4000).collect::<String>(),
            })
        });
        Ok(json!({ "messages": shown.collect::<Vec<_>>() }))
    }

    fn attack_results(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let phase = |phase| match phase {
            Phase::Running => "running",
            Phase::Paused => "paused",
            Phase::Done => "done",
            Phase::Stopped => "stopped",
        };
        let all = engine.attacks();
        let describe = |attack: &semi_core::intruder::runner::AttackInfo| {
            json!({
                "attack_id": self.id(engine, attack.id),
                "name": attack.name,
                "target": attack.config.target.url("/"),
                "state": phase(attack.phase),
                "sent": attack.sent,
                "total": attack.total,
                "failed": attack.failed,
                "problem": attack.problem,
            })
        };
        let Some(id) = self.given(engine, arguments, "attack_id")? else {
            return Ok(json!({ "attacks": all.iter().map(describe).collect::<Vec<_>>() }));
        };
        let attack = all.iter().find(|attack| attack.id == id).ok_or("There is no such attack")?;
        let mut answer = describe(attack);
        let host = &attack.config.target.host;
        if let Some(number) = whole(arguments, "number") {
            for (name, side) in [("request", Side::Request), ("response", Side::Response)] {
                let view =
                    engine.attack_message(id, number as u64, side).map_err(|error| error.to_string())?.ok_or("There is no such result")?;
                answer[name] = self.show(host, &view, arguments);
            }
            return Ok(answer);
        }
        let column = match text(arguments, "sort") {
            "payload" => ResultColumn::Payload(0),
            "status" => ResultColumn::Status,
            "length" => ResultColumn::Length,
            "duration" => ResultColumn::Duration,
            "error" => ResultColumn::Error,
            _ => ResultColumn::Number,
        };
        let from = whole(arguments, "from").unwrap_or(0);
        let (found, rows) =
            engine.attack_rows(id, column, flag(arguments, "descending"), text(arguments, "text"), from, limit(arguments))?;
        // What was taken out of an answer has lost its name, but the answer tells whether it is a secret. All are read first.
        for row in rows.iter().filter(|row| self.rights.hide && row.extracts.iter().any(|text| !text.is_empty())) {
            if let Ok(Some(view)) = engine.attack_message(id, row.number, Side::Response) {
                self.secrets.learn(host, &String::from_utf8_lossy(&[view.head, view.pretty].concat()));
            }
        }
        let shown = rows.into_iter().map(|row| {
            let hide = |texts: &[String]| texts.iter().map(|text| self.hide_value(host, text)).collect::<Vec<_>>();
            json!({
                "number": row.number,
                "payloads": hide(&row.payloads),
                "status": row.status,
                "length": row.length,
                "duration_ms": row.duration_ms,
                "error": row.error,
                "matches": row.matches,
                "extracts": hide(&row.extracts),
            })
        });
        answer["results"] = json!(shown.collect::<Vec<_>>());
        answer["found"] = json!(found);
        Ok(answer)
    }

    fn convert(&self, _: &Engine, arguments: &Value) -> Outcome {
        let given = text(arguments, "text").as_bytes();
        let with = text(arguments, "with");
        let codec = || {
            Ok(match with {
                "url" => Codec::Url,
                "url_all" => Codec::UrlAll,
                "html" => Codec::Html,
                "base64" => Codec::Base64,
                "hex" => Codec::Hex,
                "gzip" => Codec::Gzip,
                _ => return Err(format!("with is one of url, url_all, html, base64, hex and gzip, and not {with:?}")),
            })
        };
        let out = match text(arguments, "as") {
            "encode" => codec::encode(codec()?, given),
            "decode" => codec::decode(codec()?, given)?,
            "hash" => {
                let sum = codec::hashes(with, given);
                sum.ok_or_else(|| format!("with is one of {}", codec::hash_names().join(", ")))?.into_bytes()
            }
            "guess" => {
                let (codec, out) = codec::guess(given).ok_or("This does not look like something that was encoded")?;
                return Ok(json!({ "was": format!("{codec:?}").to_lowercase(), "text": String::from_utf8_lossy(&out) }));
            }
            other => return Err(format!("as is one of encode, decode, hash and guess, and not {other:?}")),
        };
        Ok(match String::from_utf8(out) {
            Ok(text) => json!({ "text": text }),
            Err(bytes) => json!({ "hex": String::from_utf8_lossy(&codec::encode(Codec::Hex, bytes.as_bytes())) }),
        })
    }

    fn compare(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let read = |name: &str| -> Result<String, String> {
            let id = self.needed(engine, arguments, name)?;
            let row = engine.store().rows(&[id]).map_err(|error| error.to_string())?.pop().ok_or(format!("There is no request {id}"))?;
            let view = engine.message(id, Side::Response).map_err(|error| error.to_string())?.unwrap_or_default();
            Ok(self.hide(&row.host, &String::from_utf8_lossy(&[view.head, view.pretty].concat())))
        };
        let (first, second) = (read("first_id")?, read("second_id")?);
        let spans = compare(first.as_bytes(), second.as_bytes(), Unit::Words, std::time::Duration::from_secs(5));
        let part = |text: &str, range: std::ops::Range<usize>| {
            String::from_utf8_lossy(&text.as_bytes()[range]).chars().take(300).collect::<String>()
        };
        let different: Vec<_> = spans.into_iter().filter(|span| span.difference != Difference::Same).collect();
        let shown = different.iter().take(200).map(|span| {
            let line = first.as_bytes()[..span.left.start].iter().filter(|&&byte| byte == b'\n').count() + 1;
            json!({ "line": line, "first": part(&first, span.left.clone()), "second": part(&second, span.right.clone()) })
        });
        Ok(json!({ "differences": different.len(), "shown": shown.collect::<Vec<_>>() }))
    }

    async fn send_request(self: &Arc<Tools>, engine: &Arc<Engine>, arguments: &Value) -> Outcome {
        let (tools, inside, given) = (self.clone(), engine.clone(), arguments.clone());
        let options = SendOptions { confined: true, ..SendOptions::default() };
        let follows = flag(arguments, "follow_redirects");
        let usual = options.clone();
        let prepare = move || {
            let (target, path) = Target::from_url(text(&given, "url")).ok_or(NO_ADDRESS)?;
            let (request, secret) = tools.request(&inside, &target, &tools.written(&target, &path, &given))?;
            stays_inside(&inside.scope(), &target, &prepare(&request, &usual))?;
            Ok::<_, String>((tab(&inside, &target, &request)?, target, request, secret))
        };
        let (tab, target, request, secret) = tokio::task::spawn_blocking(prepare).await.map_err(|error| error.to_string())??;
        // What was filled in was meant for this host, wherever it says to go.
        let redirects = match (follows, secret) {
            (false, _) => Redirects::Never,
            (true, true) => Redirects::SameHost,
            (true, false) => Redirects::InScope,
        };
        let (entry, sent) = engine.send_now(tab, &target, &request, &SendOptions { redirects, ..options }).await;
        let sent = sent?;
        let mut answer = self.show(&sent.target.host, &view_sent(&sent), arguments);
        if answer.as_object_mut().and_then(|answer| answer.remove("next_offset")).is_some() {
            answer["more"] = json!("Read the rest with get_sent and this entry_id");
        }
        answer["entry_id"] = entry.map_or(Value::Null, |entry| self.id(engine, entry));
        answer["duration_ms"] = json!(u64::try_from(sent.total.as_millis()).unwrap_or(u64::MAX));
        answer["redirects"] = json!(sent.redirects);
        Ok(answer)
    }

    fn get_sent(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let id = self.needed(engine, arguments, "entry_id")?;
        let found = engine.entry(id).map_err(|error| error.to_string())?;
        let (target, request, response) = found.ok_or("Nothing was sent under this number, or its tab was closed")?;
        Ok(json!({
            "url": target.url("/"),
            "request": self.show(&target.host, &request, arguments),
            "response": self.show(&target.host, &response, arguments),
        }))
    }

    /// The request in one piece.
    fn written(&self, target: &Target, path: &str, arguments: &Value) -> String {
        let raw = text(arguments, "raw");
        if !raw.is_empty() {
            return raw.to_owned();
        }
        let method = Some(text(arguments, "method")).filter(|method| !method.is_empty()).unwrap_or("GET");
        let version = if flag(arguments, "http2") { "HTTP/2" } else { "HTTP/1.1" };
        let mut lines = vec![format!("{method} {path} {version}")];
        let headers = strings(arguments, "headers");
        if !headers.iter().any(|line| line.to_ascii_lowercase().starts_with("host:")) {
            let url = target.url("/");
            lines.push(format!("Host: {}", url.split('/').nth(2).unwrap_or_default()));
        }
        lines.extend(headers.into_iter().map(|line| line.replace(['\r', '\n'], " ")));
        format!("{}\r\n\r\n{}", lines.join("\r\n"), text(arguments, "body"))
    }

    fn create_repeater_tab(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let (target, _) = Target::from_url(text(arguments, "url")).ok_or(NO_ADDRESS)?;
        let (request, _) = self.request(engine, &target, text(arguments, "raw"))?;
        let name = Some(text(arguments, "name")).filter(|name| !name.is_empty()).unwrap_or(TAB);
        let id = engine.repeater_add(Some(name), &target, &request).map_err(|error| error.to_string())?;
        engine.tell(Event::RepeaterTabAdded(id));
        Ok(json!({ "tab": name }))
    }

    fn start_attack(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let (target, _) = Target::from_url(text(arguments, "url")).ok_or(NO_ADDRESS)?;
        let (request, secret) = self.request(engine, &target, text(arguments, "raw"))?;
        let kind = match text(arguments, "type") {
            "battering_ram" => Kind::BatteringRam,
            "pitchfork" => Kind::Pitchfork,
            "cluster_bomb" => Kind::ClusterBomb,
            _ => Kind::Sniper,
        };
        let encode = if arguments["url_encode"] == json!(false) { "" } else { SIGNS };
        let mut sets = Vec::new();
        for set in arguments["payloads"].as_array().into_iter().flatten() {
            let source = if let Some(numbers) = set.get("numbers") {
                let part = |name: &str, usual: i64| numbers[name].as_i64().unwrap_or(usual);
                json!({ "kind": "numbers", "from": part("from", 1), "to": part("to", 10), "step": part("step", 1), "digits": part("digits", 0).clamp(0, 30) })
            } else if let Some(list) = set["list"].as_str() {
                json!({ "kind": "list", "items": lists::items(list) })
            } else {
                let reveal = |item: &String| self.secrets.reveal(&target.host, item, &|_| false).map(|(item, _)| item);
                let items: Result<Vec<_>, _> = strings(set, "items").iter().map(reveal).collect();
                json!({ "kind": "list", "items": items? })
            };
            sets.push(PayloadSet::from_json(&json!({ "source": source, "encode": encode }).to_string())?);
        }
        // As it is without payloads. Every single request is looked at again before it goes out.
        stays_inside(&engine.scope(), &target, &prepare(&clear_marks(&request), &SendOptions::default()))?;
        let host = parse_head(&request).ok().flatten().and_then(|head| head.header("Host").map(<[u8]>::to_vec));
        if secret && host.is_some_and(|host| String::from_utf8_lossy(&host).contains('§')) {
            return Err("The Host header cannot be attacked while hidden values are filled in".into());
        }
        let mut config = Config::new(target, request, kind, sets);
        config.confined = true;
        config.connections = whole(arguments, "connections").unwrap_or(5).clamp(1, 50);
        config.delay_ms = whole(arguments, "delay_ms").unwrap_or(0) as u64;
        config.matches = strings(arguments, "matches").into_iter().map(|text| Match { text, regex: false }).collect();
        config.extracts = strings(arguments, "extracts");
        let total = config.check()?;
        if total.is_none_or(|total| total > MOST_REQUESTS) {
            return Err(format!("This would be more than {MOST_REQUESTS} requests. Use fewer payloads"));
        }
        let id = engine.attack_start(TAB, &config)?;
        Ok(json!({ "attack_id": self.id(engine, id), "requests": total }))
    }

    fn stop_attack(&self, engine: &Engine, arguments: &Value) -> Outcome {
        let id = self.needed(engine, arguments, "attack_id")?;
        // Those of the user may have run for hours, and cannot go on again.
        if !engine.attack(id).is_some_and(|attack| attack.config.confined) {
            return Err("You did not start an attack with this id".into());
        }
        engine.attack_set_phase(id, Phase::Stopped);
        Ok(json!({ "stopped": true }))
    }
}

const NO_ADDRESS: &str = "This needs a whole address, such as https://example.com/path";

/// The tab in which the user sees what was sent.
fn tab(engine: &Engine, target: &Target, request: &[u8]) -> Result<u64, String> {
    if let Some(tab) = engine.repeater_tabs().into_iter().find(|tab| tab.name == TAB) {
        return Ok(tab.id);
    }
    let id = engine.repeater_add(Some(TAB), target, request).map_err(|error| error.to_string())?;
    engine.tell(Event::RepeaterTabAdded(id));
    Ok(id)
}

fn text<'a>(arguments: &'a Value, name: &str) -> &'a str {
    arguments[name].as_str().unwrap_or_default()
}

fn flag(arguments: &Value, name: &str) -> bool {
    arguments[name].as_bool().unwrap_or(false)
}

fn whole(arguments: &Value, name: &str) -> Option<usize> {
    // Some write numbers as text.
    let value = &arguments[name];
    value.as_u64().or_else(|| value.as_str()?.parse().ok()).and_then(|number| usize::try_from(number).ok())
}

fn limit(arguments: &Value) -> usize {
    whole(arguments, "limit").unwrap_or(50).clamp(1, 200)
}

fn strings(arguments: &Value, name: &str) -> Vec<String> {
    arguments[name].as_array().into_iter().flatten().filter_map(|item| item.as_str().map(str::to_owned)).collect()
}

fn bits(arguments: &Value, name: &str, known: &[(&str, u8)]) -> Result<u8, String> {
    strings(arguments, name).iter().try_fold(0, |bits, wanted| {
        let found = known.iter().find(|(name, _)| name == wanted);
        found
            .map(|(_, bit)| bits | bit)
            .ok_or_else(|| format!("{wanted} is not one of {}", known.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")))
    })
}
