//! The own LUTs that fields go through, on the card.

use std::sync::Arc;

use ash::vk;

use crate::Error;
use crate::card::Mapped;
use crate::kit::Kit;

/// How many points of red, of green and of blue a LUT has, as written in the shader.
pub const LUT_SIDE: usize = 33;
/// The bytes of a LUT on the card.
pub(crate) const BYTES: usize = LUT_SIDE.pow(3) * 4;

/// A colour for each of [`LUT_SIDE`]³ colours, where red changes the fastest. Red, green and blue have 10 bits each, red
/// the lowest, in quarters of a step of 8 bits, so 1020 is the most. The colours between them are mixed.
pub type Lut = Arc<[u32]>;

/// The room for the LUTs of a slot.
pub(crate) struct Luts {
    /// Those that are in the memory of the computer, each at its place.
    there: Vec<Option<Lut>>,
    bytes: Mapped,
    pub system: vk::Buffer,
    /// From here the card reads them, thousands of times for each field.
    pub card: vk::Buffer,
}

impl Luts {
    pub fn new(kit: &mut Kit, count: usize) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        // As with the scales.
        let bytes = count.max(1) * BYTES;
        let (system, mapped) = kit.system_buffer(bytes, Usage::TRANSFER_SRC)?;
        Ok(Self {
            there: vec![None; count],
            bytes: mapped,
            system,
            card: kit.card_buffer(bytes, Usage::STORAGE_BUFFER | Usage::TRANSFER_DST)?,
        })
    }

    /// Writes the LUTs of a slot for the card, unless they are there already. All of them have a place.
    ///
    /// # Safety
    ///
    /// The card is open and does not use this place.
    pub unsafe fn lay(&mut self, luts: &[Lut]) {
        // SAFETY: the caller answers for it.
        let bytes = unsafe { self.bytes.bytes_mut() };
        let places = self.there.iter_mut().zip(bytes.as_chunks_mut::<BYTES>().0);
        for (lut, (there, bytes)) in luts.iter().zip(places) {
            if there.as_ref().is_some_and(|own| Arc::ptr_eq(own, lut)) {
                continue;
            }
            for (bytes, colour) in bytes.as_chunks_mut().0.iter_mut().zip(&**lut) {
                *bytes = colour.to_ne_bytes();
            }
            *there = Some(Arc::clone(lut));
        }
    }

    /// The first of them, so many. Nothing to copy when there are none.
    pub fn whole(&self, count: usize) -> Option<vk::BufferCopy> {
        (count > 0).then(|| vk::BufferCopy::default().size((count * BYTES) as u64))
    }
}
