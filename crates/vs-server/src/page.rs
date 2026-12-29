//! The page for a browser. Its files are made by Trunk (`crates/vs-ui`) and are a part of the program, so that
//! the page and the server are always of one version.

use std::borrow::Cow;

use axum::Router;
use axum::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::http::{HeaderName, Method, Uri};
use axum::response::{IntoResponse, Redirect};
use wstack_state::Refused;

use crate::App;

/// The description of the API, for people.
const DOCS: &str = "/api/v1/docs";

/// A foreign page could lay ours under something else that people click on.
const OWN_FRAMES: [(HeaderName, &str); 1] = [(CONTENT_SECURITY_POLICY, "frame-ancestors 'self'")];

/// Gives a file of the page by its name, for example `icons/192.png`.
pub type Files = fn(&str) -> Option<Cow<'static, [u8]>>;

/// The page that this program was built with.
pub(crate) fn built_in() -> Option<Files> {
    #[cfg(feature = "ui")]
    {
        #[derive(rust_embed::Embed)]
        #[folder = "../vs-ui/dist"]
        struct Built;
        Some(|name| Built::get(name).map(|file| file.data))
    }
    #[cfg(not(feature = "ui"))]
    None
}

/// Answers what no other address did. Without a page its place leads to the description of the API.
pub(crate) fn routes(files: Option<Files>) -> Router<App> {
    let nothing = || Refused::not_found("nothing is at this address").into_response();
    let answer = move |method: Method, uri: Uri| async move {
        if method != Method::GET && method != Method::HEAD {
            return nothing();
        }
        let name = match uri.path() {
            "/" => "index.html",
            path => path.trim_start_matches('/'),
        };
        match files.and_then(|files| files(name)) {
            Some(file) => {
                let headers = [(CONTENT_TYPE, kind(name)), (CACHE_CONTROL, keep(name))];
                (OWN_FRAMES, headers, file.into_owned()).into_response()
            }
            None if uri.path() == "/" => Redirect::temporary(DOCS).into_response(),
            None => nothing(),
        }
    };
    Router::new().fallback(answer)
}

fn kind(name: &str) -> &'static str {
    match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        // Without it the code would not be read while it comes.
        Some("wasm") => "application/wasm",
        Some("webmanifest") => "application/manifest+json",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

/// How long a browser keeps the file. Trunk puts a sum of the content into the names of the code and of the look,
/// so another content has another name. The fonts and the icons hardly ever change. The others say which version
/// of the page it is.
fn keep(name: &str) -> &'static str {
    let (start, _) = name.rsplit_once('.').unwrap_or((name, ""));
    let sum = start.trim_end_matches("_bg").rsplit('-').next();
    let has_sum =
        sum.is_some_and(|sum| sum.len() == 16 && sum.chars().all(|c| c.is_ascii_hexdigit()));
    if has_sum {
        "public, max-age=31536000, immutable"
    } else if name.ends_with(".ttf") || name.ends_with(".png") {
        "public, max-age=86400"
    } else {
        "no-cache"
    }
}
