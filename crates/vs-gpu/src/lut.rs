//! The own LUTs that fields go through, on the card.

use std::sync::Arc;

use ash::vk;
use card_compute::{Kit, Mapped};

use crate::Error;

/// How many points of red, of green and of blue a LUT has, as written in the shader.
pub const LUT_SIDE: usize = 65;
/// The bytes of a LUT on the card.
pub(crate) const BYTES: usize = LUT_SIDE.pow(3) * 4;

/// A colour for each of [`LUT_SIDE`]³ colours, where red changes the fastest. Red, green and blue have 10 bits each, red
/// the lowest, in quarters of a step of 8 bits, so 1020 is the most. The colours between them are mixed.
pub type Lut = Arc<[u32]>;

/// The bytes for so many of them. Without a LUT nobody looks there, but a shader has to have something.
pub(crate) fn room(count: usize) -> usize {
    count.max(1).saturating_mul(BYTES)
}

/// The room for the LUTs of a slot.
pub(crate) struct Luts {
    pub there: There,
    bytes: Mapped,
    pub system: vk::Buffer,
    /// From here the card reads them, thousands of times for each field.
    pub card: vk::Buffer,
}

impl Luts {
    pub fn new(kit: &mut Kit, count: usize) -> Result<Self, Error> {
        use vk::BufferUsageFlags as Usage;
        let bytes = room(count);
        let (system, mapped) = kit.system_buffer(bytes, Usage::TRANSFER_SRC)?;
        Ok(Self {
            there: There(vec![None; count]),
            bytes: mapped,
            system,
            card: kit.card_buffer(bytes, Usage::STORAGE_BUFFER | Usage::TRANSFER_DST)?,
        })
    }

    /// Writes the LUTs of a slot that the card does not have yet, and says what to copy for them. All of them have a
    /// place.
    ///
    /// # Safety
    ///
    /// The card is open and does not use this place.
    pub unsafe fn lay(&mut self, luts: &[Lut]) -> Vec<vk::BufferCopy> {
        // SAFETY: the caller answers for it.
        let places = unsafe { self.bytes.bytes_mut() }.as_chunks_mut::<BYTES>().0;
        let missing = self.there.missing(luts);
        for n in &missing {
            for (bytes, colour) in places[*n].as_chunks_mut().0.iter_mut().zip(&*luts[*n]) {
                *bytes = colour.to_ne_bytes();
            }
        }
        let copy = |n: usize| {
            let at = (n * BYTES) as u64;
            let copy = vk::BufferCopy::default().src_offset(at).dst_offset(at);
            copy.size(BYTES as u64)
        };
        missing.into_iter().map(copy).collect()
    }
}

/// The LUTs that the card has, each at its place. One is more than a megabyte, too much to copy it for every slot.
pub(crate) struct There(Vec<Option<Lut>>);

impl There {
    /// The numbers of those that are not at their places. Their places are nobody's until [`keep`](Self::keep).
    fn missing(&mut self, luts: &[Lut]) -> Vec<usize> {
        let mut missing = Vec::new();
        for (n, (there, lut)) in self.0.iter_mut().zip(luts).enumerate() {
            if !there.as_ref().is_some_and(|own| Arc::ptr_eq(own, lut)) {
                *there = None;
                missing.push(n);
            }
        }
        missing
    }

    /// The commands that copy them are on their way to the card.
    pub fn keep(&mut self, luts: Vec<Lut>) {
        for (there, lut) in self.0.iter_mut().zip(luts) {
            *there = Some(lut);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Lut, There};

    #[test]
    fn a_lut_goes_to_the_card_once() {
        let [one, two, three]: [Lut; 3] = [1, 2, 3].map(|colour| vec![colour].into());
        let luts = |luts: &[&Lut]| -> Vec<Lut> { luts.iter().map(|lut| (*lut).clone()).collect() };
        let mut there = There(vec![None; 3]);
        assert_eq!(there.missing(&luts(&[&one, &two])), [0, 1]);
        // It did not get there.
        assert_eq!(there.missing(&luts(&[&one, &two])), [0, 1]);
        there.keep(luts(&[&one, &two]));
        assert!(there.missing(&luts(&[&one, &two])).is_empty());
        // Fewer of them leave the others where they are.
        there.keep(luts(&[&one]));
        assert!(there.missing(&luts(&[&one, &two])).is_empty());
        assert_eq!(there.missing(&luts(&[&one, &three, &two])), [1, 2]);
        // What was there before is written over.
        assert_eq!(there.missing(&luts(&[&one, &two])), [1]);
        // It is the same one, not one with the same colours.
        assert_eq!(there.missing(&[vec![1].into()]), [0]);
    }
}
