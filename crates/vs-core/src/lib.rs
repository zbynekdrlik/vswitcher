//! The mixing logic of vswitcher.
//!
//! [`Switcher`] takes commands and frame numbers and gives back the state and what others have to do.
//! It has no clock, no network and no pictures, so a test replays any sequence exactly.

mod address;
mod cg;
mod layouts;
mod looks;
mod store;
mod switcher;

pub use looks::{Look, Over};
pub use store::{StoreError, Stored};
pub use switcher::{Applied, CommandError, Effect, Fading, Now, OnAir, Setup, SourceDef, Switcher};
