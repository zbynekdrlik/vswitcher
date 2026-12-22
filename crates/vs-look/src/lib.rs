//! How the views look: where the fields of a layout are, and what lies over their pictures.
//!
//! [`faces`] says from the state what every field shows. [`Painter::paint`] draws the names and the frames
//! for them, and all of a field that has no picture. The pictures themselves are put under it elsewhere, so
//! it has to be painted again only when a face changes.

mod canvas;
mod face;
mod painter;
mod spot;

pub use face::{Caption, Face, Fill, Mark, faces};
pub use painter::Painter;
pub use spot::{Spot, spots};
