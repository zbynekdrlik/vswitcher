use vs_gpu::Size;

/// How a page is seen in a picture of a given size: how large a pixel of the page is, and how many of them fit
/// in. The last one may be cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    /// In pixels of the page.
    pub(crate) width: i32,
    pub(crate) height: i32,
    /// Pixels of the picture for one of the page.
    pub(crate) scale: f32,
}

impl View {
    pub(crate) fn new(size: Size, zoom: u32) -> Self {
        let scale = zoom as f32 / 100.0;
        // As exact as Chromium counts it. With more digits a page would have a row too much at 360 %.
        let fits = |pixels: u32| (pixels as f32 / scale).ceil() as i32;
        Self {
            width: fits(size.width),
            height: fits(size.height),
            scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_fills_the_picture_at_every_size() {
        for zoom in 25..=500 {
            let view = View::new(Size::FULL_HD, zoom);
            let scale = view.scale;
            for (pixels, wanted) in [(view.width, 1920.0), (view.height, 1080.0)] {
                let drawn = pixels as f32 * scale;
                assert!(drawn >= wanted, "{zoom}: {drawn}");
                assert!(drawn - wanted <= scale, "{zoom}: {drawn}");
            }
        }
        let small = View::new(Size::FULL_HD, 360);
        assert_eq!((small.width, small.height, small.scale), (534, 300, 3.6));
        let same = View::new(Size::FULL_HD, 100);
        assert_eq!((same.width, same.height, same.scale), (1920, 1080, 1.0));
    }
}
