use std::path::Path;
use std::time::Duration;

use anyhow::bail;
use tracing::warn;

/// NVIDIA's number among the makers of cards, which PCI gives.
const NVIDIA: u32 = 0x10de;
/// How long a card that is of no use yet is opened again. strih-snv needed 28 s on 1.1.2027. This program says that it
/// is ready only when Chromium is there, and systemd ends a start after 90 s.
const PATIENCE: Duration = Duration::from_secs(60);
/// The rest before each opening but the first.
const PAUSE: Duration = Duration::from_secs(1);

/// What is asked of a card that was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// The number of its maker.
    pub maker: u32,
    /// It opens pictures of other programs.
    pub opens: bool,
}

/// Whether a graphics card of NVIDIA is among these `devices` of the PCI bus (`/sys/bus/pci/devices`). It is there also
/// when its driver is not loaded yet, or gives it to nobody.
pub fn has_nvidia(devices: &Path) -> bool {
    let number = |device: &Path, what| {
        let text = std::fs::read_to_string(device.join(what)).ok()?;
        u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
    };
    // The upper of the three bytes of the class: 3 is for graphics, with an output for a screen or without.
    let is_graphics = |class: u32| class >> 16 == 3;
    let devices = std::fs::read_dir(devices).into_iter().flatten().flatten();
    devices.map(|device| device.path()).any(|device| {
        number(&device, "vendor") == Some(NVIDIA)
            && number(&device, "class").is_some_and(is_graphics)
    })
}

/// Opens the card, again and again until it is of use, and says whether the processor draws the pages.
///
/// This program may be started before the desktop is there, and then two things are missing:
///
/// - The right to pictures of other programs comes to the user only with the desktop. Without it the processor has to
///   draw in the end.
/// - While the desktop starts, NVIDIA's driver may give this program no card at all for a moment, and then the second one
///   of a notebook is the best there is. It was seen at one start of many on strih-snv, within two seconds after the
///   login, and why is not known: an X that refuses the program is not enough for it. Chromium draws on NVIDIA's all the
///   same and the engine has it too, so nothing can be passed on over the other. In the end that is an error, and systemd
///   starts the program anew.
///
/// `on_processor` is what was asked for, and then no right is needed. With `nvidia_only` no card of another maker is
/// taken. `rest` rests so long and says how much time has gone since the start of the program, so there is no card and
/// no clock here.
pub fn patiently<T>(
    mut open: impl FnMut() -> anyhow::Result<T>,
    look: impl Fn(&T) -> Seen,
    nvidia_only: bool,
    on_processor: bool,
    mut rest: impl FnMut(Duration) -> Duration,
) -> anyhow::Result<(T, bool)> {
    let mut gone = Duration::ZERO;
    loop {
        let card = open()?;
        let seen = look(&card);
        let is_other = nvidia_only && seen.maker != NVIDIA;
        if !is_other && (on_processor || seen.opens) {
            return Ok((card, on_processor));
        }
        if gone >= PATIENCE {
            if is_other {
                bail!(
                    "NVIDIA's card did not come, so this program ends, to be started anew (--card takes another one)"
                );
            }
            warn!(
                "the right to the card's pictures did not come, so until the next start the processor draws"
            );
            return Ok((card, true));
        }
        warn!(
            "{}",
            if is_other {
                "only another card than NVIDIA's is there yet: that one comes with the desktop"
            } else {
                "the card cannot open pictures of other programs yet: the right to that comes with the desktop"
            }
        );
        drop(card);
        gone = rest(PAUSE);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const WITHOUT_RIGHT: Seen = Seen {
        maker: NVIDIA,
        opens: false,
    };
    const READY: Seen = Seen {
        maker: NVIDIA,
        opens: true,
    };
    /// The second card of a notebook. Its driver gives it only to a user who has the right.
    const OTHER: Seen = Seen {
        maker: 0x1002,
        opens: true,
    };

    /// Opens these cards one after another, the last one again and again, and each opening takes so many milliseconds.
    /// Says which one is taken, whether the processor draws, how often a card was opened and after how many
    /// milliseconds it is over.
    fn opened(
        cards: &[Seen],
        nvidia_only: bool,
        on_processor: bool,
        opening: u64,
    ) -> (Option<(Seen, bool)>, usize, u128) {
        let (times, clock) = (Cell::new(0), Cell::new(Duration::ZERO));
        let open = || {
            clock.set(clock.get() + Duration::from_millis(opening));
            times.set(times.get() + 1);
            Ok(cards[times.get().min(cards.len()) - 1])
        };
        let rest = |pause| {
            clock.set(clock.get() + pause);
            clock.get()
        };
        let taken = patiently(open, |card| *card, nvidia_only, on_processor, rest).ok();
        (taken, times.get(), clock.get().as_millis())
    }

    #[test]
    fn a_card_that_can_is_opened_once() {
        let taken = Some((READY, false));
        assert_eq!(opened(&[READY], true, false, 400), (taken, 1, 400));
    }

    #[test]
    fn before_the_desktop_is_there_the_card_is_opened_again_each_second() {
        let taken = Some((READY, false));
        let cards = [WITHOUT_RIGHT, READY];
        assert_eq!(opened(&cards, true, false, 400), (taken, 2, 1800));
        let mut cards = [WITHOUT_RIGHT; 61];
        cards[60] = READY;
        assert_eq!(opened(&cards, true, false, 0), (taken, 61, 60_000));
    }

    /// However long an opening takes, it is over before systemd ends the start, and Chromium has time to come.
    #[test]
    fn when_the_right_never_comes_the_processor_draws_after_a_minute() {
        let taken = Some((WITHOUT_RIGHT, true));
        let what = |opening| opened(&[WITHOUT_RIGHT], true, false, opening);
        assert_eq!(what(0), (taken, 61, 60_000));
        assert_eq!(what(1500), (taken, 25, 61_500));
    }

    /// The start of strih-snv on 1.1.2027.
    #[test]
    fn the_second_card_of_a_notebook_is_not_taken_while_that_of_nvidia_is_away() {
        let cards = [WITHOUT_RIGHT, WITHOUT_RIGHT, OTHER, READY];
        let taken = Some((READY, false));
        assert_eq!(opened(&cards, true, false, 0), (taken, 4, 3000));
        // Where the user has the right for good, it may be the first one.
        assert_eq!(opened(&cards[2..], true, false, 0), (taken, 2, 1000));
    }

    /// The pages are offered on the card all the same, and the engine has that of NVIDIA.
    #[test]
    fn nor_when_the_processor_draws() {
        let taken = Some((WITHOUT_RIGHT, true));
        let what = opened(&[OTHER, WITHOUT_RIGHT], true, true, 0);
        assert_eq!(what, (taken, 2, 1000));
    }

    #[test]
    fn when_the_card_of_nvidia_never_comes_it_is_an_error() {
        for on_processor in [false, true] {
            let what = opened(&[OTHER], true, on_processor, 0);
            assert_eq!(what, (None, 61, 60_000));
        }
    }

    #[test]
    fn a_computer_without_a_card_of_nvidia_takes_the_one_it_has() {
        let what = opened(&[OTHER], false, false, 0);
        assert_eq!(what, (Some((OTHER, false)), 1, 0));
    }

    #[test]
    fn a_graphics_card_of_nvidia_is_seen_on_the_bus() {
        let bus = tempfile::tempdir().unwrap();
        let add = |name: &str, files: &[(&str, &str)]| {
            let device = bus.path().join(name);
            std::fs::create_dir(&device).unwrap();
            for (file, text) in files {
                std::fs::write(device.join(file), text).unwrap();
            }
        };
        let is_seen = || has_nvidia(bus.path());
        assert!(!is_seen());
        add("amd", &[("vendor", "0x1002\n"), ("class", "0x030000\n")]);
        add("sound", &[("vendor", "0x10de\n"), ("class", "0x040300\n")]);
        add("gone", &[("vendor", "0x10de\n")]);
        assert!(!is_seen());
        // So is the one of a notebook whose panel hangs on the other.
        add("nvidia", &[("vendor", "0x10de\n"), ("class", "0x030200\n")]);
        assert!(is_seen());
        assert!(!has_nvidia(&bus.path().join("no bus")));
    }

    #[test]
    fn the_card_is_closed_before_it_is_opened_again() {
        let (open, times) = (Cell::new(0), Cell::new(0));
        struct Card<'a>(&'a Cell<u32>);
        impl Drop for Card<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() - 1);
            }
        }
        let last = patiently(
            || {
                assert_eq!(open.get(), 0, "two at once");
                open.set(1);
                times.set(times.get() + 1);
                Ok(Card(&open))
            },
            |_| WITHOUT_RIGHT,
            true,
            false,
            |_| PATIENCE * (times.get() / 3),
        );
        drop(last);
        assert_eq!((times.get(), open.get()), (4, 0));
    }

    #[test]
    fn a_card_that_goes_while_it_is_awaited_ends_the_wait() {
        let mut times = 0;
        let open = || {
            times += 1;
            anyhow::ensure!(times == 1, "no card");
            Ok(())
        };
        let none = patiently(open, |()| WITHOUT_RIGHT, true, false, |_| PAUSE);
        assert_eq!((none.is_err(), times), (true, 2));
    }

    #[test]
    fn without_a_card_nobody_waits() {
        let mut times = 0;
        let open = || {
            times += 1;
            anyhow::bail!("no card")
        };
        let none = patiently(open, |(): &()| WITHOUT_RIGHT, true, false, |_| PAUSE);
        assert_eq!((none.is_err(), times), (true, 1));
    }
}
