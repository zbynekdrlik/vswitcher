//! What the page says while nothing comes from vswitcher. The server of the page answers also then, as long as the
//! network is there.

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
