//! The genlock grid. Every picture has its place on it, and whoever makes pictures wakes up once for each
//! slot.

mod grid;
mod ticks;

pub use grid::{Grid, Slot};
pub use ticks::{Tick, Ticks};
