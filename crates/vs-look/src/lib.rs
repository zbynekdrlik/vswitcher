//! How the views look: where the fields of a layout are, and what lies over their pictures.
//!
//! [`faces`] says from the state what every field shows. [`paint`] draws the names and the frames
//! for them, and all of a field that has no picture. The pictures themselves are put under it elsewhere, so
//! it has to be painted again only when a face changes.
//!
//! [`scale`] gives the colours that false colour puts in the place of the picture's own. [`Cube`] is a LUT that somebody
//! has made in another program.
//!
//! [`Meter`] is the one of the sound, which changes in every slot, so it is a small picture of its own. So are
//! [`SmallMeter`], the one in the picture of the stream, and [`Panel`], which says once a second whether vswitcher
//! keeps up.
//!
//! [`Canvas`], [`Pen`] and [`colour`] are what it is painted with, also for the control bar of `vs-view`.

mod canvas;
pub mod colour;
mod cube;
mod face;
mod false_colour;
mod meter;
mod painter;
mod panel;
mod small_meter;
mod spot;

pub use canvas::{Canvas, Colour, Pen, Rect};
pub use cube::{Cube, CubeError};
pub use face::{Caption, Face, Fill, Mark, bare, faces, is_layer};
pub use false_colour::{FALSE_COLOURS, Scale, scale};
pub use meter::{Meter, Plate};
pub use painter::paint;
pub use panel::Panel;
pub use small_meter::SmallMeter;
pub use spot::{Spot, spots, spots_now};
