//! The page for a browser. Its files are made by Trunk (`crates/vs-ui`) and are a part of the program, so that
//! the page and the server are always of one version. How they are given is `wstack-page`.

use axum::Router;
use axum::extract::Request;
use axum::http::Method;
use axum::response::{IntoResponse, Redirect};
pub use wstack_page::Files;
use wstack_state::Refused;

use crate::App;

/// The description of the API, for people.
const DOCS: &str = "/api/v1/docs";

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
    let answer = async move |request: Request| match files {
        Some(files) => wstack_page::answer(files, &request).unwrap_or_else(nothing),
        None => {
            let is_asked = [Method::GET, Method::HEAD].contains(request.method());
            if is_asked && request.uri().path() == "/" {
                Redirect::temporary(DOCS).into_response()
            } else {
                nothing()
            }
        }
    };
    Router::new().fallback(answer)
}
