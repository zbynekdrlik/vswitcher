use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ash::vk;

use crate::card::{Card, Mapped};
use crate::{Error, Picture, Size};

/// The way in for the decoded pictures. Clones lead to the same card, one for every thread that has
/// pictures.
#[derive(Clone)]
pub struct Inputs {
    pub(crate) shared: Arc<Shared>,
}

/// What both halves need.
pub(crate) struct Shared {
    pub(crate) card: Card,
    pub(crate) size: Size,
    /// All waiting pictures.
    pub(crate) buffer: vk::Buffer,
    /// The places in `buffer`: all inputs of the first place of the ring, then of the next.
    cells: Vec<Mutex<Cell>>,
    inputs: usize,
}

/// The place of one input's picture for one slot.
pub(crate) struct Cell {
    /// Whose picture is here.
    slot: Option<u64>,
    /// The submission that reads the picture last.
    pub(crate) reader: u64,
    /// Where it is in the buffer.
    pub(crate) offset: u64,
    bytes: Mapped,
}

impl Inputs {
    /// Puts the picture of an input for a slot where the card can read it. It takes the place of the
    /// picture that is as many slots older as there are places.
    pub fn write(&self, slot: u64, input: usize, picture: &Picture) -> Result<(), Error> {
        let shared = &self.shared;
        if !shared.size.fits(picture) {
            return Err(Error::WrongPlanes(shared.size));
        }
        let mut cell = shared.cell(slot, input)?;
        if cell.slot > Some(slot) {
            return Err(Error::TooLate { slot, input });
        }
        if !shared.card.is_done(cell.reader)? {
            return Err(Error::Busy { slot });
        }
        // SAFETY: the card is open, and the submission that read this place last is done. The next one
        // needs the lock that is held here.
        let bytes = unsafe { cell.bytes.bytes_mut() };
        shared.size.split_mut(bytes)?.copy_from(picture);
        cell.slot = Some(slot);
        Ok(())
    }
}

impl Shared {
    pub(crate) fn new(
        mut card: Card,
        size: Size,
        inputs: usize,
        slots: usize,
    ) -> Result<Self, Error> {
        let bytes = size.bytes();
        let (buffer, mapped) =
            card.system_buffer(bytes * inputs * slots, vk::BufferUsageFlags::TRANSFER_SRC)?;
        // SAFETY: the card is open and has no work yet.
        let pieces = unsafe { mapped.pieces(bytes) };
        let cells = pieces.into_iter().enumerate().map(|(i, mapped)| {
            Mutex::new(Cell {
                slot: None,
                reader: 0,
                offset: (i * bytes) as u64,
                bytes: mapped,
            })
        });
        Ok(Self {
            card,
            size,
            buffer,
            cells: cells.collect(),
            inputs,
        })
    }

    /// The place with the picture of an input for a slot. While it is held nobody writes there.
    pub(crate) fn picture(&self, slot: u64, input: usize) -> Result<MutexGuard<'_, Cell>, Error> {
        let cell = self.cell(slot, input)?;
        if cell.slot == Some(slot) {
            Ok(cell)
        } else {
            Err(Error::NoPicture { slot, input })
        }
    }

    fn cell(&self, slot: u64, input: usize) -> Result<MutexGuard<'_, Cell>, Error> {
        if input >= self.inputs {
            return Err(Error::NoInput { input });
        }
        let slots = self.cells.len() / self.inputs;
        let cell = &self.cells[place(slot, slots) * self.inputs + input];
        // A writer that panicked left the old slot number, so the picture counts as missing.
        Ok(cell.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The place of a slot in the ring.
pub(crate) fn place(slot: u64, slots: usize) -> usize {
    (slot % slots as u64) as usize
}
