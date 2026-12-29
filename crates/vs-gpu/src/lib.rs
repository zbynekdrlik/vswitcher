//! The pictures of vswitcher on the graphics card.
//!
//! [`open`] gives two halves. [`Inputs`] takes the decoded pictures, from any thread, and gives them
//! back as [`Kept`]. [`Renderer`] belongs to the thread that makes the program: [`Renderer::render`]
//! starts a slot from a [`Plan`] and [`Renderer::finish`] waits for its picture, never longer than it is
//! told to.
//!
//! What lies over a picture is a [`Layer`]. [`Layers`] makes them on the card, for each source on a thread of
//! its own.
//!
//! [`Views`] puts the same pictures together into the pictures for people: the operator's multiview and the
//! like. It has a thread of its own, and the card does the program first.
//!
//! [`Takes`] makes the pictures of the program and of single cameras once more for a recorder, in their own
//! colours and every one of them.
//!
//! Other programs on the same computer take a view or a take straight from the card: [`Offer`]. A program that has its
//! pictures from somebody else, such as a browser, passes them on in the same way with a [`Canvas`]. One that
//! sends such a picture as video has a [`Packer`].
//!
//! When the card fails, [`cpu::mix`] makes the same bytes from the same plan without it.
//!
//! How a card is opened and given work is `card-compute` of zbynekdrlik/vstack. Vulkan makes `unsafe` necessary
//! here.

mod canvas;
mod card;
mod code;
pub mod cpu;
mod enlarge;
mod error;
#[cfg(test)]
mod gate;
mod grow;
mod kept;
mod layer;
mod lut;
mod mix;
mod offer;
mod pack;
mod picture;
mod pixels;
mod plan;
mod renderer;
mod takes;
mod views;

pub use canvas::{Canvas, Described, Easel, Foreign};
/// Which card to open.
pub use card_compute::Choice;
/// The name of an [`Offer`].
pub use card_share::ShareName;
pub use code::Code;
pub use enlarge::Enlarger;
pub use error::Error;
pub use kept::{Inputs, Kept};
pub use layer::{Form, Layer, Layers};
pub use lut::{LUT_SIDE, Lut};
pub use offer::{Colours, Offer};
pub use pack::Packer;
pub use picture::{Decoded, Picture, PictureMut, Size};
pub use plan::{Plan, Share, Side};
pub use renderer::{CardTimes, Program, Renderer};
pub use takes::Takes;
pub use views::{Drawn, Field, Offering, Overlay, Patch, Scale, Scene, Tint, Views, ViewsSetup};

/// What to open.
#[derive(Debug, Clone)]
pub struct Setup {
    pub choice: Choice,
    /// The size of every picture, in and out.
    pub size: Size,
    /// How many decoded pictures have a place at once: those that wait, those that are shown, and those
    /// that the last `slots` slots were made of.
    pub pictures: usize,
    /// How many pictures with transparency have a place on the card at once. They count the same way.
    pub layers: usize,
    /// How many slots can be on the card at once.
    pub slots: usize,
}

/// Opens a card and prepares everything that a slot needs, so that a slot allocates nothing.
///
/// The card is let go with the last of the two halves and of the kept pictures. When it hangs, dropping
/// the renderer takes up to a second and its memory stays taken.
pub fn open(setup: &Setup) -> Result<(Inputs, Renderer), Error> {
    renderer::open(setup)
}
