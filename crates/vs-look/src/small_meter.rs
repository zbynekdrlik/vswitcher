use vs_level::Hearing;

use crate::colour::{DARK, VEIL, WARNING};
use crate::meter::{LEAST_UNIT, bar_of, in_the_middle};
use crate::painter::{THICK, pixels};
use crate::{Canvas, Plate, Rect, Spot};

/// Lengths in hundredths of the width of the view, like those of the big meter.
pub(crate) const WIDTH: f32 = 2.0 * PADDING + 2.0 * BAR + GAP;
const PADDING: f32 = 0.2;
const BAR: f32 = 0.5;
const GAP: f32 = 0.15;
const HELD: f32 = 0.12;
/// A field smaller than this has no room for it.
const LEAST_FIELD: (f32, f32) = (4.0 * WIDTH, 5.0);
/// The most and the least that a letter can be, and its line in its own size.
const LETTER: (f32, f32) = (0.95, 0.5);
const LINE: f32 = 1.1;
/// Letter under letter, because the strip is narrow.
const WITHOUT: &str = "BEZ ZVUKU";

/// The meter in the picture of the stream, which is a small one. It has no scale and no number: nobody could read
/// them there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmallMeter(pub Hearing);

impl SmallMeter {
    /// Paints it for a field of a view that is so wide, at its right edge inside the frame.
    pub fn paint(&self, view_width: u32, field: &Spot) -> Option<Plate> {
        let unit = view_width as f32 / 100.0;
        let (least_width, least_height) = LEAST_FIELD;
        if unit < LEAST_UNIT
            || (field.width as f32) < least_width * unit
            || (field.height as f32) < least_height * unit
        {
            return None;
        }
        let [frame, padding, bar, gap, held] =
            [THICK, PADDING, BAR, GAP, HELD].map(|length| pixels(length * unit));
        let whole = Rect {
            x: 0,
            y: 0,
            width: 2 * padding + 2 * bar + gap,
            height: field.height - 2 * frame,
        };
        let mut canvas = Canvas::new(whole.width, whole.height);
        match self.0 {
            Hearing::Level(channels) => {
                canvas.fill(whole, VEIL);
                for (n, channel) in (0..).zip(channels) {
                    let rect = Rect {
                        x: padding + n * (bar + gap),
                        y: padding,
                        width: bar,
                        height: whole.height - 2 * padding,
                    };
                    bar_of(&mut canvas, rect, held, Some(channel));
                }
            }
            Hearing::Nothing => {
                canvas.fill(whole, WARNING);
                without(&mut canvas, unit, whole);
            }
        }
        Some(Plate {
            x: field.x + field.width - frame - whole.width,
            y: field.y + frame,
            width: whole.width,
            height: whole.height,
            pixels: canvas.into_pixels(),
        })
    }
}

/// Says that there is no sound, when there is room for the letters.
fn without(canvas: &mut Canvas, unit: f32, whole: Rect) {
    let lines = WITHOUT.chars().count() as u32;
    let (most, least) = LETTER;
    let size = (whole.height as f32 / lines as f32 / LINE).min(most * unit);
    if size < least * unit {
        return;
    }
    let height = pixels(size * LINE).min(whole.height / lines);
    let top = (whole.height - lines * height) / 2;
    for (n, letter) in (0..).zip(WITHOUT.chars()) {
        let line = Rect {
            y: top + n * height,
            height,
            ..whole
        };
        in_the_middle(canvas, size, line, &letter.to_string(), DARK);
    }
}
