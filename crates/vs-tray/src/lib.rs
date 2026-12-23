//! What the icon of vswitcher in the bar of the strih says and opens. `main.rs` only draws it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use ureq::Agent;

/// How long an answer of the server is waited for. It says after half of it that the engine does not answer.
const PATIENCE: Duration = Duration::from_secs(2);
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

/// Where the server is, as `host:port`.
pub fn ask(server: &str) -> Result<Status, ureq::Error> {
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(PATIENCE))
        .build()
        .into();
    let mut answer = agent.get(format!("http://{server}/api/status")).call()?;
    answer.body_mut().read_json()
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

/// The icon as red, green, blue and alpha of each pixel: preview and program, as in the icon of the page, and a
/// point over them.
pub fn icon(point: Option<[u8; 3]>) -> Vec<u8> {
    const PREVIEW: [u8; 3] = [0x36, 0xd6, 0x7a];
    const PROGRAM: [u8; 3] = [0xff, 0x3b, 0x30];
    const BUTTONS: [u8; 3] = [0x4e, 0xcd, 0xc4];
    let pixel = |x: u32, y: u32| {
        let is_in =
            |left, top, right, bottom| (left..right).contains(&x) && (top..bottom).contains(&y);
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
    };
    let all = (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y)));
    all.flat_map(|(x, y)| match pixel(x, y) {
        Some([red, green, blue]) => [red, green, blue, 0xff],
        None => [0; 4],
    })
    .collect()
}

/// The program that opens an address, and what is written before the address. `path` is the one of this program.
/// On a strih it is the Firefox from a snap, whose folder is not always there.
pub fn browser(
    path: &OsStr,
    is_there: impl Fn(&Path) -> bool,
) -> (PathBuf, &'static [&'static str]) {
    let folders = std::env::split_paths(path).chain(["/snap/bin".into()]);
    let mut firefox = folders.map(|folder| folder.join("firefox"));
    match firefox.find(|program| is_there(program)) {
        Some(firefox) => (firefox, &["--new-window"]),
        None => ("xdg-open".into(), &[]),
    }
}
