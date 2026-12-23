use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

use crate::{Error, Picture, PictureMut, Size};

/// Makes pictures larger, so that their edges are cut off: some cameras send bars there. It holds what one
/// picture needs, so every camera has one of its own.
#[derive(Debug, Default)]
pub struct Enlarger(Resizer);

impl Enlarger {
    /// Writes the picture so many percent large, at least 100. It grows from its middle.
    pub(crate) fn enlarge(
        &mut self,
        size: Size,
        percent: u32,
        picture: &Picture,
        into: &mut PictureMut,
    ) -> Result<(), Error> {
        let wrong = || Error::WrongPlanes(size);
        // The colours have half of the columns.
        let of_colour = size.width / 2;
        for (width, from, into) in [
            (size.width, picture.y, &mut *into.y),
            (of_colour, picture.u, &mut *into.u),
            (of_colour, picture.v, &mut *into.v),
        ] {
            let height = size.height;
            let from = ImageRef::new(width, height, from, PixelType::U8).map_err(|_| wrong())?;
            let into = Image::from_slice_u8(width, height, into, PixelType::U8);
            let options = seen(width, height, percent);
            let done = self
                .0
                .resize(&from, &mut into.map_err(|_| wrong())?, &options);
            done.map_err(|_| wrong())?;
        }
        Ok(())
    }
}

/// The part of a plane that is still seen. The filter keeps a picture sharp that grows by a few percent.
fn seen(width: u32, height: u32, percent: u32) -> ResizeOptions {
    let of = |length: u32| f64::from(length) * 100.0 / f64::from(percent);
    let [width, height] = [width, height].map(|length| (f64::from(length), of(length)));
    let before = |(whole, seen): (f64, f64)| (whole - seen) / 2.0;
    ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom))
        .crop(before(width), before(height), width.1, height.1)
}
