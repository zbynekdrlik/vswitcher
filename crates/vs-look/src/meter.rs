use vs_api::{ChannelLevel, Level, Signal, State};

use crate::colour::{DARK, LIGHT, MUTED, PREVIEW, PROGRAM, VEIL, WARNING};
use crate::painter::{THICK, THIN, pixels};
use crate::{Canvas, Colour, Pen, Rect, Spot};

/// Lengths in hundredths of the width of the view, like those of the names and the frames.
pub(crate) const WIDTH: f32 = 3.4;
const MOST_HEIGHT: f32 = 30.0;
/// In pixels. In a smaller view nobody could read it.
pub(crate) const LEAST_UNIT: f32 = 3.0;
/// A field smaller than this has no room for a meter.
const LEAST_FIELD: (f32, f32) = (4.0 * WIDTH, 10.0);
const PADDING: f32 = 0.3;
const BAR: f32 = 0.75;
const GAP: f32 = 0.18;
const HELD: f32 = 0.12;
/// The sizes of the letters: of the scale, of the loudness and of its unit.
const SCALE: f32 = 0.85;
/// Half of the height of a line of the scale.
const HALF: f32 = 0.5;
const NUMBER: f32 = 1.45;
const UNIT: f32 = 0.95;
const WARNED: f32 = 1.2;
const LINE: f32 = 1.2;

const YELLOW: Colour = [0xf2, 0xd9, 0x1f, 255];
/// Above these a bar is yellow, and red.
const LOUD_DB: f64 = -18.0;
const TOO_LOUD_DB: f64 = -3.0;
/// So many times darker is a bar above its level.
const DIM: u8 = 5;

/// The meter of the sound in the field of the program.
#[derive(Clone, Debug, PartialEq)]
pub enum Meter {
    Level(Level),
    /// No sound comes.
    Lost,
}

/// Empty bars and no number.
const UNKNOWN: Level = Level {
    channels: [ChannelLevel {
        peak_db: ChannelLevel::BOTTOM_DB,
        held_db: ChannelLevel::BOTTOM_DB,
    }; 2],
    lufs: None,
};

/// A small picture somewhere in a view. Its colours are multiplied by how much they cover.
#[derive(Clone, Debug, PartialEq)]
pub struct Plate {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Meter {
    /// `level` is the newest one, when it is not old. There is no meter when this vswitcher is set to take no sound.
    pub fn of(state: &State, level: Option<&Level>) -> Option<Self> {
        match (state.sound.signal, level) {
            // The sound can come without its level: while the server starts anew, or from an older recorder.
            (Signal::Ok, level) => Some(Self::Level(level.copied().unwrap_or(UNKNOWN))),
            // The part that takes the sound is there and says so. Without it the sound is lost too.
            (Signal::Off, _) if state.recorder.disk.is_some() => None,
            _ => Some(Self::Lost),
        }
    }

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
        // As thick as the painter makes it with a tag and without one.
        let frame = pixels(if field.is_alone { THIN } else { THICK } * unit);
        let width = pixels(WIDTH * unit);
        let height = (field.height - 2 * frame).min(pixels(MOST_HEIGHT * unit));
        let mut canvas = Canvas::new(width, height);
        let whole = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        canvas.fill(whole, VEIL);
        self.draw(&mut canvas, unit, whole);
        Some(Plate {
            x: field.x + field.width - frame - width,
            y: field.y + field.height - frame - height,
            width,
            height,
            pixels: canvas.into_pixels(),
        })
    }

    fn draw(&self, canvas: &mut Canvas, unit: f32, whole: Rect) {
        let padding = pixels(PADDING * unit);
        let [number, below] = [NUMBER, UNIT].map(|size| pixels(size * LINE * unit));
        let foot = Rect {
            y: whole.height - number - below - padding,
            height: number + below + padding,
            ..whole
        };
        let upper = Rect {
            height: number,
            ..foot
        };
        let lower = Rect {
            y: foot.y + number,
            height: below,
            ..foot
        };
        let channels = match self {
            Self::Level(level) => {
                in_the_middle(canvas, NUMBER * unit, upper, &loudness(level.lufs), LIGHT);
                in_the_middle(canvas, UNIT * unit, lower, "LUFS", MUTED);
                level.channels.map(Some)
            }
            Self::Lost => {
                canvas.fill(foot, WARNING);
                let half = foot.height / 2;
                for (y, text) in [(foot.y, "BEZ"), (foot.y + half, "ZVUKU")] {
                    let line = Rect {
                        y,
                        height: half,
                        ..foot
                    };
                    in_the_middle(canvas, WARNED * unit, line, text, DARK);
                }
                [None; 2]
            }
        };

        // Half of the highest number of the scale stands above the bars, and half of the lowest one under them.
        let half = pixels(HALF * unit);
        let top = padding + half;
        let long = (foot.y - half - padding).saturating_sub(top).max(1);
        let [bar, gap] = [BAR, GAP].map(|length| pixels(length * unit));
        for (n, channel) in (0..).zip(channels) {
            let rect = Rect {
                x: whole.width - padding - (2 - n) * bar - (1 - n) * gap,
                y: top,
                width: bar,
                height: long,
            };
            bar_of(canvas, rect, pixels(HELD * unit), channel);
        }
        let pen = Pen::tag(SCALE * unit);
        let right = (whole.width - padding - 2 * bar - 2 * gap) as f32;
        for db in (0..=60).step_by(10) {
            let row = Rect {
                y: top + long * db / 60 - half,
                height: 2 * half,
                ..whole
            };
            let text = db.to_string();
            canvas.write(&pen, right - pen.width(&text), row, &text, MUTED);
        }
    }
}

/// One channel, from the loudest value at its top to the lowest one. Without a channel it is dark.
pub(crate) fn bar_of(
    canvas: &mut Canvas,
    rect: Rect,
    thickness: u32,
    channel: Option<ChannelLevel>,
) {
    let db_of = |row: f64| ChannelLevel::BOTTOM_DB * row / f64::from(rect.height);
    let (lit, held) = match channel {
        None => (f64::NEG_INFINITY, None),
        Some(ChannelLevel { peak_db, held_db }) => {
            let row = held_db / ChannelLevel::BOTTOM_DB * f64::from(rect.height);
            // As a whole number it is never above the bar.
            (peak_db, Some(row as u32))
        }
    };
    canvas.fill_with(rect, |_, y| {
        let row = y - rect.y;
        let db = db_of(f64::from(row) + 0.5);
        let is_held = held.is_some_and(|held| (held..held + thickness).contains(&row));
        let colour = zone(db);
        if is_held || db <= lit {
            colour
        } else {
            dim(colour)
        }
    });
}

fn zone(db: f64) -> Colour {
    if db > TOO_LOUD_DB {
        PROGRAM
    } else if db > LOUD_DB {
        YELLOW
    } else {
        PREVIEW
    }
}

fn dim([red, green, blue, covers]: Colour) -> Colour {
    [red / DIM, green / DIM, blue / DIM, covers]
}

/// As it is written in Slovak, with one place after the comma.
fn loudness(lufs: Option<f64>) -> String {
    let Some(lufs) = lufs else {
        return "–".into();
    };
    let tenths = (lufs * 10.0).round() as i32;
    let sign = if tenths < 0 { "−" } else { "" };
    let tenths = tenths.abs();
    format!("{sign}{},{}", tenths / 10, tenths % 10)
}

pub(crate) fn in_the_middle(
    canvas: &mut Canvas,
    size: f32,
    inside: Rect,
    text: &str,
    colour: Colour,
) {
    let pen = Pen::tag(size);
    let left = (inside.width as f32 - pen.width(text)) / 2.0;
    canvas.write(&pen, inside.x as f32 + left, inside, text, colour);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loudness_is_written_as_in_slovak() {
        for (lufs, text) in [
            (Some(-18.34), "−18,3"),
            (Some(-9.96), "−10,0"),
            (Some(-0.5), "−0,5"),
            (Some(-0.04), "0,0"),
            (Some(1.25), "1,3"),
            (None, "–"),
        ] {
            assert_eq!(loudness(lufs), text);
        }
    }

    #[test]
    fn a_bar_is_yellow_and_red_where_it_is_too_loud() {
        let colours = [-60.0, -18.0, -17.9, -3.0, -2.9, 0.0].map(zone);
        assert_eq!(
            colours,
            [PREVIEW, PREVIEW, YELLOW, YELLOW, PROGRAM, PROGRAM]
        );
    }

    /// Rows of a bar from the top, 60 for 60 dB: whether it is lit.
    fn lit(peak_db: f64, held_db: f64) -> Vec<usize> {
        let mut canvas = Canvas::new(5, 64);
        let rect = Rect {
            x: 1,
            y: 2,
            width: 3,
            height: 60,
        };
        bar_of(
            &mut canvas,
            rect,
            2,
            Some(ChannelLevel { peak_db, held_db }),
        );
        let pixels = canvas.into_pixels();
        let at = |x: usize, y: usize| <Colour>::try_from(&pixels[(y * 5 + x) * 4..][..4]).unwrap();
        for y in 0..64 {
            let is_bar = (2..62).contains(&y);
            let covers = [0, 1, 3, 4].map(|x| at(x, y)[3] == 255);
            assert_eq!(covers, [false, is_bar, is_bar, false], "{y}");
        }
        let is_lit = |row: &usize| {
            let colour = zone(-(*row as f64) - 0.5);
            let seen = at(2, row + 2);
            assert!([colour, dim(colour)].contains(&seen), "{row}: {seen:?}");
            seen == colour
        };
        (0..60).filter(is_lit).collect()
    }

    #[test]
    fn a_bar_is_as_high_as_the_level_with_a_line_at_the_highest_peak() {
        let whole: Vec<_> = (0..60).collect();
        assert_eq!(lit(0.0, 0.0), whole);
        assert!(lit(-60.0, -60.0).is_empty());
        assert_eq!(lit(-60.0, -58.0), [58, 59]);
        assert_eq!(lit(-50.0, -20.0), [&[20, 21], &whole[50..]].concat());
        assert_eq!(lit(-57.0, -57.0), [57, 58, 59]);
        // Louder than the scale.
        assert_eq!(lit(-55.0, 2.0), [&[0, 1], &whole[55..]].concat());
    }

    #[test]
    fn a_dark_bar_is_seen() {
        assert_eq!(dim([200, 100, 50, 255]), [40, 20, 10, 255]);
    }
}
