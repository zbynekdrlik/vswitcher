//! The engine. Every picture has its place on the genlock grid: a camera stamps the slot in which
//! it captured, and one program picture shows what all cameras captured in one slot.

mod camera;
mod engine;
mod gallery;
mod grid;
mod mixing;
mod output;
mod program;
mod report;
mod stand;
mod ticks;
mod track;

pub use camera::{Camera, Refused};
pub use engine::{Config, Engine};
pub use gallery::{Drawing, Gallery, Moment, Subject, Taker, Wall};
pub use grid::{Grid, Slot};
pub use mixing::{Mixing, Shelf};
pub use output::{Output, Sent};
pub use program::{Program, Shown};
pub use report::Times;
pub use ticks::{Tick, Ticks};
pub use track::{Counts, Track};
