use std::fmt::{self, Display, Formatter};
use std::time::Duration;

use tracing::warn;

/// How many times more the card is opened when it cannot yet do what it is for.
const TRIES: u32 = 20;
/// The rest before each of them.
const PAUSE: Duration = Duration::from_secs(1);

/// Why a card is of no use yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lack {
    /// It cannot open pictures of other programs.
    Right,
    /// It is not the card that the engine and Chromium draw on.
    Other,
}

impl Display for Lack {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Right => {
                "the card cannot open pictures of other programs yet: the right to that comes with the desktop"
            }
            Self::Other => "NVIDIA's card is not there yet, only another one: it comes with the desktop",
        })
    }
}

/// What the card of this name lacks, when it `opens` pictures of other programs or not. `has_nvidia` says whether this
/// computer has a card of NVIDIA.
///
/// Before X lets this program in, NVIDIA's driver gives it no card, and then the second one of a notebook is the best
/// there is. Chromium draws on NVIDIA's all the same, and the engine has it too, so the other can pass nothing on.
pub fn lack(name: &str, opens: bool, has_nvidia: bool) -> Option<Lack> {
    if has_nvidia && !name.contains("NVIDIA") {
        Some(Lack::Other)
    } else {
        (!opens).then_some(Lack::Right)
    }
}

/// Opens the card, again and again until it lacks nothing. Before the desktop is there it does, and this program may be
/// started before that. After twenty seconds the card is given as it is.
///
/// What it is opened with, what says what it lacks, and what rests are given, so there is no card and no clock here.
pub fn patiently<T>(
    mut open: impl FnMut() -> anyhow::Result<T>,
    lacks: impl Fn(&T) -> Option<Lack>,
    mut rest: impl FnMut(Duration),
) -> anyhow::Result<T> {
    let mut card = open()?;
    for _ in 0..TRIES {
        let Some(lack) = lacks(&card) else {
            break;
        };
        warn!("{lack}");
        drop(card);
        rest(PAUSE);
        card = open()?;
    }
    Ok(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens a card that can from the given time on, and says how often it was opened and how long it rested.
    fn opened(can_from: u32) -> (bool, u32, Duration) {
        let (mut times, mut rested) = (0, Duration::ZERO);
        let open = || {
            times += 1;
            Ok(times >= can_from)
        };
        let lacks = |can: &bool| (!can).then_some(Lack::Right);
        let card = patiently(open, lacks, |pause| rested += pause).unwrap();
        (card, times, rested)
    }

    /// A notebook has two cards, and for a moment before the desktop is there NVIDIA's driver gives none.
    #[test]
    fn another_card_is_not_taken_while_that_of_nvidia_is_not_there_yet() {
        let (nvidia, amd) = (
            "NVIDIA GeForce RTX 5050 Laptop GPU",
            "AMD Radeon 780M Graphics (RADV PHOENIX)",
        );
        assert_eq!(lack(amd, true, true), Some(Lack::Other));
        assert_eq!(lack(amd, false, true), Some(Lack::Other));
        assert_eq!(lack(nvidia, false, true), Some(Lack::Right));
        assert_eq!(lack(nvidia, true, true), None);
    }

    #[test]
    fn a_computer_without_a_card_of_nvidia_takes_the_one_it_has() {
        assert_eq!(
            lack("AMD Radeon 780M Graphics (RADV PHOENIX)", true, false),
            None
        );
        assert_eq!(
            lack("AMD Radeon 780M Graphics (RADV PHOENIX)", false, false),
            Some(Lack::Right)
        );
    }

    #[test]
    fn a_card_that_can_is_opened_once() {
        assert_eq!(opened(1), (true, 1, Duration::ZERO));
    }

    #[test]
    fn before_the_desktop_is_there_the_card_is_opened_again_each_second() {
        assert_eq!(opened(2), (true, 2, Duration::from_secs(1)));
        assert_eq!(opened(21), (true, 21, Duration::from_secs(20)));
    }

    #[test]
    fn a_card_that_never_can_is_given_after_twenty_seconds() {
        assert_eq!(opened(1000), (false, 21, Duration::from_secs(20)));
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
            |_| Some(Lack::Right),
            |_| (),
        );
        drop(last);
        assert_eq!((times, open.get()), (21, 0));
    }

    #[test]
    fn a_card_that_goes_while_it_is_awaited_ends_the_wait() {
        let mut times = 0;
        let none = patiently(
            || {
                times += 1;
                anyhow::ensure!(times == 1, "no card");
                Ok(())
            },
            |()| Some(Lack::Right),
            |_| (),
        );
        assert_eq!((none.is_err(), times), (true, 2));
    }

    #[test]
    fn without_a_card_nobody_waits() {
        let mut times = 0;
        let none = patiently(
            || {
                times += 1;
                anyhow::bail!("no card")
            },
            |(): &()| Some(Lack::Right),
            |_| (),
        );
        assert_eq!((none.is_err(), times), (true, 1));
    }
}
