//! The pictures of vswitcher on the graphics card.
//!
//! [`open`] gives two halves. [`Inputs`] takes the decoded pictures, from any thread. [`Renderer`]
//! belongs to the thread that makes the program: [`Renderer::render`] starts a slot from a [`Plan`]
//! and [`Renderer::finish`] waits for its picture, never longer than it is told to.
//!
//! When the card fails, [`cpu::mix`] makes the same bytes without it.
//!
//! This is the only crate of the workspace with `unsafe`.

mod card;
pub mod cpu;
mod error;
mod inputs;
mod pass;
mod picture;
mod plan;
mod renderer;

pub use card::Choice;
pub use error::Error;
pub use inputs::Inputs;
pub use picture::{Picture, PictureMut, Size};
pub use plan::{Plan, Share};
pub use renderer::{CardTimes, Program, Renderer};

/// What to open.
#[derive(Debug, Clone)]
pub struct Setup {
    pub choice: Choice,
    /// The size of every picture, in and out.
    pub size: Size,
    pub inputs: usize,
    /// How many slots have a place at once: those whose pictures are coming in and those on the card.
    pub slots: usize,
}

/// Opens a card and prepares everything that a slot needs, so that a slot allocates nothing.
///
/// The card is let go with the last of the two halves and their clones. When it hangs, that takes up to
/// a second and its memory stays taken.
pub fn open(setup: &Setup) -> Result<(Inputs, Renderer), Error> {
    renderer::open(setup)
}
