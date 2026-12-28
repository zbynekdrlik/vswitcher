//! The engine. Every picture has its place on the genlock grid: a camera stamps the slot in which
//! it captured, and one program picture shows what all cameras captured in one slot.

mod camera;
mod code;
mod computer;
mod detail;
mod ending;
mod engine;
mod gallery;
mod guest;
mod idle;
mod mixing;
mod moment;
mod ndi;
mod nvidia;
mod output;
mod pace;
mod program;
mod pulse;
mod quality;
mod report;
mod stand;
mod takes;
mod track;

pub use camera::{Arrived, Camera, Origin, Refused, Traffic};
pub use code::RUN;
pub use ending::Ending;
pub use engine::{Config, Engine};
pub use gallery::{Drawing, Gallery, Subject, Taker, Wall};
pub use guest::{Fed, Feed, Feeds, Guest, feeds};
pub use mixing::{Mixing, Shelf, cards_on_the_way};
pub use moment::Moment;
pub use ndi::{Library, library};
pub use output::{Output, Sent};
pub use program::{Came, Due, Program, Shown};
pub use quality::Volume;
pub use report::Times;
pub use stand::Sharing;
pub use track::{Counts, Track};
