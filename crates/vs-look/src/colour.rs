//! The colours of everything vswitcher draws itself, as approved with `docs/mockups/operator-ui-v4.html`.

use crate::Colour;

pub const PROGRAM: Colour = [0xff, 0x3b, 0x30, 255];
pub const PREVIEW: Colour = [0x36, 0xd6, 0x7a, 255];
pub const WARNING: Colour = [0xf5, 0xa6, 0x23, 255];
/// The frame of something that is off, and under its words.
pub const OFF: Colour = [0x5a, 0x5a, 0x6e, 255];
pub const EDGE: Colour = [0, 0, 0, 255];
pub const FREE: Colour = [0x05, 0x05, 0x08, 255];
pub const STRIPES: [Colour; 2] = [[0x15, 0x15, 0x1f, 255], [0x10, 0x10, 0x18, 255]];
pub const LIGHT: Colour = [0xea, 0xea, 0xf0, 255];
pub const DARK: Colour = [0x07, 0x07, 0x0c, 255];
/// Under a name, so that it can be read on any picture.
pub const SHADE: Colour = [0, 0, 0, 0x99];
/// Under a tag that says nothing of the program or the preview.
pub const VEIL: Colour = [0x07, 0x07, 0x0c, 0xcc];
pub const WHITE: Colour = [255; 4];
/// The control bar, what lies on it, and a button.
pub const BAR: Colour = [0x11, 0x11, 0x1b, 255];
pub const PANEL: Colour = [0x1a, 0x1a, 0x28, 255];
pub const BUTTON: Colour = [0x20, 0x20, 0x3a, 255];
/// Something that is on.
pub const ACCENT: Colour = [0x4e, 0xcd, 0xc4, 255];
/// Text that is less important.
pub const MUTED: Colour = [0xa6, 0xa6, 0xbf, 255];
