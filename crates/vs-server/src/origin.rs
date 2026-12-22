//! Which web pages may use the mixer.
//!
//! Everybody on the strih's network may, without a password. A browser on that network also runs
//! pages from the internet, and those must not reach the program. A browser says which page a
//! request comes from (`Origin`); a client that is not a browser says nothing and may pass.

use std::net::IpAddr;

use axum::extract::Request;
use axum::http::header::{HOST, ORIGIN};
use axum::http::{HeaderMap, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tracing::warn;
use vs_api::{ErrorCode, Failed};

use crate::reply::Answer;

/// The domains whose names only we give out. Under any other name the page may belong to somebody
/// who has pointed the name at the strih.
const OURS: [&str; 3] = [".lan", ".local", ".newlevel.media"];

pub(crate) async fn guard(request: Request, next: Next) -> Response {
    if may_pass(request.headers()) {
        return next.run(request).await;
    }
    let (method, path) = (request.method(), request.uri().path());
    warn!(origin = ?request.headers().get(ORIGIN), "refused a page from elsewhere: {method} {path}");
    let text = "a web page from another machine may not use the mixer";
    Answer::from(Failed::new(ErrorCode::ForeignPage, text)).into_response()
}

/// The page must come from the machine it talks to, whichever of its services shows it.
fn may_pass(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(ORIGIN) else {
        return true;
    };
    let host = |value: &str| {
        let uri: Uri = value.parse().ok()?;
        Some(uri.host()?.to_ascii_lowercase())
    };
    let page = origin.to_str().ok().and_then(host);
    let here = headers.get(HOST).and_then(|h| h.to_str().ok());
    match (page, here.and_then(host)) {
        (Some(page), Some(here)) => page == here && is_ours(&here),
        _ => false,
    }
}

fn is_ours(host: &str) -> bool {
    let address = host.trim_start_matches('[').trim_end_matches(']');
    address.parse::<IpAddr>().is_ok()
        || !host.contains('.')
        || OURS.iter().any(|domain| host.ends_with(domain))
}
