//! From pixels as NDI has them to planes as the mix has them. Nothing is lost: both are 4:2:2.

use anyhow::ensure;
use vs_gpu::{Picture, Size};

#[derive(Default)]
pub(super) struct Planes(Vec<u8>);

impl Planes {
    /// `packed` has U, Y, V and Y again for two pixels side by side, and `stride` bytes from row to row.
    pub fn unpack(
        &mut self,
        size: Size,
        stride: usize,
        packed: &[u8],
    ) -> anyhow::Result<Picture<'_>> {
        let (width, height) = (size.width as usize, size.height as usize);
        let is_whole = stride >= width * 2 && packed.len() >= stride * height;
        ensure!(is_whole && width > 0, "a picture of {size} is not whole");
        self.0.resize(size.bytes(), 0);
        let to = size.split_mut(&mut self.0)?;
        let ys = to.y.chunks_exact_mut(width);
        let us = to.u.chunks_exact_mut(width / 2);
        let vs = to.v.chunks_exact_mut(width / 2);
        for (((row, y), u), v) in packed.chunks(stride).zip(ys).zip(us).zip(vs) {
            let (pairs, _) = row.as_chunks::<4>();
            let (y, _) = y.as_chunks_mut::<2>();
            for (((pair, y), u), v) in pairs.iter().zip(y).zip(u).zip(v) {
                *u = pair[0];
                *y = [pair[1], pair[3]];
                *v = pair[2];
            }
        }
        Ok(size.split(&self.0)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pixel_finds_its_place() {
        let size = |width, height| Size { width, height };
        let mut planes = Planes::default();
        let rows = [
            [1, 2, 3, 4, 5, 6, 7, 8, 90, 90],
            [11, 12, 13, 14, 15, 16, 17, 18, 90, 90],
        ]
        .concat();
        let picture = planes.unpack(size(4, 2), 10, &rows).unwrap();
        assert_eq!(picture.y, [2, 4, 6, 8, 12, 14, 16, 18]);
        assert_eq!(picture.u, [1, 5, 11, 15]);
        assert_eq!(picture.v, [3, 7, 13, 17]);
        // Another size in the same place, without gaps.
        let picture = planes.unpack(size(2, 1), 4, &[9, 8, 7, 6]).unwrap();
        assert_eq!(
            (picture.y, picture.u, picture.v),
            (&[8, 6][..], &[9][..], &[7][..])
        );
    }

    #[test]
    fn what_is_not_whole_is_refused() {
        let mut planes = Planes::default();
        let mut refuses = |width, height, stride, bytes| {
            let packed = vec![0; bytes];
            let size = Size { width, height };
            planes.unpack(size, stride, &packed).is_err()
        };
        assert!(!refuses(4, 2, 8, 16));
        assert!(refuses(4, 2, 8, 15), "the end is missing");
        assert!(refuses(4, 2, 7, 16), "the rows are too short");
        assert!(refuses(3, 2, 8, 16), "half a pair");
        assert!(refuses(0, 2, 0, 16));
    }
}
