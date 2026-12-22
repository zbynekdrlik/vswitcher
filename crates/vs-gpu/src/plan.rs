/// What the program of one slot is made of. Inputs are named by their number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub picture: usize,
    /// A second input over the picture, and how much of it.
    pub fade: Option<(usize, Share)>,
}

impl Plan {
    pub fn cut(picture: usize) -> Self {
        Self {
            picture,
            fade: None,
        }
    }

    pub fn fade(from: usize, to: usize, share: Share) -> Self {
        Self {
            picture: from,
            fade: Some((to, share)),
        }
    }
}

/// How much of the second picture is in the program, in 1/65536. Whole numbers, so that the card and
/// the processor come to the same bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Share(u32);

impl Share {
    const WHOLE: u32 = 1 << 16;

    /// `part` out of `whole`, for example the frames of a fade that have passed out of all of them.
    /// More than the whole is the whole, and so is anything out of nothing: a fade without frames is
    /// over.
    pub fn of(part: u64, whole: u64) -> Self {
        if part >= whole {
            return Self(Self::WHOLE);
        }
        let share = u128::from(part) * u128::from(Self::WHOLE) / u128::from(whole);
        Self(share as u32)
    }

    /// One byte of the program. `mix.wgsl` does the same.
    pub(crate) fn mix(self, first: u8, second: u8) -> u8 {
        let sum = u32::from(first) * (Self::WHOLE - self.0) + u32::from(second) * self.0;
        ((sum + Self::WHOLE / 2) / Self::WHOLE) as u8
    }

    /// The number that the shader gets.
    pub(crate) fn raw(self) -> u32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_is_a_part_of_the_whole() {
        assert_eq!(Share::of(0, 25).raw(), 0);
        assert_eq!(Share::of(1, 4).raw(), 16_384);
        assert_eq!(Share::of(24, 25).raw(), 62_914);
        assert_eq!(Share::of(25, 25).raw(), 65_536);
        assert_eq!(Share::of(26, 25).raw(), 65_536);
        assert_eq!(Share::of(0, 0).raw(), 65_536);
        assert_eq!(Share::of(u64::MAX / 2, u64::MAX).raw(), 32_767);
    }

    #[test]
    fn a_byte_is_rounded_to_the_nearest() {
        let half = Share::of(1, 2);
        assert_eq!(half.mix(10, 20), 15);
        assert_eq!(half.mix(10, 21), 16);
        assert_eq!(half.mix(255, 255), 255);
        assert_eq!(Share::of(1, 4).mix(0, 255), 64);
        assert_eq!(Share::of(1, 4).mix(255, 0), 191);
    }
}
