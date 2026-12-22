use swash::FontRef;

use crate::canvas::{Canvas, Colour, Pen, Rect};
use crate::{Caption, Face, Fill, Mark};

const PROGRAM: Colour = [0xff, 0x3b, 0x30, 255];
const PREVIEW: Colour = [0x36, 0xd6, 0x7a, 255];
const WARNING: Colour = [0xf5, 0xa6, 0x23, 255];
const EDGE: Colour = [0, 0, 0, 255];
const FREE: Colour = [0x05, 0x05, 0x08, 255];
const STRIPES: [Colour; 2] = [[0x15, 0x15, 0x1f, 255], [0x10, 0x10, 0x18, 255]];
const LIGHT: Colour = [0xea, 0xea, 0xf0, 255];
const DARK: Colour = [0x07, 0x07, 0x0c, 255];
/// Under a name, so that it can be read on any picture.
const SHADE: Colour = [0, 0, 0, 0x99];

/// Lengths in hundredths of the width of the view, so that a view of another size looks the same.
const THIN: f32 = 0.18;
const THICK: f32 = 0.3;
const TAG: f32 = 1.15;
const NAME: f32 = 1.05;
const STRIPE: f32 = 0.7;
/// The height of a line, in the size of its letters.
const LINE: f32 = 1.25;

/// Draws what lies over the pictures, as approved with `docs/mockups/operator-ui-v4.html`.
pub struct Painter {
    /// Barlow SemiBold, for the names.
    text: FontRef<'static>,
    /// Barlow Condensed Bold, for the tags.
    tags: FontRef<'static>,
}

impl Default for Painter {
    fn default() -> Self {
        let font = |bytes: &'static [u8]| {
            FontRef::from_index(bytes, 0).expect("a font of the program itself")
        };
        Self {
            text: font(include_bytes!("../fonts/Barlow-SemiBold.ttf")),
            tags: font(include_bytes!("../fonts/BarlowCondensed-Bold.ttf")),
        }
    }
}

impl Painter {
    /// The layer over a view of this size: red, green, blue and how much it covers, row by row. The colours
    /// are already multiplied by how much they cover.
    pub fn paint(&self, width: u32, height: u32, faces: &[Face]) -> Vec<u8> {
        let mut canvas = Canvas::new(width, height);
        let unit = width as f32 / 100.0;
        for face in faces {
            self.face(&mut canvas, unit, face);
        }
        canvas.into_pixels()
    }

    fn face(&self, canvas: &mut Canvas, unit: f32, face: &Face) {
        let spot = Rect {
            x: face.spot.x,
            y: face.spot.y,
            width: face.spot.width,
            height: face.spot.height,
        };
        match face.fill {
            Fill::Picture => {}
            Fill::Free => canvas.fill(spot, FREE),
            Fill::Missing => {
                let stripe = pixels(STRIPE * unit);
                canvas.fill_with(spot, |x, y| {
                    STRIPES[((x - spot.x + y - spot.y) / stripe % 2) as usize]
                });
                let pen = Pen {
                    font: self.text,
                    size: NAME * unit,
                };
                let text = pen.fit("bez obrazu", spot.width as f32);
                let left = spot.x as f32 + (spot.width as f32 - pen.width(&text)) / 2.0;
                canvas.write(&pen, left, spot, &text, WARNING);
            }
        }
        match &face.caption {
            None => {}
            Some(Caption::Tag(text)) => self.tag(canvas, unit, spot, text, face.mark),
            Some(Caption::Name(text)) => self.name(canvas, unit, spot, text, LIGHT),
            Some(Caption::Lost(text)) => self.name(canvas, unit, spot, text, WARNING),
        }
        let tagged = matches!(face.caption, Some(Caption::Tag(_)));
        let (thickness, colour) = match face.mark {
            None => (THIN, EDGE),
            Some(mark) => (if tagged { THIN } else { THICK }, colour(mark)),
        };
        canvas.frame(spot, pixels(thickness * unit), colour);
    }

    /// In the top left corner, on the colour of the frame.
    fn tag(&self, canvas: &mut Canvas, unit: f32, spot: Rect, text: &str, mark: Option<Mark>) {
        let size = TAG * unit;
        let pen = Pen {
            font: self.tags,
            size,
        };
        let padding = 0.6 * size;
        let text = pen.fit(text, between(spot.width, padding));
        let height = size * (LINE + 0.3);
        let under = Rect {
            width: pixels(pen.width(&text) + 2.0 * padding).min(spot.width),
            height: pixels(height).min(spot.height),
            ..spot
        };
        canvas.fill(under, mark.map_or(LIGHT, colour));
        let letters = if mark == Some(Mark::Program) {
            [255; 4]
        } else {
            DARK
        };
        canvas.write(&pen, spot.x as f32 + padding, under, &text, letters);
    }

    /// In the middle of the lower edge.
    fn name(&self, canvas: &mut Canvas, unit: f32, spot: Rect, text: &str, colour: Colour) {
        let size = NAME * unit;
        let pen = Pen {
            font: self.text,
            size,
        };
        let padding = 0.5 * size;
        // The frame stays free.
        let text = pen.fit(text, between(spot.width, padding + THICK * unit));
        if text.is_empty() {
            return;
        }
        let width = pixels(pen.width(&text) + 2.0 * padding).min(spot.width);
        let height = pixels(LINE * size).min(spot.height);
        let above_edge = pixels(0.05 * spot.height as f32).min(spot.height - height);
        let under = Rect {
            x: spot.x + (spot.width - width) / 2,
            y: spot.y + spot.height - height - above_edge,
            width,
            height,
        };
        canvas.fill(under, SHADE);
        canvas.write(&pen, under.x as f32 + padding, under, &text, colour);
    }
}

fn colour(mark: Mark) -> Colour {
    match mark {
        Mark::Preview => PREVIEW,
        Mark::Program => PROGRAM,
    }
}

/// What is left of a width between two margins.
fn between(width: u32, margin: f32) -> f32 {
    width as f32 - 2.0 * margin
}

/// A length in whole pixels, at least one.
fn pixels(length: f32) -> u32 {
    (length.round() as u32).max(1)
}
