//! The same pictures without the card: for the time when it fails, and as the reference of the tests.

use crate::{Error, Picture, PictureMut, Share, Size};

/// Writes the program from one picture, or from two with the share of the second.
pub fn mix(
    size: Size,
    picture: &Picture,
    fade: Option<(&Picture, Share)>,
    program: &mut PictureMut,
) -> Result<(), Error> {
    let target = Picture {
        y: program.y,
        u: program.u,
        v: program.v,
    };
    let second = fade.map(|(second, _)| second);
    if ![Some(picture), second, Some(&target)]
        .into_iter()
        .flatten()
        .all(|picture| size.fits(picture))
    {
        return Err(Error::WrongPlanes(size));
    }
    match fade {
        None => program.copy_from(picture),
        Some((second, share)) => {
            mix_plane(picture.y, second.y, share, program.y);
            mix_plane(picture.u, second.u, share, program.u);
            mix_plane(picture.v, second.v, share, program.v);
        }
    }
    Ok(())
}

fn mix_plane(first: &[u8], second: &[u8], share: Share, program: &mut [u8]) {
    for ((out, first), second) in program.iter_mut().zip(first).zip(second) {
        *out = share.mix(*first, *second);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        width: 4,
        height: 1,
    };

    #[test]
    fn mixes_every_plane() {
        let first = [0, 10, 20, 30, 40, 50, 60, 70];
        let second = [100, 110, 120, 130, 140, 150, 160, 170];
        let (first, second) = (SIZE.split(&first).unwrap(), SIZE.split(&second).unwrap());
        let mut bytes = [0; 8];
        let mut program = SIZE.split_mut(&mut bytes).unwrap();

        mix(SIZE, &first, None, &mut program).unwrap();
        assert_eq!(program.y, first.y);
        assert_eq!(program.u, first.u);
        assert_eq!(program.v, first.v);

        mix(SIZE, &first, Some((&second, Share::of(1, 2))), &mut program).unwrap();
        assert_eq!(bytes, [50, 60, 70, 80, 90, 100, 110, 120]);
    }

    #[test]
    fn refuses_planes_of_another_size() {
        let (good, bad) = ([0; 8], [0; 4]);
        let good = SIZE.split(&good).unwrap();
        let bad = Size {
            width: 2,
            height: 1,
        }
        .split(&bad)
        .unwrap();
        let mut bytes = [0; 8];
        let mut program = SIZE.split_mut(&mut bytes).unwrap();
        let half = Share::of(1, 2);

        assert!(mix(SIZE, &good, Some((&good, half)), &mut program).is_ok());
        assert!(mix(SIZE, &bad, None, &mut program).is_err());
        assert!(mix(SIZE, &good, Some((&bad, half)), &mut program).is_err());
        program.v = &mut [];
        assert!(mix(SIZE, &good, None, &mut program).is_err());
    }
}
