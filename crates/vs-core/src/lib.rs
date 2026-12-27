//! The mixing logic of vswitcher.
//!
//! [`Switcher`] takes commands and frame numbers and gives back the state and what others have to do.
//! It has no clock, no network and no pictures, so a test replays any sequence exactly.

mod address;
mod aside;
mod cg;
mod layouts;
mod looks;
mod lut_files;
mod lut_table;
mod ndi;
mod outcome;
mod recordings;
mod scenes;
mod setup;
mod store;
mod stream;
mod switcher;

pub use aside::PutAside;
pub use looks::{Look, Over};
pub use lut_files::LutFiles;
pub use lut_table::{LutTable, LutTables};
pub use outcome::{Applied, CommandError, Effect, Fading, OnAir};
pub use setup::{Setup, SourceDef};
pub use store::{Chosen, StoreError, Stored, StoredSource};
pub use stream::STREAM_PATIENCE;
pub use switcher::Switcher;
