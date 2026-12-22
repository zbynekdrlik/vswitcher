//! The engine. Every picture has its place on the genlock grid: a camera stamps the slot in which
//! it captured, and the program of slot `k` shows what all cameras captured in slot `k - delay`.

mod camera;
mod grid;
mod ticks;
mod track;

pub use camera::{Camera, Refused};
pub use grid::{Grid, Slot};
pub use ticks::{Tick, Ticks};
pub use track::{Counts, Track};
