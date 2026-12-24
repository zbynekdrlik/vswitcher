//! The program goes on when the graphics card does not.

use std::thread;
use std::time::{Duration, Instant};

use vs_engine::{Mixing, cards_on_the_way};
use vs_gpu::{Choice, Kept, Picture, Plan, Setup, Share, Size};

use crate::common::CardsRest;

const AGAIN: Duration = Duration::from_millis(300);
const LONG: Duration = Duration::from_secs(20);

fn mixing(choice: Choice, patience: Duration) -> Mixing {
    let setup = Setup {
        choice,
        size: Size::FULL_HD,
        pictures: 8,
        layers: 0,
        slots: 2,
    };
    Mixing::start(setup, patience, AGAIN).unwrap()
}

fn grey(mixing: &Mixing, level: u8) -> Kept {
    let bytes = vec![level; Size::FULL_HD.bytes()];
    let picture = Size::FULL_HD.split(&bytes).unwrap();
    mixing.shelf().keep(&picture).unwrap()
}

/// Half of 40 and half of 60.
fn plan(mixing: &Mixing) -> Plan {
    Plan::fade(grey(mixing, 40), grey(mixing, 60), Share::of(1, 2))
}

/// Makes a slot and checks its picture.
fn make(mixing: &mut Mixing, slot: u64, plan: Plan) {
    let mut sent = 0;
    let check = |picture: &Picture| {
        sent += 1;
        let planes = [picture.y, picture.u, picture.v];
        assert!(planes.concat().iter().all(|byte| *byte == 50));
    };
    mixing.make(slot, plan, check).unwrap();
    assert_eq!(sent, 1);
}

#[test]
fn the_card_makes_the_program() {
    let mut mixing = mixing(Choice::Software, LONG);
    for slot in 0..5 {
        let plan = plan(&mixing);
        make(&mut mixing, slot, plan);
    }
    assert!(mixing.has_card());
    assert_eq!(mixing.by_processor(), 0);
}

#[test]
fn a_card_that_is_too_slow_is_replaced_and_opened_again() {
    // Without any patience a card is too slow, unless this thread itself is held up at the right moment.
    let _end = CardsRest;
    let mut mixing = mixing(Choice::Software, Duration::ZERO);
    let old = plan(&mixing);
    let mut slot = 0;
    let mut started = Instant::now();
    while mixing.has_card() {
        assert!(slot < 1000, "the card is never given up");
        started = Instant::now();
        make(&mut mixing, slot, old.clone());
        slot += 1;
    }
    // On a busy computer the slot that the processor made can last until the card is open.
    let is_on_the_way = cards_on_the_way() == 1;
    assert!(
        is_on_the_way || started.elapsed() >= AGAIN,
        "nobody opens it"
    );
    let by_card = slot - mixing.by_processor();
    assert!(
        mixing.by_processor() >= 3,
        "one or two late slots are not the end"
    );

    // The cameras still find places, and the program goes on until the card is back.
    while !mixing.has_card() {
        assert!(started.elapsed() < LONG, "the card does not come back");
        let plan = plan(&mixing);
        make(&mut mixing, slot, plan);
        slot += 1;
        thread::sleep(Duration::from_millis(10));
    }
    assert!(started.elapsed() >= AGAIN);
    // Only the slot in which the card came back may be made by it.
    let others = slot - by_card - mixing.by_processor();
    assert!(others <= 1, "{others}");

    // A camera that stopped long ago has its picture from the old card. That is not a failure of the new.
    for _ in 0..5 {
        make(&mut mixing, slot, old.clone());
        slot += 1;
    }
    assert!(mixing.has_card());
}

#[test]
fn it_starts_without_a_card() {
    let mut mixing = mixing(Choice::Named("no such card".into()), LONG);
    assert!(!mixing.has_card());
    let plan = plan(&mixing);
    make(&mut mixing, 0, plan);
    assert_eq!(mixing.by_processor(), 1);
}
