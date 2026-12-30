use vs_api::{Live, SourceId, ViewId};

use crate::colour::{
    DARK, EDGE, FREE, LIGHT, OFF, PREVIEW, PROGRAM, SHADE, STRIPES, VEIL, WARNING, WHITE,
};
use crate::false_colour::legend;
use crate::{Canvas, Caption, Colour, Face, Fill, Mark, Pen, Rect, meter};

/// Lengths in hundredths of the width of the view, so that a view of another size looks the same.
pub const THIN: f32 = 0.18;
pub const THICK: f32 = 0.3;
const TAG: f32 = 1.15;
const NAME: f32 = 1.05;
/// The tag of the stream, whose field is a small one over the program.
const STREAM: f32 = 0.9;
/// The letters for the cameramen, who look at a small monitor, are so many times bigger.
const FOR_CREW: f32 = 2.1;
const STRIPE: f32 = 0.7;
/// The height of a line, in the size of its letters.
const LINE: f32 = 1.25;
/// A colour in the legend of false colour, and how far the legend is from the corner.
const SAMPLE: (f32, f32) = (1.5, 0.9);
const ASIDE: f32 = 1.0;

/// The lengths in a view, in pixels.
#[derive(Clone, Copy)]
struct Units {
    /// A hundredth of its width.
    line: f32,
    /// The same for letters.
    letter: f32,
}

/// The layer over a view of this size, as approved with `docs/mockups/operator-ui-v4.html` and
/// `docs/mockups/shading-view-v3.html`: red, green, blue and how much it covers, row by row. The colours are
/// already multiplied by how much they cover.
pub fn paint(view: ViewId, width: u32, height: u32, faces: &[Face]) -> Vec<u8> {
    let mut canvas = Canvas::new(width, height);
    let line = width as f32 / 100.0;
    let times = if view == ViewId::Crew { FOR_CREW } else { 1.0 };
    let letter = line * times;
    let is_bare = view == ViewId::ShadingBig;
    for each in faces {
        let source = each.spot.source.as_ref();
        let has_meter = view == ViewId::Multiview
            && source.is_some_and(|source| source.as_str() == SourceId::PROGRAM);
        // The meter of the sound is at the right edge.
        let room = if has_meter {
            pixels(meter::WIDTH * line)
        } else {
            0
        };
        face(&mut canvas, Units { line, letter }, each, room, is_bare);
    }
    canvas.into_pixels()
}

/// `room` is what its meter takes, and `is_bare` says that it has no frame.
fn face(canvas: &mut Canvas, unit: Units, face: &Face, room: u32, is_bare: bool) {
    let spot = Rect {
        x: face.spot.x,
        y: face.spot.y,
        width: face.spot.width,
        height: face.spot.height,
    };
    match face.fill {
        Fill::Picture => {}
        Fill::Free | Fill::Unseen => canvas.fill(spot, FREE),
        Fill::Missing => {
            let stripe = pixels(STRIPE * unit.line);
            canvas.fill_with(spot, |x, y| {
                STRIPES[((x - spot.x + y - spot.y) / stripe % 2) as usize]
            });
            let pen = Pen::text(NAME * unit.letter);
            let text = pen.fit("bez obrazu", spot.width as f32);
            let left = spot.x as f32 + (spot.width as f32 - pen.width(&text)) / 2.0;
            canvas.write(&pen, left, spot, &text, WARNING);
        }
    }
    let (thickness, colour) = match (&face.caption, face.mark) {
        // Red is there only for live, also when the stream itself is in program.
        (Some(Caption::Stream(live, _)), _) => (THICK, of_stream(*live).0),
        (_, None) => (THIN, EDGE),
        (Some(Caption::Tag(_)), Some(mark)) => (THIN, of(mark).0),
        (_, Some(mark)) => (THICK, of(mark).0),
    };
    if !is_bare {
        canvas.frame(spot, pixels(thickness * unit.line), colour);
    }
    match &face.caption {
        None => {}
        Some(Caption::Tag(text)) => {
            let look = face.mark.map_or((VEIL, LIGHT), of);
            tag(canvas, spot, text, TAG * unit.letter, look);
            if face.fill == Fill::Picture {
                let left = Rect {
                    width: spot.width.saturating_sub(room),
                    ..spot
                };
                colours(canvas, unit, left, &legend(&face.spot.false_color));
            }
        }
        Some(Caption::Name(text)) => name(canvas, unit, spot, text, LIGHT),
        Some(Caption::Lost(text)) => name(canvas, unit, spot, text, WARNING),
        Some(Caption::Stream(live, text)) => {
            tag(canvas, spot, text, STREAM * unit.letter, of_stream(*live));
        }
    }
}

/// The colour of a frame, and of the letters in a tag on it.
fn of(mark: Mark) -> (Colour, Colour) {
    match mark {
        Mark::Preview => (PREVIEW, DARK),
        Mark::Program => (PROGRAM, WHITE),
    }
}

/// The same for the picture that goes out to the people.
fn of_stream(live: Live) -> (Colour, Colour) {
    match live {
        Live::Yes => (PROGRAM, WHITE),
        Live::No => (OFF, WHITE),
        Live::Unknown => (WARNING, DARK),
    }
}

/// In the top left corner, mostly on the colour of the frame. `size` is the one of its letters.
fn tag(
    canvas: &mut Canvas,
    spot: Rect,
    text: &str,
    size: f32,
    (ground, letters): (Colour, Colour),
) {
    let pen = Pen::tag(size);
    let padding = 0.6 * size;
    let text = pen.fit(text, between(spot.width, padding));
    let height = size * (LINE + 0.3);
    let under = Rect {
        width: pixels(pen.width(&text) + 2.0 * padding).min(spot.width),
        height: pixels(height).min(spot.height),
        ..spot
    };
    canvas.fill(under, ground);
    canvas.write(&pen, spot.x as f32 + padding, under, &text, letters);
}

/// The legend of false colour, in the lower right corner.
fn colours(canvas: &mut Canvas, unit: Units, spot: Rect, legend: &[[u8; 3]]) {
    let (width, height) = (pixels(SAMPLE.0 * unit.line), pixels(SAMPLE.1 * unit.line));
    let aside = pixels(ASIDE * unit.line);
    let count = legend.len() as u32;
    if width * count + 2 * aside > spot.width || height + 2 * aside > spot.height {
        return;
    }
    let left = spot.x + spot.width - aside - width * count;
    for (n, [red, green, blue]) in legend.iter().enumerate() {
        let sample = Rect {
            x: left + width * n as u32,
            y: spot.y + spot.height - aside - height,
            width,
            height,
        };
        canvas.fill(sample, [*red, *green, *blue, 255]);
    }
}

/// In the middle of the lower edge.
fn name(canvas: &mut Canvas, unit: Units, spot: Rect, text: &str, colour: Colour) {
    let size = NAME * unit.letter;
    let pen = Pen::text(size);
    let padding = 0.5 * size;
    // The frame stays free.
    let text = pen.fit(text, between(spot.width, padding + THICK * unit.line));
    if text.is_empty() {
        return;
    }
    let width = pixels(pen.width(&text) + 2.0 * padding).min(spot.width);
    let height = pixels(LINE * size).min(spot.height);
    let above_edge = pixels((0.05 * spot.height as f32).max(THICK * unit.line));
    let above_edge = above_edge.min(spot.height - height);
    let under = Rect {
        x: spot.x + (spot.width - width) / 2,
        y: spot.y + spot.height - height - above_edge,
        width,
        height,
    };
    canvas.fill(under, SHADE);
    canvas.write(&pen, under.x as f32 + padding, under, &text, colour);
}

/// What is left of a width between two margins.
fn between(width: u32, margin: f32) -> f32 {
    width as f32 - 2.0 * margin
}

/// A length in whole pixels, at least one.
pub fn pixels(length: f32) -> u32 {
    (length.round() as u32).max(1)
}
