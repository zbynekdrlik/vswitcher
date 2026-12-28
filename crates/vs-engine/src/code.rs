//! The code for measuring. While a test has it switched on, it lies over the program and says which picture this is
//! and when its slot began. What it says, how it looks and where it is comes from vstack, as in the program that
//! reads it.

use burn_geom::burn_regions::{BurnSlot, slot_rect};
use burn_geom::code::{Payload, render_payload_qr};
use vs_gpu::{Code, Error, Size};

use crate::program::Due;

/// The number by which the release test knows the strih.
pub const RUN: u32 = 911_002;

/// Black and white in the limited range of the cameras.
const BLACK: u8 = 16;
const WHITE: u8 = 235;

/// The code for the picture of this slot, in the corner that belongs to the strih.
pub(crate) fn code(program: Size, due: Due) -> Result<Code, Error> {
    let place = slot_rect(BurnSlot::BottomLeft, program.width, program.height);
    let place = place.ok_or(Error::WrongPixels(program))?;
    let says = Payload {
        run_id: RUN,
        // It only has to be another one for each picture. The number begins again after four years.
        frame_id: due.slot as u32,
        gen_ts_ns: due.grid_ns,
    };
    let square = render_payload_qr(&says, place.h);
    // One point for each of its squares is the least, also where that is more than there is room for.
    if square.height() > place.h {
        return Err(Error::WrongPixels(program));
    }
    // Two points beside each other share their colours, so a white column is added to an odd width.
    let size = Size {
        width: square.width().next_multiple_of(2),
        height: square.height(),
    };
    let mut luma = vec![WHITE; (size.width * size.height) as usize];
    for (x, y, grey) in square.enumerate_pixels() {
        let is_black = grey.0[0] == 0;
        luma[(y * size.width + x) as usize] = if is_black { BLACK } else { WHITE };
    }
    Code::new(place.x / 2 * 2, place.y, size, luma)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUE: Due = Due {
        missed: 0,
        is_at_start: false,
        slot: 5,
        grid_ns: 1_798_041_600_000_000_000,
    };

    fn of(width: u32, height: u32) -> Result<Code, Error> {
        code(Size { width, height }, DUE)
    }

    fn square() -> image::GrayImage {
        let says = Payload {
            run_id: RUN,
            frame_id: 5,
            gen_ts_ns: DUE.grid_ns,
        };
        render_payload_qr(&says, 302)
    }

    #[test]
    fn it_is_black_and_white_as_a_camera_sends_them_and_in_the_corner_of_the_strih() {
        let square = square();
        let bright = |grey: &u8| match grey {
            0 => 16,
            255 => 235,
            _ => panic!("{grey} is neither black nor white"),
        };
        let (width, height) = square.dimensions();
        assert_eq!(width, 287, "it is odd, so a white column follows");
        let lines = square.as_raw().chunks_exact(width as usize);
        let luma = lines.flat_map(|line| line.iter().map(bright).chain([235]));
        let size = Size {
            width: width + 1,
            height,
        };
        let wanted = Code::new(40, 738, size, luma.collect()).unwrap();
        assert!(of(1920, 1080).unwrap() == wanted);
    }

    #[test]
    fn a_program_too_small_for_it_has_none() {
        assert!(of(1280, 720).is_ok());
        assert!(of(16, 16).is_err());
        let room = |height| slot_rect(BurnSlot::BottomLeft, 1920, height).unwrap().h;
        let side = square().height();
        let just = (720..1080).find(|height| room(*height) == side);
        assert!(of(1920, just.unwrap()).is_ok());
    }
}
