//! What happens to the program pictures is counted.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use camera_box_jxs::jxs_send::LinkConfig;
use rig_core::slots::{Slot, Ticks};
use vs_engine::{Output, Sent};
use vs_gpu::{Picture, Size};

use crate::common::*;

const SIZE: Size = Size {
    width: WIDTH,
    height: HEIGHT,
};
const LONG: Duration = Duration::from_secs(20);

#[test]
fn every_picture_is_taken_dropped_or_has_no_link() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut output = Output::start(link(target, 100), grid(), SIZE, 0).unwrap();
    assert_eq!(output.sent(), Sent::default());
    let bytes = vec![128; SIZE.bytes()];
    let picture = SIZE.split(&bytes).unwrap();
    let half = Size {
        height: HEIGHT / 2,
        ..SIZE
    };
    let wrong = half.split(&bytes[..half.bytes()]).unwrap();
    let start = grid().slot_at(Ticks::now());

    // The link starts in the background.
    let end = Instant::now() + LONG;
    let mut slot = start;
    while output.sent().taken == 0 {
        assert!(Instant::now() < end, "{:?}", output.sent());
        slot = slot.next();
        output.send(slot, &picture);
    }
    let first = slot;
    let no_link = first.0 - start.0 - 1;
    let sent = |taken, dropped| Sent {
        taken,
        dropped,
        no_link,
    };
    assert_eq!(output.sent(), sent(1, 0));
    assert!(!output.is_lost());
    output.send(slot.next(), &wrong);
    output.send(slot.next(), &wrong);
    assert_eq!(output.sent(), sent(1, 2));
    output.send(slot.next(), &picture);
    assert_eq!(output.sent(), sent(2, 2));

    // The stamp is the start of the slot.
    let frame = viewer.poll(LONG).unwrap().expect("no program");
    assert_eq!(frame.timecode_100ns, grid().start_of(first));
}

#[test]
fn a_program_that_waits_has_the_stamp_of_the_slot_in_which_it_leaves() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut output = Output::start(link(target, 100), grid(), SIZE, 2).unwrap();
    let colours = vec![128; SIZE.bytes() / 2];
    let mut ticks = Ticks::new(grid());
    let end = Instant::now() + LONG;
    let mut made = Vec::new();
    let mut seen = 0;
    while seen < 30 {
        assert!(Instant::now() < end, "{seen}, {:?}", output.sent());
        let slot = ticks.wait().slot;
        // Some slots have no program.
        if slot.0.is_multiple_of(7) {
            continue;
        }
        made.push(slot);
        let y = vec![grey(slot); SIZE.bytes() / 2];
        let (u, v) = colours.split_at(colours.len() / 2);
        output.send(slot, &Picture { y: &y, u, v });
        let counted = output.sent();
        let gone = made.len().saturating_sub(2) as u64;
        assert_eq!(counted.taken + counted.dropped + counted.no_link, gone);
        while let Some(frame) = viewer.poll(Duration::ZERO).unwrap() {
            let left = grid().slot_at(frame.timecode_100ns);
            let at = made.iter().position(|slot| *slot == left);
            let waited = left.0 - made[at.expect("no such slot") - 2].0;
            assert_eq!(age(frame.planes.y()[0], left), Some(waited));
            seen += 1;
        }
    }
}

#[test]
fn a_link_that_takes_nothing_is_told_and_started_anew() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut output = Output::start(link(target, 100), grid(), SIZE, 0).unwrap();
    let bytes = vec![128; SIZE.bytes()];
    let picture = SIZE.split(&bytes).unwrap();
    let half = Size {
        height: HEIGHT / 2,
        ..SIZE
    };
    let wrong = half.split(&bytes[..half.bytes()]).unwrap();
    // Every link sends from a port of its own.
    let mut other_link_than = |old: Option<SocketAddr>, output: &mut Output| {
        let mut ticks = Ticks::new(grid());
        let end = Instant::now() + LONG;
        while viewer.sender().is_none() || viewer.sender() == old {
            assert!(Instant::now() < end, "{:?}", output.sent());
            output.send(ticks.wait().slot, &picture);
            viewer.poll(Duration::ZERO).unwrap();
        }
        viewer.sender()
    };
    let first = other_link_than(None, &mut output);
    assert!(!output.is_lost());
    // The link tells its quality every five seconds.
    assert_eq!(output.bits(), None);
    let mut ticks = Ticks::new(grid());
    let end = Instant::now() + LONG;
    while output.bits().is_none() {
        assert!(Instant::now() < end, "{:?}", output.sent());
        output.send(ticks.wait().slot, &picture);
    }
    assert_eq!(output.bits(), Some(4));
    let before = output.sent().dropped;
    assert_eq!(output.renewed(), 0);
    // Three seconds, in which no picture is taken.
    for _ in 0..89 {
        output.send(Slot(1), &wrong);
    }
    assert!(!output.is_lost());
    output.send(Slot(1), &wrong);
    assert!(output.is_lost());
    assert_eq!(output.sent().dropped, before + 90);

    other_link_than(first, &mut output);
    assert!(!output.is_lost());
    assert_eq!(output.bits(), None, "of the link before");
    assert_eq!(output.renewed(), 1);
}

#[test]
fn a_target_that_is_not_there_holds_nothing_up() {
    let config = LinkConfig {
        target: "no-such-box.invalid:7100".into(),
        ..link(free_port(), 100)
    };
    let mut output = Output::start(config, grid(), SIZE, 0).unwrap();
    let bytes = vec![128; SIZE.bytes()];
    for slot in 0..3 {
        output.send(Slot(slot), &SIZE.split(&bytes).unwrap());
    }
    let no_link = 3;
    assert_eq!(
        output.sent(),
        Sent {
            no_link,
            ..Sent::default()
        }
    );
}

/// Sends the program and says after how many seconds it was lost, if it was within ten, and in how many bits a
/// pixel it went at the end.
fn lost_after(target: SocketAddr, mut viewer: Option<JxsReceiver>) -> (Option<u64>, Option<u32>) {
    let mut output = Output::start(link(target, 100), grid(), SIZE, 0).unwrap();
    let bytes = vec![128; SIZE.bytes()];
    let mut ticks = Ticks::new(grid());
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        output.send(ticks.wait().slot, &SIZE.split(&bytes).unwrap());
        if let Some(viewer) = &mut viewer {
            viewer.poll(Duration::ZERO).unwrap();
        }
        if output.is_lost() {
            return (Some(start.elapsed().as_secs()), output.bits());
        }
    }
    (None, output.bits())
}

#[test]
fn a_program_that_somebody_takes_is_not_lost() {
    let target = free_port();
    let viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    assert_eq!(lost_after(target, Some(viewer)), (None, Some(4)));
}

#[test]
fn a_program_that_nobody_takes_is_lost() {
    // The link counts for five seconds what it hears from the other end.
    let (after, bits) = lost_after(free_port(), None);
    let after = after.expect("nobody noticed");
    assert!((3..9).contains(&after), "{after} s");
    assert_eq!(bits, None);
}
