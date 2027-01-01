use std::time::Duration;

use anyhow::bail;
use tracing::warn;

/// How many times more the card is opened when it is of no use yet. With the opening itself a try takes up to a second
/// and a half, so this is about a minute: strih-snv needed 28 s on 1.1.2027. systemd ends a start after 90 s.
const TRIES: u32 = 40;
/// The rest before each of them.
const PAUSE: Duration = Duration::from_secs(1);

/// What is asked of a card that was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// It is a card of NVIDIA.
    pub is_nvidia: bool,
    /// It opens pictures of other programs.
    pub opens: bool,
}

/// Opens the card, again and again until it is of use, and says whether the processor draws the pages.
///
/// This program may be started before the desktop is there, and then two things are missing:
///
/// - The right to pictures of other programs comes to the user only with the desktop. Without it the processor has to
///   draw in the end.
/// - While X is there and does not let this program in, NVIDIA's driver gives no card at all, and the second one of a
///   notebook is the best there is. Chromium draws on NVIDIA's all the same and the engine has it too, so nothing can
///   be passed on over the other. In the end that is an error, and systemd starts the program anew.
///
/// `on_processor` is what was asked for, and then no right is needed. `has_nvidia` says whether this computer has a
/// card of NVIDIA that is to be taken; its driver may come later than this program. What the card is opened with and
/// what rests are given, so there is no card and no clock here.
pub fn patiently<T>(
    mut open: impl FnMut() -> anyhow::Result<T>,
    look: impl Fn(&T) -> Seen,
    has_nvidia: impl Fn() -> bool,
    on_processor: bool,
    mut rest: impl FnMut(Duration),
) -> anyhow::Result<(T, bool)> {
    let mut tries = 0;
    loop {
        let card = open()?;
        let seen = look(&card);
        let is_other = !seen.is_nvidia && has_nvidia();
        if !is_other && (on_processor || seen.opens) {
            return Ok((card, on_processor));
        }
        if tries == TRIES {
            if is_other {
                bail!("NVIDIA's card did not come, so this program ends, to be started anew");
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
        rest(PAUSE);
        tries += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITHOUT_RIGHT: Seen = Seen {
        is_nvidia: true,
        opens: false,
    };
    const READY: Seen = Seen {
        is_nvidia: true,
        opens: true,
    };
    /// The second card of a notebook, which has the right already.
    const OTHER: Seen = Seen {
        is_nvidia: false,
        opens: true,
    };

    /// Opens these cards one after another, the last one again and again. Says which one is taken, whether the processor
    /// draws, how often a card was opened and how long it rested.
    fn opened(
        cards: &[Seen],
        has_nvidia: impl Fn() -> bool,
        on_processor: bool,
    ) -> (Option<(Seen, bool)>, usize, Duration) {
        let (mut times, mut rested) = (0, Duration::ZERO);
        let open = || {
            times += 1;
            Ok(cards[times.min(cards.len()) - 1])
        };
        let rest = |pause| rested += pause;
        let taken = patiently(open, |card| *card, has_nvidia, on_processor, rest).ok();
        (taken, times, rested)
    }

    fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn a_card_that_can_is_opened_once() {
        let taken = Some((READY, false));
        assert_eq!(opened(&[READY], || true, false), (taken, 1, seconds(0)));
    }

    #[test]
    fn before_the_desktop_is_there_the_card_is_opened_again_each_second() {
        let taken = Some((READY, false));
        let cards = [WITHOUT_RIGHT, READY];
        assert_eq!(opened(&cards, || true, false), (taken, 2, seconds(1)));
        let mut cards = [WITHOUT_RIGHT; 41];
        cards[40] = READY;
        assert_eq!(opened(&cards, || true, false), (taken, 41, seconds(40)));
    }

    #[test]
    fn when_the_right_never_comes_the_processor_draws() {
        let taken = Some((WITHOUT_RIGHT, true));
        let what = opened(&[WITHOUT_RIGHT], || true, false);
        assert_eq!(what, (taken, 41, seconds(40)));
    }

    /// The start of strih-snv on 1.1.2027.
    #[test]
    fn the_second_card_of_a_notebook_is_not_taken_while_that_of_nvidia_is_away() {
        let cards = [WITHOUT_RIGHT, WITHOUT_RIGHT, OTHER, READY];
        let taken = Some((READY, false));
        assert_eq!(opened(&cards, || true, false), (taken, 4, seconds(3)));
    }

    /// The pages are offered on the card all the same, and the engine has that of NVIDIA.
    #[test]
    fn nor_when_the_processor_draws() {
        let taken = Some((WITHOUT_RIGHT, true));
        let what = opened(&[OTHER, WITHOUT_RIGHT], || true, true);
        assert_eq!(what, (taken, 2, seconds(1)));
    }

    #[test]
    fn when_the_card_of_nvidia_never_comes_it_is_an_error() {
        for on_processor in [false, true] {
            let what = opened(&[OTHER], || true, on_processor);
            assert_eq!(what, (None, 41, seconds(40)));
        }
    }

    #[test]
    fn a_driver_of_nvidia_that_comes_later_is_seen() {
        let asked = std::cell::Cell::new(0);
        let has_nvidia = || {
            asked.set(asked.get() + 1);
            asked.get() > 1
        };
        let other_without_right = Seen {
            opens: false,
            ..OTHER
        };
        let what = opened(&[other_without_right, OTHER, READY], has_nvidia, false);
        assert_eq!(what, (Some((READY, false)), 3, seconds(2)));
    }

    #[test]
    fn a_computer_without_a_card_of_nvidia_takes_the_one_it_has() {
        let what = opened(&[OTHER], || false, false);
        assert_eq!(what, (Some((OTHER, false)), 1, seconds(0)));
    }

    #[test]
    fn the_card_is_closed_before_it_is_opened_again() {
        let open = std::cell::Cell::new(0);
        struct Card<'a>(&'a std::cell::Cell<u32>);
        impl Drop for Card<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() - 1);
            }
        }
        let mut times = 0;
        let last = patiently(
            || {
                assert_eq!(open.get(), 0, "two at once");
                open.set(1);
                times += 1;
                Ok(Card(&open))
            },
            |_| WITHOUT_RIGHT,
            || true,
            false,
            |_| (),
        );
        drop(last);
        assert_eq!((times, open.get()), (41, 0));
    }

    #[test]
    fn a_card_that_goes_while_it_is_awaited_ends_the_wait() {
        let mut times = 0;
        let open = || {
            times += 1;
            anyhow::ensure!(times == 1, "no card");
            Ok(())
        };
        let none = patiently(open, |()| WITHOUT_RIGHT, || true, false, |_| ());
        assert_eq!((none.is_err(), times), (true, 2));
    }

    #[test]
    fn without_a_card_nobody_waits() {
        let mut times = 0;
        let open = || {
            times += 1;
            anyhow::bail!("no card")
        };
        let none = patiently(open, |(): &()| WITHOUT_RIGHT, || true, false, |_| ());
        assert_eq!((none.is_err(), times), (true, 1));
    }
}
