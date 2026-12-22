//! The contract of vswitcher's API: the state, the commands and the WebSocket messages.
//!
//! Every program that talks to the mixer compiles against these types, and the published
//! description (`/api/v1/openapi.json`) is generated from them. The ideas behind them are in
//! `docs/API.md`.

mod command;
mod layout;
mod message;
mod settings;
mod state;

pub use command::*;
pub use layout::*;
pub use message::*;
pub use settings::*;
pub use state::*;

/// The version of the API. It only changes when an old client would break.
pub const API_VERSION: u32 = 1;
