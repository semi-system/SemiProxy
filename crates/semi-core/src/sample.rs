//! Made-up traffic, to look at and to measure with.

use crate::store::{Finish, Side, Start, State, Store};

/// Method, host, target, status, type of the response, milliseconds.
type Sample = (&'static str, &'static str, &'static str, u16, &'static str, u32);

const SAMPLES: [Sample; 20] = [
    ("GET", "shop.example.test", "/", 200, "text/html", 84),
    ("GET", "shop.example.test", "/assets/app.4f1c.js", 200, "text/javascript", 61),
    ("GET", "shop.example.test", "/api/v1/session", 401, "application/json", 22),
    ("POST", "auth.example.test", "/oauth/token", 200, "application/json", 143),
    ("GET", "shop.example.test", "/api/v1/session", 200, "application/json", 25),
    ("GET", "shop.example.test", "/api/v1/products?page=1&sort=price", 200, "application/json", 58),
    ("GET", "cdn.example.test", "/img/mug-blue.webp", 304, "image/webp", 12),
    ("GET", "shop.example.test", "/api/v1/products/118", 200, "application/json", 31),
    ("POST", "shop.example.test", "/api/v1/cart/items", 201, "application/json", 47),
    ("PATCH", "shop.example.test", "/api/v1/cart/items/9", 200, "application/json", 44),
    ("GET", "shop.example.test", "/api/v1/orders/5012", 403, "application/json", 19),
    ("POST", "shop.example.test", "/api/v1/coupons/apply", 422, "application/json", 38),
    ("POST", "shop.example.test", "/api/v1/checkout", 500, "application/json", 912),
    ("GET", "shop.example.test", "/account", 302, "text/html", 17),
    ("GET", "auth.example.test", "/login?next=%2Faccount", 200, "text/html", 66),
    ("POST", "metrics.example.test", "/collect", 204, "", 29),
    ("GET", "shop.example.test", "/api/v1/users/42/addresses", 200, "application/json", 36),
    ("DELETE", "shop.example.test", "/api/v1/cart/items/9", 204, "", 33),
    ("GET", "shop.example.test", "/robots.txt", 404, "text/plain", 11),
    ("PUT", "shop.example.test", "/api/v1/users/42", 200, "application/json", 52),
];

/// Adds so many rows, and returns once they are written.
pub async fn fill(store: &Store, rows: usize) {
    for number in 0..rows {
        let (method, host, target, status, kind, duration_ms) = SAMPLES[number % SAMPLES.len()];
        let sent =
            if matches!(method, "POST" | "PUT" | "PATCH") { r#"{"item_id":118,"quantity":2,"total":29.0,"coupon":null}"# } else { "" };
        let mut head = format!(
            "{method} {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Mozilla/5.0\r\nAccept: */*\r\nCookie: session=example-session\r\n"
        );
        if !sent.is_empty() {
            head += &format!("Content-Type: application/json\r\nContent-Length: {}\r\n", sent.len());
        }
        let started_ms = 1_700_000_000_000 + i64::try_from(number).unwrap_or(0) * 350;
        let id = store
            .begin(Start {
                host: host.into(),
                port: 443,
                tls: true,
                method: method.into(),
                target: target.into(),
                head: format!("{head}\r\n").into_bytes(),
                started_ms,
            })
            .await;
        if !sent.is_empty() {
            store.body(id, Side::Request, sent.into()).await;
        }
        let body = match (kind, status) {
            (_, 204 | 302 | 304) => String::new(),
            ("application/json", 200..=299) => {
                format!(r#"{{"id":{number},"name":"Blue mug","price":14.50,"currency":"EUR","in_stock":true}}"#)
            }
            ("application/json", _) => format!(r#"{{"error":"not_possible","request_id":"req_{number}"}}"#),
            ("text/html", _) => "<!doctype html>\n<title>Example Shop</title>\n<div id=\"root\"></div>\n".into(),
            ("text/javascript", _) => "export const answer = 42;\n".into(),
            _ => "Not found\n".into(),
        };
        let mut head = format!("HTTP/1.1 {status} {}\r\nServer: nginx\r\n", reason(status));
        if !kind.is_empty() {
            head += &format!("Content-Type: {kind}\r\n");
        }
        store.response_head(id, format!("{head}Content-Length: {}\r\nCache-Control: no-store\r\n\r\n", body.len()).into_bytes()).await;
        if !body.is_empty() {
            store.body(id, Side::Response, body.into_bytes()).await;
        }
        let finish = Finish {
            state: State::Done,
            error: None,
            ip: "192.0.2.10".into(),
            tls_version: "TLSv1.3".into(),
            // One that people have to notice.
            verify_error: (host == "metrics.example.test").then(|| "certificate has expired".into()),
            duration_ms,
        };
        store.finish(id, finish).await;
    }
    store.flush().await;
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        302 => "Found",
        304 => "Not Modified",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        422 => "Unprocessable Content",
        _ => "Internal Server Error",
    }
}
