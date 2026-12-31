//! Everything that SemiProxy does, without a window. The interface only shows it.

pub mod browser;
pub mod ca;
pub mod codec;
pub mod compare;
pub mod curl;
pub mod engine;
pub mod filter;
mod http2;
pub mod intruder;
pub mod proxy;
pub mod repeater;
pub mod replace;
pub mod sample;
pub mod scope;
pub mod sender;
pub mod site;
pub mod store;
pub mod tls;
pub mod websocket;

/// Now, in milliseconds since 1970.
pub(crate) fn now_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_millis()).unwrap_or(i64::MAX)
}
