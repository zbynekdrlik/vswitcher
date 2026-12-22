//! The mixing logic of vswitcher.
//!
//! [`Mixer`] takes commands and frame numbers and gives back the state and what others have to do.
//! It has no clock, no network and no pictures, so a test replays any sequence exactly.

mod cg;
mod layouts;
mod mixer;
mod store;

pub use mixer::{Applied, CommandError, Effect, Mixer, Now, Setup, SourceDef};
pub use store::{StoreError, Stored};
