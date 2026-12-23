//! What the page says while nothing comes from vswitcher. The server of the page answers also then, as long as the
//! network is there.

use serde::Deserialize;

/// What the server says of itself. The version alone is enough: with it an old page loads itself again, also when a
/// newer server says the rest in another way.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Server {
    /// The page came with it. The engine can have another one.
    pub version: String,
    #[serde(rename = "box", default)]
    pub box_name: String,
    #[serde(default)]
    state: OnOff,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum OnOff {
    Off,
    #[default]
    #[serde(other)]
    On,
}

impl Server {
    /// Whether vswitcher was switched off. Another program cuts then.
    pub fn is_off(&self) -> bool {
        self.state == OnOff::Off
    }
}

/// Before anything came.
pub fn waiting(is_off: bool) -> &'static str {
    match is_off {
        true => "vswitcher je vypnutý. Keď sa zapne, ovládanie sa tu ukáže samo.",
        false => "Pripájam sa k vswitcheru…",
    }
}

/// Over the last state that came.
pub fn lost(is_off: bool) -> &'static str {
    match is_off {
        true => "vswitcher je vypnutý",
        false => "Bez spojenia s vswitcherom",
    }
}
