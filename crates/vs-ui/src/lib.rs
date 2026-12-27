//! The page of vswitcher in a browser, on a phone, a tablet and a computer. A client of API v1 like any other.
//!
//! What the screens show and what they ask for are plain rules with tests of their own ([`control`], [`status`],
//! [`settings`], [`luts`], [`scenes`], [`layouts`], [`multiview`]). `app` only draws them, and `remote` is the
//! connection.

mod app;
pub mod away;
pub mod control;
pub mod layouts;
pub mod luts;
pub mod multiview;
mod remote;
pub mod scenes;
pub mod settings;
pub mod status;
pub mod version;

use wasm_bindgen::prelude::wasm_bindgen;

/// The start of the page.
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
