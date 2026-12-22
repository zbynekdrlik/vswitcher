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

    pub(crate) fn fits(self, picture: &Picture) -> bool {
        let chroma = self.luma() / 2;
        picture.y.len() == self.luma() && picture.u.len() == chroma && picture.v.len() == chroma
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
}
