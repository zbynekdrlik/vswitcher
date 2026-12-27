//! The contract of vswitcher's API: the state, the commands and the WebSocket messages.
//!
//! Every program that talks to vswitcher compiles against these types, and the published
//! description (`/api/v1/openapi.json`) is generated from them. The ideas behind them are in
//! `docs/API.md`.
//!
//! v1 only grows, and a client may be older or newer than vswitcher. So a value an enum does not
//! know is read as `Unknown`, and a field added later needs `#[serde(default)]`.

mod command;
mod follow;
mod layout;
mod level;
mod lut;
mod message;
mod performance;
mod scene;
mod settings;
mod state;
mod stream;

pub use command::*;
pub use follow::*;
pub use layout::*;
pub use level::*;
pub use lut::*;
pub use message::*;
pub use performance::*;
pub use scene::*;
pub use settings::*;
pub use state::*;
pub use stream::*;

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde asks for it like this"
)]
fn is_false(is_so: &bool) -> bool {
    !is_so
}

/// The version of the API. It only changes when an old client would break.
pub const API_VERSION: u32 = 1;
