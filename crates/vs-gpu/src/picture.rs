use std::fmt;

use crate::Error;

/// The size of a planar 8-bit 4:2:2 picture. The width is even.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// The planes of a picture without gaps between the lines. `u` and `v` have half the width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture<'a> {
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
}

/// A picture as a decoder gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoded<'a> {
    Whole(Picture<'a>),
    /// Only half of the width and of the height were decoded. It is doubled while it is kept.
    Half(Picture<'a>),
}

/// The planes of a picture to write into.
#[derive(Debug, PartialEq, Eq)]
pub struct PictureMut<'a> {
    pub y: &'a mut [u8],
    pub u: &'a mut [u8],
    pub v: &'a mut [u8],
}

impl Size {
    pub const FULL_HD: Self = Self {
        width: 1920,
        height: 1080,
    };

    /// All three planes together.
    pub fn bytes(self) -> usize {
        self.luma().saturating_mul(2)
    }

    /// The planes in bytes where they follow each other.
    pub fn split(self, bytes: &[u8]) -> Result<Picture<'_>, Error> {
        self.check(bytes.len())?;
        let (y, chroma) = bytes.split_at(self.luma());
        let (u, v) = chroma.split_at(self.luma() / 2);
        Ok(Picture { y, u, v })
    }

    pub fn split_mut(self, bytes: &mut [u8]) -> Result<PictureMut<'_>, Error> {
        self.check(bytes.len())?;
        let (y, chroma) = bytes.split_at_mut(self.luma());
        let (u, v) = chroma.split_at_mut(self.luma() / 2);
        Ok(PictureMut { y, u, v })
    }

    /// Whether a picture of this size has all pixels of the other one.
    pub(crate) fn covers(self, other: Self) -> bool {
        self.width >= other.width && self.height >= other.height
    }

    /// Whether a part of this size that starts at `x` and `y` lies in a picture of this one.
    pub(crate) fn has_inside(self, (x, y): (u32, u32), part: Self) -> bool {
        let ends =
            |start: u32, length, whole| start.checked_add(length).is_some_and(|end| end <= whole);
        ends(x, part.width, self.width) && ends(y, part.height, self.height)
    }

    fn luma(self) -> usize {
        self.width as usize * self.height as usize
    }

    pub(crate) fn check(self, bytes: usize) -> Result<(), Error> {
        if self.width.is_multiple_of(2) && bytes == self.bytes() {
            Ok(())
        } else {
            Err(Error::WrongPlanes(self))
        }
    }

    /// Half of the width and of the height, when that is a picture too.
    pub fn half(self) -> Option<Self> {
        let is_even = self.width.is_multiple_of(4) && self.height.is_multiple_of(2);
        is_even.then_some(Self {
            width: self.width / 2,
            height: self.height / 2,
        })
    }

    pub(crate) fn fits(self, picture: &Picture) -> bool {
        let chroma = self.luma() / 2;
        picture.y.len() == self.luma() && picture.u.len() == chroma && picture.v.len() == chroma
    }
}

impl<'a> From<&Picture<'a>> for Decoded<'a> {
    fn from(picture: &Picture<'a>) -> Self {
        Self::Whole(*picture)
    }
}

impl Decoded<'_> {
    /// Whether it fills a picture of this size.
    pub(crate) fn fills(&self, size: Size) -> bool {
        match self {
            Self::Whole(picture) => size.fits(picture),
            Self::Half(picture) => size.half().is_some_and(|half| half.fits(picture)),
        }
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl PictureMut<'_> {
    /// Panics when the planes are not equally long, like [`slice::copy_from_slice`].
    pub(crate) fn copy_from(&mut self, picture: &Picture) {
        self.y.copy_from_slice(picture.y);
        self.u.copy_from_slice(picture.u);
        self.v.copy_from_slice(picture.v);
    }

    /// Writes a picture that [fills](Decoded::fills) this one of `size`.
    pub(crate) fn take(&mut self, size: Size, picture: Decoded) {
        let half = match picture {
            Decoded::Whole(picture) => return self.copy_from(&picture),
            Decoded::Half(half) => half,
        };
        let width = size.width as usize;
        double(half.y, self.y, width);
        double(half.u, self.u, width / 2);
        double(half.v, self.v, width / 2);
    }
}

/// Every pixel becomes four, in a plane of this width.
fn double(from: &[u8], into: &mut [u8], width: usize) {
    let lines = into.chunks_exact_mut(width * 2);
    for (from, lines) in from.chunks_exact(width / 2).zip(lines) {
        let (line, next) = lines.split_at_mut(width);
        let (pairs, _) = line.as_chunks_mut::<2>();
        for (pixel, pair) in from.iter().zip(pairs) {
            *pair = [*pixel; 2];
        }
        next.copy_from_slice(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Size = Size {
        width: 4,
        height: 2,
    };

    #[test]
    fn planes_follow_each_other() {
        let mut bytes: Vec<u8> = (0..16).collect();
        let picture = SMALL.split(&bytes).unwrap();
        assert_eq!(picture.y, [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(picture.u, [8, 9, 10, 11]);
        assert_eq!(picture.v, [12, 13, 14, 15]);
        assert!(SMALL.fits(&picture));

        let planes = SMALL.split_mut(&mut bytes).unwrap();
        assert_eq!((planes.y.len(), planes.u[0], planes.v[0]), (8, 8, 12));
    }

    #[test]
    fn other_sizes_are_refused() {
        let error = SMALL.split(&[0; 15]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the planes are not those of a picture of 4x2"
        );
        assert!(SMALL.split_mut(&mut [0; 17]).is_err());
        let odd = Size {
            width: 3,
            height: 2,
        };
        assert!(odd.split(&[0; 12]).is_err());
    }

    #[test]
    fn every_plane_has_to_fit() {
        let plane = [0; 8];
        let picture = |y, u, v| Picture {
            y: &plane[..y],
            u: &plane[..u],
            v: &plane[..v],
        };
        assert!(SMALL.fits(&picture(8, 4, 4)));
        assert!(!SMALL.fits(&picture(7, 4, 4)));
        assert!(!SMALL.fits(&picture(8, 5, 4)));
        assert!(!SMALL.fits(&picture(8, 4, 3)));
    }

    #[test]
    fn a_picture_covers_a_smaller_one_and_has_its_parts_inside() {
        let size = |width, height| Size { width, height };
        assert!(SMALL.covers(SMALL) && SMALL.covers(size(2, 1)));
        assert!(!SMALL.covers(size(5, 2)) && !SMALL.covers(size(4, 3)));

        let part = size(3, 1);
        assert!(SMALL.has_inside((0, 0), SMALL) && SMALL.has_inside((1, 1), part));
        assert!(!SMALL.has_inside((2, 1), part) && !SMALL.has_inside((1, 2), part));
        assert!(!SMALL.has_inside((u32::MAX, 0), part));
    }
}
