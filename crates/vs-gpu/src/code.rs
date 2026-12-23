use crate::{Error, PictureMut, Size};

/// The colours of grey.
const NEUTRAL: u8 = 128;

/// A small grey picture that covers a part of the finished program, such as a code for a measurement. It is the
/// same in everything that is made of the plan, except in the views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    x: u32,
    y: u32,
    size: Size,
    /// Its brightness.
    luma: Vec<u8>,
}

impl Code {
    /// The most points of one: more than vstack gives to a code in a picture of 1080 lines.
    pub const MOST: usize = 320 * 320;

    /// What a buffer needs for the brightness and for a line of colours.
    pub(crate) const MOST_BYTES: usize = 2 * Self::MOST;

    /// Its left upper corner in the program and its points, line by line. Two points beside each other share
    /// their colours, so it begins and ends between two pairs.
    pub fn new(x: u32, y: u32, size: Size, luma: Vec<u8>) -> Result<Self, Error> {
        let points = size.width as usize * size.height as usize;
        let is_right = luma.len() == points && points <= Self::MOST;
        let has_pairs = [x, size.width].iter().all(|n| n.is_multiple_of(2));
        if is_right && has_pairs {
            Ok(Self { x, y, size, luma })
        } else {
            Err(Error::WrongPixels(size))
        }
    }

    pub(crate) fn check(&self, program: Size) -> Result<(), Error> {
        if program.has_inside((self.x, self.y), self.size) {
            Ok(())
        } else {
            Err(Error::WrongPixels(self.size))
        }
    }

    /// Writes it as [`runs`](Self::runs) reads it.
    pub(crate) fn write(&self, buffer: &mut [u8]) {
        let (luma, rest) = buffer.split_at_mut(self.luma.len());
        luma.copy_from_slice(&self.luma);
        rest[..self.size.width as usize / 2].fill(NEUTRAL);
    }

    /// What goes where in a program of this size, whose planes follow each other: from, to, and how many bytes.
    pub(crate) fn runs(&self, program: Size) -> impl Iterator<Item = [usize; 3]> {
        let [x, y, width] = [self.x, self.y, self.size.width].map(|n| n as usize);
        let (stride, points) = (program.width as usize, program.bytes() / 2);
        let colours = self.luma.len();
        (0..self.size.height as usize).flat_map(move |line| {
            let start = (y + line) * stride + x;
            let u = points + start / 2;
            [
                [line * width, start, width],
                [colours, u, width / 2],
                [colours, u + points / 2, width / 2],
            ]
        })
    }

    /// Covers its part of a program that it was checked for.
    pub(crate) fn cover(&self, program: Size, picture: &mut PictureMut) {
        let mut own = vec![0; self.luma.len() + self.size.width as usize / 2];
        self.write(&mut own);
        let points = program.bytes() / 2;
        for [from, to, bytes] in self.runs(program) {
            let own = &own[from..from + bytes];
            // Which plane it is.
            let (plane, to) = match to.checked_sub(points) {
                None => (&mut *picture.y, to),
                Some(u) => match u.checked_sub(points / 2) {
                    None => (&mut *picture.u, u),
                    Some(v) => (&mut *picture.v, v),
                },
            };
            plane[to..to + bytes].copy_from_slice(own);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        width: 4,
        height: 2,
    };

    #[test]
    fn it_covers_its_points_and_their_colours() {
        let program = Size {
            width: 8,
            height: 4,
        };
        let mut bytes = vec![7; program.bytes()];
        let code = Code::new(2, 1, SIZE, (10..18).collect()).unwrap();
        code.check(program).unwrap();
        code.cover(program, &mut program.split_mut(&mut bytes).unwrap());
        let picture = program.split(&bytes).unwrap();
        let line = |a, b, c, d| [7, 7, a, b, c, d, 7, 7];
        let luma = [[7; 8], line(10, 11, 12, 13), line(14, 15, 16, 17), [7; 8]];
        assert_eq!(picture.y, luma.as_flattened());
        let colours = [[7; 4], [7, 128, 128, 7], [7, 128, 128, 7], [7; 4]];
        assert_eq!(picture.u, colours.as_flattened());
        assert_eq!(picture.v, colours.as_flattened());
    }

    #[test]
    fn it_has_its_points_and_ends_between_pairs() {
        let is_right = |x, size: Size, points| Code::new(x, 1, size, vec![0; points]).is_ok();
        assert!(is_right(2, SIZE, 8));
        assert!(!is_right(1, SIZE, 8));
        assert!(!is_right(2, SIZE, 7));
        let odd = Size {
            width: 3,
            height: 2,
        };
        assert!(!is_right(2, odd, 6));
        let most = Size {
            width: 320,
            height: 320,
        };
        assert!(is_right(0, most, 320 * 320));
        // Its buffer has room for it.
        let code = Code::new(0, 0, most, vec![9; 320 * 320]).unwrap();
        let mut buffer = vec![0; Code::MOST_BYTES];
        code.write(&mut buffer);
        assert_eq!(
            buffer[320 * 320 - 1..][..161],
            [&[9][..], &[128; 160]].concat()
        );
        let more = Size {
            height: 321,
            ..most
        };
        assert!(!is_right(0, more, 320 * 321));
    }

    #[test]
    fn it_lies_inside_the_program() {
        let code = |x, y| Code::new(x, y, SIZE, vec![0; 8]).unwrap();
        let program = Size {
            width: 8,
            height: 4,
        };
        assert!(code(4, 2).check(program).is_ok());
        assert!(code(6, 2).check(program).is_err());
        assert!(code(4, 3).check(program).is_err());
    }
}
