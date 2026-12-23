use std::sync::Arc;

use crate::{Code, Error, Inputs, Kept, Layer};

/// What the program of one slot is made of.
#[derive(Debug, Clone)]
pub struct Plan {
    pub first: Side,
    /// A second one over the first, and how much of it.
    pub fade: Option<(Side, Share)>,
    /// Over everything else. The views leave it out.
    pub code: Option<Arc<Code>>,
}

/// One of the two pictures of a fade, or the only one.
#[derive(Debug, Clone)]
pub struct Side {
    pub picture: Kept,
    /// What lies over it and how much of it, from below. At most [`Side::OVER`]; what has no share is not
    /// counted.
    pub over: Vec<(Layer, Share)>,
}

impl Side {
    /// The most layers over one picture.
    pub const OVER: usize = 3;
}

impl From<Kept> for Side {
    fn from(picture: Kept) -> Self {
        Self {
            picture,
            over: Vec::new(),
        }
    }
}

impl Plan {
    pub fn cut(picture: impl Into<Side>) -> Self {
        Self {
            first: picture.into(),
            fade: None,
            code: None,
        }
    }

    pub fn fade(from: impl Into<Side>, to: impl Into<Side>, share: Share) -> Self {
        Self {
            first: from.into(),
            fade: Some((to.into(), share)),
            code: None,
        }
    }

    /// The first picture and, in a fade, the second.
    pub fn sides_mut(&mut self) -> impl Iterator<Item = &mut Side> {
        let second = self.fade.as_mut().map(|(side, _)| side);
        [&mut self.first].into_iter().chain(second)
    }
}

impl Inputs {
    /// The same picture in a place here. One that was kept for a card that was open before is copied.
    pub fn own(&self, picture: &Kept) -> Result<Kept, Error> {
        if self.has(picture) {
            Ok(picture.clone())
        } else {
            self.keep(&picture.picture())
        }
    }

    /// The same plan with pictures that are here. A layer cannot be copied, so one of another card is left out;
    /// a new one comes soon.
    pub fn with_own(&self, plan: &Plan) -> Result<Plan, Error> {
        let mut plan = plan.clone();
        for Side { picture, over } in plan.sides_mut() {
            *picture = self.own(picture)?;
            over.retain(|(layer, _)| self.has_layer(layer));
        }
        Ok(plan)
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
