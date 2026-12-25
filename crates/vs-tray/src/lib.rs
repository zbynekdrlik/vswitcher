//! What the icon of vswitcher in the bar of the strih says, and its picture. The icon itself is `wstack-tray`.

use serde::Deserialize;
use wstack_tray::Picture;

/// The width and the height of the icon, in pixels.
pub const SIZE: u32 = 32;

/// What the server says about vswitcher at `/api/status`, as far as the icon needs it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Status {
    pub version: String,
    pub state: State,
    pub health: Health,
    pub problems: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Ok,
    Warn,
    Bad,
}

/// How vswitcher is. `None` when it does not answer.
pub type Seen = Option<Status>;

/// One line for the menu.
pub fn words(seen: &Seen) -> String {
    let Some(status) = seen else {
        return "vswitcher neodpovedá".into();
    };
    match (status.state, status.problems.as_slice()) {
        (State::Off, _) => "vswitcher je vypnutý".into(),
        (State::On, []) => format!("vswitcher {} beží", status.version),
        (State::On, [only]) => format!("vswitcher: {only}"),
        (State::On, [first, others @ ..]) => {
            format!("vswitcher: {first} (a ešte {})", others.len())
        }
    }
}

/// The colour of the point in the icon, and none when all is well.
pub fn colour(seen: &Seen) -> Option<[u8; 3]> {
    const GREY: [u8; 3] = [0x9a, 0x9a, 0xb0];
    const ORANGE: [u8; 3] = [0xff, 0xa7, 0x26];
    const RED: [u8; 3] = [0xff, 0x3b, 0x30];
    match seen {
        None => Some(RED),
        Some(status) if status.state == State::Off => Some(GREY),
        Some(status) => match status.health {
            Health::Ok => None,
            Health::Warn => Some(ORANGE),
            Health::Bad => Some(RED),
        },
    }
}

/// The picture of the icon: preview and program, as in the icon of the page, and a point over them.
pub fn picture(point: Option<[u8; 3]>) -> Picture {
    Picture::draw(SIZE, |x, y| pixel(point, x, y))
}

/// The colour of one pixel of the picture, and none where it is clear.
pub fn pixel(point: Option<[u8; 3]>, x: u32, y: u32) -> Option<[u8; 3]> {
    const PREVIEW: [u8; 3] = [0x36, 0xd6, 0x7a];
    const PROGRAM: [u8; 3] = [0xff, 0x3b, 0x30];
    const BUTTONS: [u8; 3] = [0x4e, 0xcd, 0xc4];
    let is_in = |left, top, right, bottom| (left..right).contains(&x) && (top..bottom).contains(&y);
    // From the middle of the point, in halves of a pixel.
    let far = (2 * x + 1).abs_diff(46).pow(2) + (2 * y + 1).abs_diff(46).pow(2);
    match point {
        Some(colour) if far <= 16 * 16 => Some(colour),
        // A gap, so that it is seen on every colour.
        Some(_) if far <= 20 * 20 => None,
        _ if is_in(2, 5, 15, 16) => Some(PREVIEW),
        _ if is_in(17, 5, 30, 16) => Some(PROGRAM),
        _ if is_in(2, 19, 30, 27) => Some(BUTTONS),
        _ => None,
    }
}
