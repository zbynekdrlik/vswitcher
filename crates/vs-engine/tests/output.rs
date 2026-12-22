//! What happens to the program pictures is counted.

mod common;

use std::time::{Duration, Instant};

use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use camera_box_jxs::jxs_send::LinkConfig;
use vs_engine::{Output, Sent, Slot, Ticks};
use vs_gpu::Size;

use common::*;

const SIZE: Size = Size {
    width: WIDTH,
    height: HEIGHT,
};
const LONG: Duration = Duration::from_secs(20);

#[test]
fn every_picture_is_taken_dropped_or_has_no_link() {
    let target = free_port();
    let mut viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut output = Output::start(link(target, 100), grid(), SIZE).unwrap();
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
fn a_link_that_takes_nothing_is_told_and_started_anew() {
    let target = free_port();
    let _viewer = JxsReceiver::bind(ReceiverConfig::new(target)).unwrap();
    let mut output = Output::start(link(target, 100), grid(), SIZE).unwrap();
    let bytes = vec![128; SIZE.bytes()];
    let picture = SIZE.split(&bytes).unwrap();
    let half = Size {
        height: HEIGHT / 2,
        ..SIZE
    };
    let wrong = half.split(&bytes[..half.bytes()]).unwrap();
    let mut slot = grid().slot_at(Ticks::now());
    let mut send_until_taken = |output: &mut Output| {
        let taken = output.sent().taken;
        let end = Instant::now() + LONG;
        while output.sent().taken == taken {
            assert!(Instant::now() < end, "{:?}", output.sent());
            slot = slot.next();
            output.send(slot, &picture);
        }
    };
    send_until_taken(&mut output);
    let before = output.sent();
    // Three seconds, in which no picture is taken.
    for _ in 0..89 {
        output.send(Slot(1), &wrong);
    }
    assert!(!output.is_lost());
    output.send(Slot(1), &wrong);
    assert!(output.is_lost());
    let now = output.sent();
    assert_eq!((now.dropped, now.no_link), (90, before.no_link));

    // The next pictures wait for the new link.
    send_until_taken(&mut output);
    assert!(!output.is_lost());
    assert!(output.sent().no_link > before.no_link, "it is the old link");
}

#[test]
fn a_target_that_is_not_there_holds_nothing_up() {
    let config = LinkConfig {
        target: "no-such-box.invalid:7100".into(),
        ..link(free_port(), 100)
    };
    let mut output = Output::start(config, grid(), SIZE).unwrap();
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
