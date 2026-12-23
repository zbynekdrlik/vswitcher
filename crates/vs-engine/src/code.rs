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
const BLACK: u32 = 16;
const WHITE: u32 = 235;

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
    let mut luma = vec![WHITE as u8; (size.width * size.height) as usize];
    for (x, y, grey) in square.enumerate_pixels() {
        let bright = BLACK + u32::from(grey.0[0]) * (WHITE - BLACK) / 255;
        luma[(y * size.width + x) as usize] = bright as u8;
    }
    Code::new(place.x / 2 * 2, place.y, size, luma)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_too_small_for_it_has_none() {
        let of = |width, height| code(Size { width, height }, Due::default());
        assert!(of(1920, 1080).is_ok() && of(1280, 720).is_ok());
        assert!(of(16, 16).is_err());
    }
}
