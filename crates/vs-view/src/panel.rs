//! The panel that another card drives than the one that draws.

mod card;

use std::fs;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::bail;
use tracing::{info, warn};

use self::card::Card;
use crate::beam::{Beam, Blank, behind};

/// From the window to the memory that the panel of strih-snv is sent from (vswitcher#142).
const WAY: Duration = Duration::from_millis(6);

/// No picture is held back for longer, whatever the panel says: the next one comes after 33 ms.
const LONGEST: Duration = Duration::from_millis(25);

/// How often the panel is asked. In that time its clock and ours move apart by less than 0.1 ms, but its mode can change:
/// X begins with another one than the desktop sets a moment later.
const AGAIN: Duration = Duration::from_secs(5);

type Ask = Box<dyn FnMut() -> anyhow::Result<Blank> + Send>;

/// Holds each picture back until it reaches the panel in a blank.
pub(crate) struct Panel {
    /// As the kernel calls it.
    name: String,
    ask: Ask,
    asked: Option<Instant>,
    /// `None` while it is not known. Then pictures go at once.
    blank: Option<Blank>,
    beam: Beam,
}

impl Panel {
    /// `None` for a screen of the card that draws, which waits for its blanks by itself.
    pub(crate) fn behind(screen: &str) -> Option<Self> {
        let name = behind(screen)?;
        let (output, mut opened) = (name.clone(), None);
        let ask = move || {
            let card = match opened.take() {
                Some(card) => card,
                None => {
                    let node = node(Path::new("/sys/class/drm"), &output)?;
                    Card::open(&Path::new("/dev/dri").join(node))?
                }
            };
            opened.insert(card).blank(&output)
        };
        Some(Self::new(name, Box::new(ask)))
    }

    fn new(name: String, ask: Ask) -> Self {
        Self {
            name,
            ask,
            asked: None,
            blank: None,
            beam: Beam::new(WAY),
        }
    }

    /// Returns when the picture of this slot has to go.
    pub(crate) fn wait(&mut self, grid_ns: i64) {
        match self.look(Instant::now()) {
            Some(Ok(news)) => info!("{news}"),
            Some(Err(news)) => warn!("{news}"),
            None => {}
        }
        if let Some(goes) = self.goes(grid_ns) {
            sleep(goes.saturating_duration_since(Instant::now()).min(LONGEST));
        }
    }

    fn goes(&mut self, grid_ns: i64) -> Option<Instant> {
        let blank = self.blank?;
        Some(self.beam.goes(grid_ns, Instant::now(), blank))
    }

    /// Asks it again after some time. Says what is new for the log, as an error when pictures go at once.
    fn look(&mut self, now: Instant) -> Option<Result<String, String>> {
        let is_known = |at: Instant| now.saturating_duration_since(at) < AGAIN;
        if self.asked.is_some_and(is_known) {
            return None;
        }
        let is_first = self.asked.replace(now).is_none();
        let (name, before) = (&self.name, self.blank.take().map(|blank| blank.period));
        match (self.ask)() {
            Ok(blank) => {
                self.blank = Some(blank);
                (before != Some(blank.period)).then(|| {
                    let period = blank.period.as_secs_f64() * 1000.0;
                    Ok(format!(
                        "pictures reach {name} in its blanks, one every {period:.3} ms"
                    ))
                })
            }
            Err(why) => (is_first || before.is_some()).then(|| {
                Err(format!(
                    "pictures reach {name} at any time, which can tear them: {why:#}"
                ))
            }),
        }
    }
}

/// The card with this output, when a screen hangs on it. The others are not even opened: whoever opens a card that
/// nobody has could take the right to set its modes.
fn node(folder: &Path, output: &str) -> anyhow::Result<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some((card, of)) = name.to_str().and_then(|name| name.split_once('-')) else {
            continue;
        };
        let is_on = || {
            fs::read_to_string(entry.path().join("status")).is_ok_and(|s| s.trim() == "connected")
        };
        if of == output && is_on() {
            found.push(card.to_owned());
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        n => bail!("{n} cards have a screen at {output}"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn the_card_is_the_one_with_the_screen() {
        let folder = tempfile::tempdir().unwrap();
        let output = |name: &str, status: &str| {
            let at = folder.path().join(name);
            fs::create_dir_all(&at).unwrap();
            fs::write(at.join("status"), status).unwrap();
        };
        let found = |name| node(folder.path(), name).map_err(|why| why.to_string());
        // As on strih-snv, where the first card has a panel by its number too, but none hangs on it.
        output("card1", "");
        output("card1-eDP-2", "disconnected\n");
        output("card1-HDMI-A-1", "connected\n");
        output("card2-eDP-2", "connected\n");
        output("version", "");
        assert_eq!(found("eDP-2"), Ok("card2".into()));
        assert_eq!(found("HDMI-A-1"), Ok("card1".into()));
        assert_eq!(found("DP-1"), Err("0 cards have a screen at DP-1".into()));
        output("card1-eDP-2", "connected\n");
        assert_eq!(found("eDP-2"), Err("2 cards have a screen at eDP-2".into()));
        assert!(node(&folder.path().join("nothing"), "eDP-2").is_err());
    }

    /// A panel that says each of these when it is asked, and how often it was.
    fn panel(says: Vec<anyhow::Result<Blank>>) -> (Panel, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let mut says = says.into_iter();
        let ask = move || {
            count.fetch_add(1, Ordering::Relaxed);
            says.next().unwrap()
        };
        (Panel::new("eDP-2".into(), Box::new(ask)), asked)
    }

    #[test]
    fn a_picture_is_held_back_until_it_reaches_a_blank() {
        let began = Instant::now();
        let period = Duration::from_millis(20);
        let (mut panel, _) = panel(vec![Ok(Blank { began, period })]);
        panel.wait(0);
        let waited = began.elapsed();
        assert!(waited >= period - WAY, "{waited:?}");
    }

    #[test]
    fn nothing_is_held_back_for_long() {
        let began = Instant::now();
        let period = Duration::from_secs(3);
        let (mut panel, _) = panel(vec![Ok(Blank { began, period })]);
        panel.wait(0);
        assert!((LONGEST..period / 2).contains(&began.elapsed()));
    }

    #[test]
    fn a_panel_is_asked_now_and_then_and_may_be_silent() {
        let now = Instant::now();
        let every = |ms| Blank {
            began: now,
            period: Duration::from_millis(ms),
        };
        let silent = || Err(anyhow::anyhow!("it is off"));
        let says = vec![
            silent(),
            silent(),
            Ok(every(20)),
            Ok(every(20)),
            Ok(every(10)),
            silent(),
            silent(),
        ];
        let (mut panel, asked) = panel(says);
        let mut look = |times: u32| {
            // It is known until then.
            if let Some(before) = times.checked_sub(1) {
                let just_before = now + AGAIN * before + AGAIN - Duration::from_millis(1);
                assert_eq!(panel.look(just_before), None);
            }
            assert_eq!(asked.load(Ordering::Relaxed), times as usize);
            let news = panel.look(now + AGAIN * times);
            (panel.blank, news)
        };
        let at_once = "pictures reach eDP-2 at any time, which can tear them: it is off";
        let in_blanks = |every| {
            Some(Ok(format!(
                "pictures reach eDP-2 in its blanks, one every {every} ms"
            )))
        };
        assert_eq!(look(0), (None, Some(Err(at_once.into()))));
        // The log says only what is new.
        assert_eq!(look(1), (None, None));
        assert_eq!(look(2), (Some(every(20)), in_blanks("20.000")));
        assert_eq!(look(3), (Some(every(20)), None));
        assert_eq!(look(4), (Some(every(10)), in_blanks("10.000")));
        assert_eq!(look(5), (None, Some(Err(at_once.into()))));
        assert_eq!(look(6), (None, None));
    }

    #[test]
    fn a_silent_panel_holds_nothing_back() {
        let (mut panel, _) = panel(vec![Err(anyhow::anyhow!("it is off"))]);
        assert_eq!(panel.goes(0), None);
    }

    #[test]
    fn only_a_screen_of_another_card_is_waited_for() {
        assert!(Panel::behind("DP-2").is_none());
        assert_eq!(Panel::behind("eDP-1-2").unwrap().name, "eDP-2");
    }
}
