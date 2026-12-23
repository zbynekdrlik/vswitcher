use crate::{Error, Size};

/// Copies the upper left part of a picture whose pixels are blue, green, red and how much they cover, and puts
/// the red first. Neither has gaps between its rows.
pub(crate) fn crop(size: Size, bgra: &[u8], to_size: Size, to: &mut [u8]) -> Result<(), Error> {
    let row = |size: Size| size.width as usize * 4;
    let fits = size.covers(to_size)
        && bgra.len() == row(size) * size.height as usize
        && to.len() == row(to_size) * to_size.height as usize;
    if !fits || to.is_empty() {
        return Err(Error::WrongPixels(to_size));
    }
    let rows = to
        .chunks_exact_mut(row(to_size))
        .zip(bgra.chunks_exact(row(size)));
    for (to, from) in rows {
        let (to, from) = (to.as_chunks_mut().0, from.as_chunks().0);
        for (to, &[blue, green, red, cover]) in to.iter_mut().zip(from) {
            *to = [red, green, blue, cover];
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> Size {
        Size { width, height }
    }

    #[test]
    fn a_picture_loses_what_is_too_much_and_has_the_red_first() {
        let from: Vec<u8> = (0..3 * 3 * 4).collect();
        let mut to = [0; 2 * 2 * 4];
        crop(size(3, 3), &from, size(2, 2), &mut to).unwrap();
        assert_eq!(to, [2, 1, 0, 3, 6, 5, 4, 7, 14, 13, 12, 15, 18, 17, 16, 19]);
        let mut same = [0; 3 * 3 * 4];
        crop(size(3, 3), &from, size(3, 3), &mut same).unwrap();
        assert_eq!(same[same.len() - 4..], [34, 33, 32, 35]);
    }

    #[test]
    fn a_picture_that_is_too_small_is_refused() {
        let mut to = [0; 2 * 2 * 4];
        let mut crop = |width, height, bytes, wanted| {
            crop(size(width, height), &vec![0; bytes], wanted, &mut to).is_ok()
        };
        let wanted = size(2, 2);
        assert!(crop(2, 2, 16, wanted));
        for (width, height, bytes) in [(1, 2, 8), (2, 1, 8), (2, 2, 15), (2, 2, 17)] {
            assert!(!crop(width, height, bytes, wanted), "{width}x{height}");
        }
        assert!(!crop(2, 2, 16, size(2, 1)));
        assert!(!crop(0, 0, 0, size(0, 0)));
    }
}
