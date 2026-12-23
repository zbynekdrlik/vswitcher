//! The same pictures without the card: for the time when it fails, and as the reference of the tests.

use crate::{Error, Picture, PictureMut, Plan, Share};

/// Writes the program of a plan. The layers over the pictures are on the card only, so they are left out.
pub fn mix(plan: &Plan, program: &mut PictureMut) -> Result<(), Error> {
    let size = plan.first.picture.size();
    let first = plan.first.picture.picture();
    let target = Picture {
        y: program.y,
        u: program.u,
        v: program.v,
    };
    if !size.fits(&target) {
        return Err(Error::WrongPlanes(size));
    }
    match &plan.fade {
        None => program.copy_from(&first),
        Some((second, share)) => {
            let second = second.picture.picture();
            if !size.fits(&second) {
                return Err(Error::WrongPlanes(size));
            }
            mix_plane(first.y, second.y, *share, program.y);
            mix_plane(first.u, second.u, *share, program.u);
            mix_plane(first.v, second.v, *share, program.v);
        }
    }
    if let Some(code) = &plan.code {
        code.check(size)?;
        code.cover(size, program);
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
    use crate::{Inputs, Kept, Size};

    const SIZE: Size = Size {
        width: 4,
        height: 1,
    };

    fn kept(size: Size, bytes: &[u8]) -> Kept {
        let inputs = Inputs::without_card(size, 1).unwrap();
        inputs.keep(&size.split(bytes).unwrap()).unwrap()
    }

    #[test]
    fn mixes_every_plane() {
        let first = [0, 10, 20, 30, 40, 50, 60, 70];
        let second = [100, 110, 120, 130, 140, 150, 160, 170];
        let mut bytes = [0; 8];

        let cut = Plan::cut(kept(SIZE, &first));
        mix(&cut, &mut SIZE.split_mut(&mut bytes).unwrap()).unwrap();
        assert_eq!(bytes, first);

        let half = Share::of(1, 2);
        let fade = Plan::fade(kept(SIZE, &first), kept(SIZE, &second), half);
        mix(&fade, &mut SIZE.split_mut(&mut bytes).unwrap()).unwrap();
        assert_eq!(bytes, [50, 60, 70, 80, 90, 100, 110, 120]);
    }

    #[test]
    fn refuses_planes_of_another_size() {
        let good = || kept(SIZE, &[0; 8]);
        let small = Size {
            width: 2,
            height: 1,
        };
        let bad = || kept(small, &[0; 4]);
        let mut bytes = [0; 8];
        let mut program = SIZE.split_mut(&mut bytes).unwrap();
        let half = Share::of(1, 2);

        assert!(mix(&Plan::fade(good(), good(), half), &mut program).is_ok());
        assert!(mix(&Plan::cut(bad()), &mut program).is_err());
        assert!(mix(&Plan::fade(good(), bad(), half), &mut program).is_err());
        program.v = &mut [];
        assert!(mix(&Plan::cut(good()), &mut program).is_err());
    }
}
