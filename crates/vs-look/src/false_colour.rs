//! False colour: a colour for each brightness of a picture, so that the exposure can be read. The bounds and the
//! colours are those of `docs/mockups/shading-view-v3.html`.

use vs_api::{FalseColor, Lut};

/// The colour of each level of the brightness as cameras send it, where black is 16 and white is 235.
pub type Scale = [[u8; 3]; 256];

/// The types that have a scale.
pub const FALSE_COLOURS: [FalseColor; 3] =
    [FalseColor::RedVideo, FalseColor::Arri, FalseColor::Spectrum];

/// From this brightness on, in thousandths, until the next band. Without a colour it is grey.
type Band = (u32, Option<[u8; 3]>);

const PURPLE: Option<[u8; 3]> = Some([0x7a, 0x2f, 0xb5]);
const BLUE: Option<[u8; 3]> = Some([0x24, 0x56, 0xd9]);
const TEAL: Option<[u8; 3]> = Some([0x1f, 0xa7, 0xa7]);
const GREEN: Option<[u8; 3]> = Some([0x2f, 0xae, 0x4e]);
const PINK: Option<[u8; 3]> = Some([0xf0, 0x8f, 0xb4]);
const STRAW: Option<[u8; 3]> = Some([0xef, 0xe3, 0xa0]);
const YELLOW: Option<[u8; 3]> = Some([0xf2, 0xd9, 0x1f]);
const ORANGE: Option<[u8; 3]> = Some([0xf2, 0x8c, 0x1f]);
const RED: Option<[u8; 3]> = Some([0xe8, 0x26, 0x1c]);

const RED_VIDEO: [Band; 13] = [
    (0, PURPLE),
    (50, BLUE),
    (60, None),
    (100, TEAL),
    (130, None),
    (410, GREEN),
    (490, None),
    (610, PINK),
    (710, None),
    (920, STRAW),
    (940, YELLOW),
    (960, ORANGE),
    (990, RED),
];
const ARRI: [Band; 9] = [
    (0, PURPLE),
    (25, BLUE),
    (40, None),
    (380, GREEN),
    (420, None),
    (520, PINK),
    (560, None),
    (970, YELLOW),
    (990, RED),
];

/// The colours of the legend of a scale without bands.
const SAMPLES: u32 = 10;

/// The scale of a type. `None` for a picture as it is and for a LUT, which has a colour for each colour.
pub fn scale(of: &FalseColor) -> Option<Scale> {
    let colour: fn(u32) -> [u8; 3] = match of {
        FalseColor::RedVideo => |light| banded(&RED_VIDEO, light),
        FalseColor::Arri => |light| banded(&ARRI, light),
        FalseColor::Spectrum => spectrum,
        FalseColor::Off | FalseColor::Lut(_) | FalseColor::Unknown => return None,
    };
    Some(std::array::from_fn(|level| colour(light(level as u32))))
}

/// Its colours, from the darkest.
pub fn legend(of: &FalseColor) -> Vec<[u8; 3]> {
    let bands: &[Band] = match of {
        FalseColor::RedVideo => &RED_VIDEO,
        FalseColor::Arri => &ARRI,
        FalseColor::Spectrum => {
            let middle = |n| (2 * n + 1) * 1000 / (2 * SAMPLES);
            return (0..SAMPLES).map(|n| spectrum(middle(n))).collect();
        }
        FalseColor::Off | FalseColor::Lut(_) | FalseColor::Unknown => &[],
    };
    bands.iter().filter_map(|(_, colour)| *colour).collect()
}

/// What a big field says of it, with the name that people know it by.
pub fn name(of: &FalseColor, luts: &[Lut]) -> Option<String> {
    let name = match of {
        FalseColor::RedVideo => "RED Video",
        FalseColor::Arri => "ARRI",
        FalseColor::Spectrum => "Spektrum",
        FalseColor::Lut(id) => {
            let lut = luts.iter().find(|lut| lut.id == *id);
            return Some(format!("LUT {}", lut.map_or(id, |lut| &lut.name)));
        }
        FalseColor::Off | FalseColor::Unknown => return None,
    };
    Some(format!("FC {name}"))
}

/// What a small one has room for.
pub fn mark(of: &FalseColor) -> Option<&'static str> {
    match of {
        FalseColor::Off => None,
        FalseColor::Lut(_) => Some("LUT"),
        _ => Some("FC"),
    }
}

/// A level in thousandths of the way from black to white.
fn light(level: u32) -> u32 {
    (level.clamp(16, 235) - 16) * 1000 / 219
}

fn banded(bands: &[Band], light: u32) -> [u8; 3] {
    let band = bands.iter().rev().find(|(from, _)| *from <= light);
    let colour = band.and_then(|(_, colour)| *colour);
    colour.unwrap_or([((light * 255 + 500) / 1000) as u8; 3])
}

/// From purple over blue, green and yellow to red. The dark end is darker, so that it reads as dark.
fn spectrum(light: u32) -> [u8; 3] {
    let light = light as f32 / 1000.0;
    let value = (0.35 + 2.4 * light).min(0.95);
    let hue = 280.0 * (1.0 - light);
    // How far each colour is from the full one, from the usual formula for hue, saturation and value.
    let part = |turn: f32| {
        let at = (turn + hue / 60.0) % 6.0;
        let away = at.min(4.0 - at).clamp(0.0, 1.0);
        (value * (1.0 - 0.9 * away) * 255.0).round() as u8
    };
    [part(5.0), part(3.0), part(1.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_legend_of_the_spectrum_has_the_middle_of_each_tenth() {
        let scale = scale(&FalseColor::Spectrum).unwrap();
        let legend = legend(&FalseColor::Spectrum);
        assert_eq!(legend.len(), 10);
        for (tenth, colour) in legend.iter().enumerate() {
            let middle = scale[16 + (tenth * 219 + 110) / 10];
            let far = colour.iter().zip(middle).map(|(a, b)| a.abs_diff(b)).max();
            assert!(far < Some(6), "{tenth}: {colour:?} {middle:?}");
        }
    }
}
