//! Whom the sound of the program comes from, and what vswitcher is told of it. On a strih that is a Dante device of
//! its own, whose two channels `dlink` of dstack puts on the tape.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dlink::tape::{Counts, RATE, Tape, Taped};
use dlink::{Config, HostError, Place, slots};
use vs_api::{Signal, SoundCounts};

/// Of the latency of the device: what the network may take, and the room for this computer. Together they are the
/// 15 ms after which OBS heard the sound on the strih, and the usual delay of the sound comes from there.
const NETWORK: Duration = Duration::from_millis(1);
const BUFFER: Duration = Duration::from_millis(14);

pub trait Ears: Send {
    /// Whether the sound comes.
    fn signal(&mut self) -> Signal;

    /// What came and what did not, since the start. Nothing when there is no sound to take.
    fn counts(&mut self) -> Option<SoundCounts>;
}

impl<T: Ears + ?Sized> Ears for Box<T> {
    fn signal(&mut self) -> Signal {
        (**self).signal()
    }

    fn counts(&mut self) -> Option<SoundCounts> {
        (**self).counts()
    }
}

/// No sound at all.
pub struct Deaf;

impl Ears for Deaf {
    fn signal(&mut self) -> Signal {
        Signal::Off
    }

    fn counts(&mut self) -> Option<SoundCounts> {
        None
    }
}

/// The Dante device.
pub struct SoundSetup {
    /// Its name in the Dante network. It belongs to dcontroller, and so do the labels.
    pub name: String,
    /// Left and right.
    pub labels: [String; 2],
    /// The network interface that faces Dante.
    pub interface: String,
    /// The rate of the Dante network.
    pub network_rate: u32,
    /// Which of the Dante devices on this computer it is, counted from 0. Each has ports of its own.
    pub slot: u16,
    /// Where the device keeps what is set over the network, such as where its sound comes from.
    pub state: PathBuf,
}

/// Puts what the device hears on the `tape`. It starts again by itself, also when its network comes only later.
pub fn listen(setup: SoundSetup, tape: Arc<Tape>) -> Result<Taped, HostError> {
    let place = Place::Iface(setup.interface.clone());
    Taped::start(config(setup), place, tape)
}

fn config(setup: SoundSetup) -> Config {
    let (ports, process) = slots::slot(setup.slot);
    Config::new(setup.name, setup.state)
        .rx(setup.labels)
        .sample_rate(RATE)
        .network_rate(setup.network_rate)
        .network_latency_ns(NETWORK.as_nanos() as u64)
        .receive_buffer_ns(BUFFER.as_nanos() as u64)
        .ports(ports)
        .process_id(process)
        .product("newlevel", "vswitcher")
}

impl Ears for Taped {
    fn signal(&mut self) -> Signal {
        match self.comes() {
            true => Signal::Ok,
            false => Signal::Lost,
        }
    }

    fn counts(&mut self) -> Option<SoundCounts> {
        Some(told(Taped::counts(self)))
    }
}

fn told(counts: Counts) -> SoundCounts {
    SoundCounts {
        packets: counts.packets,
        lost: counts.lost,
        gaps: counts.gaps,
        underruns: counts.jumps,
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::net::Ipv4Addr;
    use std::path::Path;
    use std::thread;
    use std::time::Instant;

    use dlink::{Block, Clock, Link, Map, Process};
    use tempfile::tempdir;

    use super::*;

    /// Has heard three packets.
    struct Three;

    impl Ears for Three {
        fn signal(&mut self) -> Signal {
            Signal::Ok
        }

        fn counts(&mut self) -> Option<SoundCounts> {
            Some(SoundCounts {
                packets: 3,
                ..SoundCounts::default()
            })
        }
    }

    #[test]
    fn ears_in_a_box_say_what_they_heard() {
        let mut boxed: Box<dyn Ears> = Box::new(Three);
        let ears: &mut dyn Ears = &mut boxed;
        assert_eq!(ears.signal(), Signal::Ok);
        assert_eq!(ears.counts().map(|it| it.packets), Some(3));
    }

    #[test]
    fn who_takes_no_sound_counts_nothing() {
        assert_eq!(Deaf.signal(), Signal::Off);
        assert_eq!(Deaf.counts(), None);
    }

    #[test]
    fn a_sound_that_jumps_was_taken_too_late() {
        let counts = Counts {
            packets: 6000,
            lost: 32,
            gaps: 2,
            jumps: 1,
        };
        let meant = SoundCounts {
            packets: 6000,
            lost: 32,
            gaps: 2,
            underruns: 1,
        };
        assert_eq!(told(counts), meant);
    }

    fn setup(name: &str, slot: u16, dir: &Path) -> SoundSetup {
        SoundSetup {
            name: name.into(),
            labels: ["L".into(), "R".into()],
            interface: "no-such-net".into(),
            network_rate: 96_000,
            slot,
            state: dir.join("hears.toml"),
        }
    }

    /// The usual delay between the sound and the picture counts with it.
    #[test]
    fn the_sound_is_heard_15_ms_after_it_was_sent() {
        let dir = tempdir().unwrap();
        let latency = config(setup("vswitcher-test", 3, dir.path())).split();
        assert_eq!(latency.unwrap().latency_ns, 15_000_000);
    }

    #[test]
    fn a_device_waits_for_its_network() {
        let dir = tempdir().unwrap();
        let start = |name| listen(setup(name, 3, dir.path()), Arc::default());
        let mut dante = start("vswitcher-test").unwrap();
        assert_eq!(dante.signal(), Signal::Lost);
        assert!(dante.stop().is_none(), "nothing ran");
        let bad = start("no name for Dante").err().unwrap();
        assert!(bad.to_string().contains("name"));
    }

    /// Two levels, one on each side.
    struct Levels;

    impl Process for Levels {
        fn process(&mut self, block: &mut Block<'_>) {
            block.output(0).fill(0.5);
            block.output(1).fill(-0.25);
        }
    }

    /// Two slots after those of the real devices, and what keeps them for this run: the same test can run beside it.
    fn free_pair() -> (u16, File) {
        let take = |pair: u16| {
            let name = format!("vswitcher-dante-{pair}.lock");
            let lock = File::create(std::env::temp_dir().join(name)).ok()?;
            let is_free = |slot| slots::binds(Ipv4Addr::LOCALHOST, &slots::slot(slot).0);
            let is_ours = lock.try_lock().is_ok() && is_free(pair) && is_free(pair + 1);
            is_ours.then_some((pair, lock))
        };
        let mut pairs = (16..32).step_by(2);
        pairs.find_map(take).expect("no two slots are free")
    }

    /// Two real devices of this computer: the one of a strih hears the other.
    #[test]
    fn what_another_device_sends_is_on_the_tape() {
        let dir = tempdir().unwrap();
        let (pair, _lock) = free_pair();
        let name = format!("vswitcher-sends-{pair}");
        let (ports, process) = slots::slot(pair);
        let sends = Config::new(&name, dir.path().join("sends.toml"))
            .tx(["L", "R"])
            .sample_rate(96_000)
            .work_margin_ns(12_000_000)
            .ports(ports)
            .process_id(process);
        let map = Map {
            rx: Vec::new(),
            tx: vec![0, 1],
        };
        let place = Place::Ip(Ipv4Addr::LOCALHOST);
        let sender = Link::start_on(&sends, &place, map, Levels, Clock::System).unwrap();

        let hears = setup(&format!("vswitcher-hears-{pair}"), pair + 1, dir.path());
        let hears = config(hears)
            .subscribe(1, "L", &name)
            .subscribe(2, "R", &name);
        let tape = Arc::<Tape>::default();
        let dante = Taped::start_on(hears, place, Arc::clone(&tape), Clock::System);
        let mut ears: Box<dyn Ears> = Box::new(dante.unwrap());
        let end = Instant::now() + Duration::from_secs(20);
        let wait = |what: &str| {
            assert!(Instant::now() < end, "{what}");
            thread::sleep(Duration::from_millis(20));
        };
        while ears.signal() != Signal::Ok {
            wait("no sound comes");
        }
        let is_whole =
            |[left, right]: [f32; 2]| (left - 0.5).abs() < 1e-3 && (right + 0.25).abs() < 1e-3;
        let (_, mut at) = tape.since(0);
        loop {
            let (heard, next) = tape.since(at);
            if !heard.is_empty() && heard.into_iter().all(is_whole) {
                break;
            }
            at = next;
            wait("it is another sound");
        }
        assert!(ears.counts().unwrap().packets > 0);
        sender.stop();
        while ears.signal() != Signal::Lost {
            wait("nobody says that it ended");
        }
    }
}
