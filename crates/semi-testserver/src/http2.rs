//! The same scripts for clients that speak HTTP/2.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use h2::server::SendResponse;
use h2::{Reason, RecvStream};
use http::{HeaderMap, HeaderName, HeaderValue, Request, Response};
use semi_http::{BodyReader, Framing, parse_head, response_framing};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::broadcast;

use crate::Script;

/// Agrees on everything, and then never gives the client room for a body.
async fn listen_to_nothing(stream: impl AsyncRead + AsyncWrite + Unpin) {
    let mut builder = h2::server::Builder::new();
    builder.initial_window_size(1000);
    let Ok(mut connection) = builder.handshake::<_, Bytes>(stream).await else { return };
    let mut kept = Vec::new();
    while let Some(Ok(request)) = connection.accept().await {
        kept.push(request);
    }
}

pub(crate) async fn serve(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    script: Script,
    all: Arc<Mutex<Vec<Vec<u8>>>>,
    trailers: Vec<(&'static str, &'static str)>,
    mut hang_up: broadcast::Receiver<()>,
) {
    if matches!(script, Script::Greet(_)) {
        return listen_to_nothing(stream).await;
    }
    let Ok(mut connection) = h2::server::handshake(stream).await else { return };
    loop {
        let next = tokio::select! {
            next = connection.accept() => next,
            _ = hang_up.recv() => return,
        };
        let Some(Ok((request, respond))) = next else { return };
        if matches!(script, Script::CloseAfter(_)) {
            // A body only comes while the connection is asked for more.
            let text = tokio::select! {
                text = write_down(request) => text,
                _ = connection.accept() => return,
            };
            all.lock().expect("no panic elsewhere").push(text);
            return; // Without a word.
        }
        tokio::spawn(answer(request, respond, script.clone(), all.clone(), trailers.clone()));
    }
}

/// What has come, in the way of HTTP/1. Every request counts as a connection.
async fn write_down(request: Request<RecvStream>) -> Vec<u8> {
    let (parts, mut body) = request.into_parts();
    let mut text = format!(
        "{} {} HTTP/2\r\nhost: {}\r\n",
        parts.method,
        parts.uri.path_and_query().map_or("", |path| path.as_str()),
        parts.uri.authority().map_or("", |host| host.as_str())
    )
    .into_bytes();
    for (name, value) in &parts.headers {
        text.extend([name.as_str().as_bytes(), b": ", value.as_bytes(), b"\r\n"].concat());
    }
    text.extend(b"\r\n");
    while let Some(Ok(data)) = body.data().await {
        let _ = body.flow_control().release_capacity(data.len());
        text.extend(data);
    }
    if let Ok(Some(trailers)) = body.trailers().await {
        for (name, value) in &trailers {
            text.extend([b"\r\n", name.as_str().as_bytes(), b": ", value.as_bytes()].concat());
        }
    }
    text
}

async fn answer(
    request: Request<RecvStream>,
    mut respond: SendResponse<Bytes>,
    script: Script,
    all: Arc<Mutex<Vec<Vec<u8>>>>,
    trailers: Vec<(&'static str, &'static str)>,
) {
    let method = request.method().clone();
    let target = request.uri().path_and_query().map_or(String::new(), ToString::to_string);
    let text = write_down(request).await;
    all.lock().expect("no panic elsewhere").push(text);
    let pieces = match script {
        Script::Reply(answer) => vec![(std::time::Duration::ZERO, answer)],
        Script::Routes(routes) => {
            let found = routes.into_iter().find(|(path, _)| target.starts_with(path)).map(|(_, answer)| answer);
            found.map(|answer| (std::time::Duration::ZERO, answer)).into_iter().collect()
        }
        Script::Chunks(pieces) => pieces,
        _ => Vec::new(),
    };
    let mut pieces = pieces.into_iter();
    let Some((_, first)) = pieces.next() else { return respond.send_reset(Reason::REFUSED_STREAM) };
    let head = parse_head(&first).expect("a head").expect("all of it");
    let mut response = Response::builder().status(head.status().expect("a status"));
    for (name, value) in head.fields().filter(|(name, _)| !name.eq_ignore_ascii_case(b"transfer-encoding")) {
        let name = HeaderName::from_bytes(&name.to_ascii_lowercase()).expect("a name");
        response = response.header(name, HeaderValue::from_bytes(value).expect("a value"));
    }
    let framing = response_framing(&head, method.as_str().as_bytes()).expect("a length");
    let empty = framing == Framing::Empty;
    let Ok(mut out) = respond.send_response(response.body(()).expect("a response"), empty) else { return };
    if empty {
        return;
    }
    let mut reader = BodyReader::new(framing);
    let mut body = Vec::new();
    let _ = reader.feed(&first[head.raw().len()..], &mut body);
    let _ = out.send_data(body.into(), false);
    for (delay, piece) in pieces {
        tokio::time::sleep(delay).await;
        let mut body = Vec::new();
        let _ = reader.feed(&piece, &mut body);
        if out.send_data(body.into(), false).is_err() {
            return;
        }
    }
    let names = trailers.into_iter().map(|(name, value)| (HeaderName::from_static(name), HeaderValue::from_static(value)));
    let _ = out.send_trailers(names.collect::<HeaderMap>());
}
