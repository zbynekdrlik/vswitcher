//! When to look for the screen again.

use std::fs;
use std::path::Path;

/// Each attempt needs a new instance of Vulkan. While it is made, NVIDIA's driver lets nobody else in for some 50 ms:
/// not the pages, and not whoever needs memory of the card in the engine, with whom the program waits (#132). So there
/// are few attempts while nothing is connected.
pub(crate) struct Search {
    /// What was connected at the last look.
    connected: String,
}

impl Search {
    /// The first attempt is made at once.
    pub fn new(connected: String) -> Self {
        Self { connected }
    }

    /// Whether another attempt is due, at the next look after one that failed.
    pub fn is_due(&mut self, connected: String) -> bool {
        self.connected = connected;
        true
    }
}

/// What the kernel says about each connector of the cards, whatever the desktop has of them. It costs no call to the
/// driver.
pub(crate) fn connected(connectors: &Path) -> String {
    let mut all: Vec<_> = (fs::read_dir(connectors).into_iter().flatten().flatten())
        .filter_map(|connector| {
            let status = fs::read_to_string(connector.path().join("status")).ok()?;
            Some(format!("{} {status}", connector.file_name().display()))
        })
        .collect();
    all.sort_unstable();
    all.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many looks there are until each of the next attempts.
    fn looks(search: &mut Search, connected: &str, attempts: usize) -> Vec<usize> {
        let mut next = || (1..100).find(|_| search.is_due(connected.into()));
        (0..attempts).map(|_| next().unwrap()).collect()
    }

    #[test]
    fn a_screen_that_is_not_there_is_seldom_sought() {
        let mut search = Search::new("off".into());
        // It may be only on its way.
        assert_eq!(looks(&mut search, "off", 7), [1, 1, 1, 1, 15, 15, 15]);
    }

    #[test]
    fn a_change_at_the_connectors_is_followed_at_once() {
        let mut search = Search::new("off".into());
        looks(&mut search, "off", 5);
        assert!(!search.is_due("off".into()));
        // At first a screen may not say all that it can.
        assert_eq!(looks(&mut search, "on", 7), [1, 1, 1, 1, 1, 15, 15]);
        assert_eq!(looks(&mut search, "off", 1), [1]);
    }

    #[test]
    fn what_is_connected_is_read_from_the_kernel() {
        let folder = tempfile::tempdir().unwrap();
        let tell = |connector: &str, status: &str| {
            let of = folder.path().join(connector);
            fs::create_dir_all(&of).unwrap();
            fs::write(of.join("status"), status).unwrap();
        };
        tell("card1-HDMI-A-2", "disconnected\n");
        tell("card1-DP-1", "connected\n");
        fs::create_dir(folder.path().join("renderD128")).unwrap();
        let all = "card1-DP-1 connected\ncard1-HDMI-A-2 disconnected\n";
        assert_eq!(connected(folder.path()), all);
        tell("card1-HDMI-A-2", "connected\n");
        assert_ne!(connected(folder.path()), all);
        assert_eq!(connected(Path::new("/nowhere")), "");
    }
}
