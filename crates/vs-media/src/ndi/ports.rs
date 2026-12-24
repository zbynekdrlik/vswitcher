//! The ports of the outputs. Receivers go back to the port that they remember and do not look at the name, and NDI
//! cannot be asked for one: it gives out the lowest that was given back, or else the next one. So an output comes into
//! the network only when all of those are there that belong below it.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use crate::held;

/// The outputs that every strih has, by their ids, from the first port on. Any others come after these.
const KNOWN: [&str; 5] = ["program", "crew", "multiview", "grading", "preview"];
const FIRST: u16 = 5961;
/// So long the others wait for one that failed, and it is tried again twice. The same for one that does not even try.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Ports {
    /// Held by the one that comes or leaves, so that the port of one that leaves goes to nobody who just comes.
    turn: Mutex<()>,
    /// Those who are to be in the network and are not.
    away: Mutex<BTreeMap<Key, Away>>,
    count: AtomicU64,
}

struct Away {
    has_failed: bool,
    /// When it failed for the first time. Before that, when it was heard of the last time.
    since: Instant,
}

impl Away {
    fn new(has_failed: bool) -> Self {
        let since = Instant::now();
        Self { has_failed, since }
    }
}

/// Where an output belongs among the others.
pub fn rank(id: &str) -> u16 {
    let mut known = (FIRST..).zip(KNOWN);
    let port = known.find_map(|(port, known)| (known == id).then_some(port));
    port.unwrap_or(u16::MAX)
}

/// The port, and a number that no other output has.
type Key = (u16, u64);

/// The place of one output among the others.
pub struct Berth {
    ports: Arc<Ports>,
    key: Key,
}

impl Berth {
    pub fn new(ports: &Arc<Ports>, id: &str) -> Self {
        let number = ports.count.fetch_add(1, Ordering::Relaxed);
        Self {
            ports: Arc::clone(ports),
            key: (rank(id), number),
        }
    }

    /// Where the receivers know it.
    pub fn port(&self) -> Option<u16> {
        Some(self.key.0).filter(|port| *port != u16::MAX)
    }

    /// From now on it is to come into the network, and those above it wait for it.
    pub fn expect(&self) {
        held(&self.ports.away).insert(self.key, Away::new(false));
    }

    /// It is in the network, or is not to be there any more.
    pub fn forget(&self) {
        held(&self.ports.away).remove(&self.key);
    }

    /// It does not get into the network.
    pub fn fail(&self) {
        let mut away = held(&self.ports.away);
        let has_failed = away.get(&self.key).is_some_and(|it| it.has_failed);
        if !has_failed {
            away.insert(self.key, Away::new(true));
        }
    }

    /// Comes into the network, or leaves it and comes back. `None` when it is not its turn. After an error it is away.
    pub fn come<T>(&self, come: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<Option<T>> {
        let turn = self.ports.turn.try_lock();
        if matches!(turn, Err(TryLockError::WouldBlock)) || self.has_to_wait() {
            self.go_on();
            return Ok(None);
        }
        let came = come();
        match came {
            Ok(_) => self.forget(),
            Err(_) => self.fail(),
        }
        came.map(Some)
    }

    /// Leaves the network. It may be one that comes back at once, under another name.
    pub fn leave(&self, comes_back: bool, leave: impl FnOnce()) {
        let _turn = held(&self.ports.turn);
        if comes_back {
            self.expect();
        }
        leave();
    }

    /// It still waits, and those above it for it.
    fn go_on(&self) {
        if let Some(away) = held(&self.ports.away).get_mut(&self.key)
            && !away.has_failed
        {
            away.since = Instant::now();
        }
    }

    fn has_to_wait(&self) -> bool {
        let away = held(&self.ports.away);
        let mut below = away.range(..(self.key.0, 0));
        below.any(|(_, away)| away.since.elapsed() < PATIENCE)
    }
}

impl Drop for Berth {
    fn drop(&mut self) {
        self.forget();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> [Berth; 2] {
        let ports = Arc::default();
        ["program", "crew"].map(|id| Berth::new(&ports, id))
    }

    fn comes(berth: &Berth) -> bool {
        berth.come(|| Ok(())).unwrap().is_some()
    }

    #[test]
    fn one_that_is_turned_on_again_before_it_left_is_waited_for() {
        let [program, crew] = two();
        program.expect();
        // This is still for the time when it was turned off.
        program.leave(false, || ());
        assert!(!comes(&crew));
        assert!(comes(&program) && comes(&crew));
    }

    #[test]
    fn one_that_is_off_is_not_waited_for_whatever_it_still_does() {
        let [program, crew] = two();
        program.expect();
        program.forget();
        // It hears of that one after the other.
        program.leave(true, || ());
        program.leave(false, || ());
        assert!(comes(&crew));
    }

    #[test]
    fn one_that_is_turned_off_and_on_while_it_comes_is_waited_for() {
        let [program, crew] = two();
        program.expect();
        let came = program.come(|| {
            program.forget();
            program.expect();
            Ok(())
        });
        assert!(came.unwrap().is_some());
        program.leave(false, || ());
        assert!(!comes(&crew));
    }

    #[test]
    fn one_that_broke_is_waited_for() {
        let [program, crew] = two();
        program.expect();
        assert!(comes(&program) && comes(&crew));
        // Nobody turned it off.
        program.leave(false, || ());
        assert!(!comes(&crew));
    }

    #[test]
    fn nobody_waits_for_ever_for_one_that_never_tries() {
        let [program, crew] = two();
        program.expect();
        let start = Instant::now();
        while !comes(&crew) {
            assert!(start.elapsed() < 2 * PATIENCE, "it waits and waits");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(start.elapsed() >= PATIENCE);
    }
}
