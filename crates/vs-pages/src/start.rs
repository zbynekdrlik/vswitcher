use std::time::Duration;

use tracing::warn;

/// How many times more the card is opened when it cannot yet do what it is for.
const TRIES: u32 = 20;
/// The rest before each of them.
const PAUSE: Duration = Duration::from_secs(1);

/// Opens the card, again and again until it can take pictures of other programs. The right to that comes to the user
/// only with the desktop, and this program may be started before it. After twenty seconds the card is given as it is.
///
/// What it is opened with, what says that it can, and what rests are given, so there is no card and no clock here.
pub fn patiently<T>(
    mut open: impl FnMut() -> anyhow::Result<T>,
    can: impl Fn(&T) -> bool,
    mut rest: impl FnMut(Duration),
) -> anyhow::Result<T> {
    let mut card = open()?;
    for _ in 0..TRIES {
        if can(&card) {
            break;
        }
        warn!(
            "the card cannot open pictures of other programs yet: the right to that comes with the desktop"
        );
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
        let card = patiently(open, |can| *can, |pause| rested += pause).unwrap();
        (card, times, rested)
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
            |_| false,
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
            |()| false,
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
            |(): &()| false,
            |_| (),
        );
        assert_eq!((none.is_err(), times), (true, 1));
    }
}
