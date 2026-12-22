use swash::scale::{Render, ScaleContext, Source};
use swash::shape::ShapeContext;
use swash::zeno::Vector;
use swash::{FontRef, GlyphId};

/// Red, green, blue and how much it covers.
pub(crate) type Colour = [u8; 4];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rect {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Something to draw on. It starts as nothing. Its colours are multiplied by how much they cover.
pub(crate) struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// Text of one size, as in CSS.
pub(crate) struct Pen<'a> {
    pub(crate) font: FontRef<'a>,
    pub(crate) size: f32,
}

/// The letters of a text, where each of them starts, and how wide they are together.
struct Line {
    letters: Vec<(GlyphId, f32)>,
    width: f32,
}

impl Canvas {
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
        }
    }

    pub(crate) fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    /// Fills a rectangle. What reaches out of the canvas is left out.
    pub(crate) fn fill(&mut self, rect: Rect, colour: Colour) {
        self.fill_with(rect, |_, _| colour);
    }

    /// Fills a rectangle with a colour for every pixel.
    pub(crate) fn fill_with(&mut self, rect: Rect, colour: impl Fn(u32, u32) -> Colour) {
        for y in rect.y..(rect.y + rect.height).min(self.height) {
            for x in rect.x..(rect.x + rect.width).min(self.width) {
                self.lay(x, y, colour(x, y));
            }
        }
    }

    /// Draws the inner edge of a rectangle.
    pub(crate) fn frame(&mut self, rect: Rect, thickness: u32, colour: Colour) {
        let Rect {
            x,
            y,
            width,
            height,
        } = rect;
        let thickness = thickness.min(width / 2).min(height / 2);
        let sides = height - 2 * thickness;
        let part = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        for edge in [
            part(x, y, width, thickness),
            part(x, y + height - thickness, width, thickness),
            part(x, y + thickness, thickness, sides),
            part(x + width - thickness, y + thickness, thickness, sides),
        ] {
            self.fill(edge, colour);
        }
    }

    /// Writes one line that starts at `x`, its letters in the middle of the height of `inside`. What reaches
    /// out of `inside` is left out.
    pub(crate) fn write(&mut self, pen: &Pen, x: f32, inside: Rect, text: &str, colour: Colour) {
        let metrics = pen.font.metrics(&[]).scale(pen.size);
        let above = inside.height as f32 - metrics.ascent - metrics.descent;
        let base = (inside.y as f32 + above / 2.0 + metrics.ascent).round() as i32;
        let right = (inside.x + inside.width).min(self.width);
        let bottom = (inside.y + inside.height).min(self.height);
        let mut context = ScaleContext::new();
        let mut scaler = context.builder(pen.font).size(pen.size).build();
        for (letter, at) in pen.line(text).letters {
            let start = x + at;
            let image = Render::new(&[Source::Outline])
                .offset(Vector::new(start.fract(), 0.0))
                .render(&mut scaler, letter);
            let Some(image) = image else { continue };
            let (left, top) = (
                start as i32 + image.placement.left,
                base - image.placement.top,
            );
            let width = image.placement.width.max(1) as usize;
            for (row, parts) in image.data.chunks(width).enumerate() {
                for (column, part) in parts.iter().enumerate() {
                    let (x, y) = (left + column as i32, top + row as i32);
                    let is_inside = (inside.x as i32..right as i32).contains(&x)
                        && (inside.y as i32..bottom as i32).contains(&y);
                    if is_inside {
                        let [r, g, b, a] = colour;
                        let covers = u32::from(a) * u32::from(*part) / 255;
                        self.lay(x as u32, y as u32, [r, g, b, covers as u8]);
                    }
                }
            }
        }
    }

    /// Lays a colour over a pixel inside the canvas.
    fn lay(&mut self, x: u32, y: u32, [r, g, b, a]: Colour) {
        let at = (y as usize * self.width as usize + x as usize) * 4;
        let pixel = &mut self.pixels[at..at + 4];
        let a = u32::from(a);
        for (under, over) in pixel.iter_mut().zip([r, g, b, 255]) {
            let sum = u32::from(over) * a + u32::from(*under) * (255 - a);
            *under = ((sum + 127) / 255) as u8;
        }
    }
}

impl Pen<'_> {
    pub(crate) fn width(&self, text: &str) -> f32 {
        self.line(text).width
    }

    /// The text, or its beginning when it is longer than `most`.
    pub(crate) fn fit(&self, text: &str, most: f32) -> String {
        if self.width(text) <= most {
            return text.into();
        }
        let mut short: String = text.into();
        while short.pop().is_some() {
            let shown = format!("{}…", short.trim_end());
            if self.width(&shown) <= most {
                return shown;
            }
        }
        String::new()
    }

    fn line(&self, text: &str) -> Line {
        let mut context = ShapeContext::new();
        let mut shaper = context.builder(self.font).size(self.size).build();
        shaper.add_str(text);
        let mut line = Line {
            letters: Vec::new(),
            width: 0.0,
        };
        shaper.shape_with(|cluster| {
            for glyph in cluster.glyphs {
                line.letters.push((glyph.id, line.width));
                line.width += glyph.advance;
            }
        });
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> FontRef<'static> {
        FontRef::from_index(include_bytes!("../fonts/Barlow-SemiBold.ttf"), 0).unwrap()
    }

    #[test]
    fn a_text_is_as_wide_as_its_letters() {
        let font = font();
        let width = |size, text| Pen { font, size }.width(text);
        assert_eq!(width(20.0, ""), 0.0);
        let one = width(20.0, "n");
        assert!((width(20.0, "nnnn") - 4.0 * one).abs() < 0.01);
        assert!((width(40.0, "n") - 2.0 * one).abs() < 0.01);
        // The size is that of CSS, 1000 units of the font. FreeType measures the same.
        for (text, wanted) in [("0", 568.0), ("Cam 1", 2508.0), ("AV", 1229.0)] {
            assert!((width(1000.0, text) - wanted).abs() < 0.1, "{text}");
        }
    }

    #[test]
    fn a_text_that_is_too_long_ends_with_an_ellipsis() {
        let font = font();
        let pen = Pen { font, size: 20.0 };
        let whole = "Kamera pri pódiu";
        let width = pen.width(whole);
        assert_eq!(pen.fit(whole, width), whole);
        assert_eq!(pen.fit(whole, width - 0.1), "Kamera pri pó…");
        // No gap before it.
        assert_eq!(pen.fit(whole, pen.width("Kamera …")), "Kamera…");
        assert_eq!(pen.fit(whole, pen.width("…")), "…");
        assert_eq!(pen.fit(whole, 1.0), "");
    }

    #[test]
    fn colours_cover_each_other_in_part() {
        let mut canvas = Canvas::new(2, 1);
        let all = Rect {
            x: 0,
            y: 0,
            width: 9,
            height: 9,
        };
        canvas.fill(all, [200, 100, 0, 128]);
        assert_eq!(canvas.pixels[..4], [100, 50, 0, 128]);
        canvas.fill(all, [0, 0, 255, 51]);
        assert_eq!(canvas.into_pixels()[4..], [80, 40, 51, 153]);
    }

    /// The first and the last column and row with a colour.
    fn ink(canvas: &Canvas) -> [u32; 4] {
        let covered = canvas
            .pixels
            .chunks(4)
            .enumerate()
            .filter(|(_, p)| p[3] > 0);
        let places = covered.map(|(i, _)| (i as u32 % canvas.width, i as u32 / canvas.width));
        places.fold([u32::MAX, 0, u32::MAX, 0], |[l, r, t, b], (x, y)| {
            [l.min(x), r.max(x), t.min(y), b.max(y)]
        })
    }

    #[test]
    fn a_letter_stands_where_the_font_says() {
        let pen = Pen {
            font: font(),
            size: 200.0,
        };
        let inside = Rect {
            x: 20,
            y: 30,
            width: 300,
            height: 260,
        };
        let mut canvas = Canvas::new(400, 400);
        canvas.write(&pen, 50.0, inside, "I", [10, 20, 30, 128]);
        // Above and below the 240 of the font are 10 each, so the foot of the letter is at 30 + 10 + 200. FreeType
        // gives the letter 140 above its foot, and it is 52.4 wide with the same gap on both sides.
        let [left, right, top, bottom] = ink(&canvas);
        assert!((239..=240).contains(&bottom), "{bottom}");
        assert!(bottom + 1 - top >= 140 && bottom + 1 - top <= 142, "{top}");
        assert!(
            (left + right).abs_diff(2 * 50 + 52) <= 2,
            "{left} to {right}"
        );
        assert!((60..70).contains(&left), "{left}");
        // Half of the colour, everywhere inside the letter.
        let middle = ((170 * 400 + 76) * 4) as usize;
        assert_eq!(canvas.pixels[middle..middle + 4], [5, 10, 15, 128]);
        // Its edges are soft.
        let is_soft = |p: &&[u8]| (1..128).contains(&p[3]);
        assert!(canvas.pixels.chunks(4).filter(is_soft).count() > 100);
    }

    #[test]
    fn letters_do_not_leave_their_place() {
        let pen = Pen {
            font: font(),
            size: 40.0,
        };
        let inside = Rect {
            x: 13,
            y: 17,
            width: 50,
            height: 12,
        };
        let mut canvas = Canvas::new(200, 100);
        canvas.write(&pen, 8.0, inside, "MMMMM", [255; 4]);
        assert_eq!(ink(&canvas), [13, 13 + 49, 17, 17 + 11]);
        // Nor the canvas.
        let mut canvas = Canvas::new(40, 20);
        canvas.write(&pen, -5.0, inside, "MMMMM", [255; 4]);
        assert_eq!(ink(&canvas), [13, 39, 17, 19]);
    }

    #[test]
    fn a_frame_is_as_thick_as_its_rectangle_allows() {
        let free = |width, height| {
            let mut canvas = Canvas::new(width, height);
            let rect = Rect {
                x: 0,
                y: 0,
                width,
                height,
            };
            canvas.frame(rect, 4, [9, 9, 9, 255]);
            canvas.pixels.chunks(4).filter(|p| p[3] == 0).count()
        };
        // One pixel is all that 3 allow, and 20 allow the whole 4.
        assert_eq!(free(9, 3), 7);
        assert_eq!(free(3, 9), 7);
        assert_eq!(free(20, 20), 12 * 12);
    }

    #[test]
    fn a_frame_is_never_thicker_than_its_rectangle() {
        let mut canvas = Canvas::new(5, 4);
        let rect = Rect {
            x: 1,
            y: 1,
            width: 3,
            height: 2,
        };
        canvas.frame(rect, 7, [9, 9, 9, 255]);
        let covered: Vec<_> = canvas.pixels.chunks(4).map(|p| p[3] / 255).collect();
        let rows: Vec<_> = covered.chunks(5).collect();
        assert_eq!(rows[0], [0; 5]);
        assert_eq!(rows[1], [0, 1, 1, 1, 0]);
        assert_eq!(rows[2], [0, 1, 1, 1, 0]);
        assert_eq!(rows[3], [0; 5]);
    }
}
