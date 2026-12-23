//! How the views look: where the fields of a layout are, and what lies over their pictures.
//!
//! [`faces`] says from the state what every field shows. [`paint`] draws the names and the frames
//! for them, and all of a field that has no picture. The pictures themselves are put under it elsewhere, so
//! it has to be painted again only when a face changes.
//!
//! [`scale`] gives the colours that false colour puts in the place of the picture's own.
//!
//! [`Canvas`], [`Pen`] and [`colour`] are what it is painted with, also for the control bar of `vs-view`.

mod canvas;
pub mod colour;
mod face;
mod false_colour;
mod painter;
mod spot;

pub use canvas::{Canvas, Colour, Pen, Rect};
pub use face::{Caption, Face, Fill, Mark, faces};
pub use false_colour::{FALSE_COLOURS, Scale, scale};
pub use painter::paint;
pub use spot::{Spot, spots, spots_now};
