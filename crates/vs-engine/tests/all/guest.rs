//! Pages and NDI sources: their pictures become layers on the grid, whatever happens to where they come from.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::bail;
use grid_source::Ending;
use rig_core::slots::{Slot, Ticks};
use vs_api::Signal;
use vs_engine::{Came, Fed, Feed, Guest, Mixing};
use vs_gpu::{Choice, Form, Layer, Layers, Plan, Setup, Size};
use vs_level::{Hearing, Sound};

use crate::common::{CardsRest, grid};

const SIZE: Size = Size {
    width: 8,
    height: 4,
};
const LONG: Duration = Duration::from_secs(20);

/// What the feed does at its next turn.
enum Step {
    /// A picture of this slot.
    Picture(Slot),
    /// A hundredth of a second of sound that is so loud on the left side.
    Sound(f32),
    /// Nothing. With it the step before is over for good.
    Nothing,
    Fail(&'static str),
    Break,
}

/// Where a test says what comes, and reads what the feed was told.
#[derive(Clone)]
struct Script {
    size: Size,
    steps: Arc<Mutex<VecDeque<Step>>>,
    told: Arc<Mutex<Vec<String>>>,
    /// Whether its sound is wanted.
    heard: Arc<Mutex<bool>>,
}

impl Script {
    fn then(&self, step: Step) {
        self.steps.lock().unwrap().push_back(step);
    }

    fn told(&self) -> Vec<String> {
        self.told.lock().unwrap().clone()
    }

    /// Waits until the feed was told this.
    fn until(&self, what: &str) {
        until(what, || self.told().iter().any(|told| told == what));
    }
}

impl Feed for Script {
    fn next(&mut self, address: &str, layers: &mut Layers) -> anyhow::Result<Option<Fed>> {
        let mut told = self.told.lock().unwrap();
        if told.last().is_none_or(|last| last != address) {
            told.push(address.to_owned());
        }
        drop(told);
        let step = self.steps.lock().unwrap().pop_front();
        match step {
            Some(Step::Picture(slot)) => {
                let size = self.size;
                let pixels = vec![255; size.bytes() * 2];
                let layer = layers.make(size, Form::Rgba, size.width as usize * 4, &pixels)?;
                Ok(Some(Fed::Picture(layer, grid().start_of(slot))))
            }
            Some(Step::Sound(left)) => {
                let samples = [left, 0.0].repeat(480);
                Ok(Some(Fed::Sound(Sound::of(48_000, 2, &samples))))
            }
            Some(Step::Fail(why)) => bail!(why),
            Some(Step::Break) => panic!("on purpose"),
            Some(Step::Nothing) => Ok(None),
            None => {
                sleep(Duration::from_millis(1));
                Ok(None)
            }
        }
    }

    fn be_heard(&mut self, is_it: bool) {
        *self.heard.lock().unwrap() = is_it;
    }

    fn leave(&mut self) {
        let mut told = self.told.lock().unwrap();
        if told.last().is_some_and(|last| last != "left") {
            told.push("left".into());
        }
    }
}

fn until(what: &str, mut is_true: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !is_true() {
        assert!(Instant::now() < end, "never: {what}");
        sleep(Duration::from_millis(1));
    }
}

fn mixing(size: Size, patience: Duration) -> Mixing {
    let setup = Setup {
        choice: Choice::Software,
        size,
        pictures: 4,
        layers: 4,
        slots: 2,
    };
    Mixing::start(setup, patience, Duration::from_millis(50)).unwrap()
}

fn guest(mixing: &Mixing, size: Size) -> (Guest, Script) {
    let script = Script {
        size,
        steps: Arc::default(),
        told: Arc::default(),
        heard: Arc::default(),
    };
    let feed = Box::new(script.clone());
    let guest = Guest::start(
        "bible".into(),
        grid(),
        mixing.shelf(),
        feed,
        LONG,
        Arc::new(Ending::new(LONG)),
    )
    .unwrap();
    (guest, script)
}

fn now() -> Slot {
    grid().slot_at(Ticks::now())
}

/// Waits for a picture in this slot. It is asked for once after it came.
fn picture(guest: &mut Guest, slot: Slot) -> Came<Layer> {
    let mut came = None;
    until("a picture", || {
        came = Some(guest.take(slot)).filter(|came| came.picture.is_some());
        came.is_some()
    });
    came.unwrap()
}

#[test]
fn a_picture_is_shown_from_its_slot_on() {
    let mixing = mixing(SIZE, LONG);
    let (mut guest, script) = guest(&mixing, SIZE);
    guest.follow("http://bible.example/");
    let slot = now();
    script.then(Step::Picture(slot));
    script.then(Step::Nothing);
    until("it is taken", || script.steps.lock().unwrap().is_empty());
    // It belongs to this slot, not to the one before.
    let early = guest.take(slot.back(1));
    assert!(early.picture.is_none());
    assert_eq!(early.signal, Signal::Off);
    let came = picture(&mut guest, slot);
    assert_eq!((came.source.as_str(), came.signal), ("bible", Signal::Ok));

    // A page that does not change paints five times a second, and nothing is wrong with it.
    for later in 1..30 {
        let came = guest.take(slot.later(later));
        assert!(came.picture.is_some());
        assert_eq!(came.signal, Signal::Ok, "after {later} slots");
    }
    // A second without a picture is no page that does not change. The last picture stays.
    let came = guest.take(slot.later(30));
    assert!(came.picture.is_some());
    assert_eq!(came.signal, Signal::Lost);
}

#[test]
fn another_address_begins_anew() {
    let mixing = mixing(SIZE, LONG);
    let (mut guest, script) = guest(&mixing, SIZE);
    // Nobody is asked before there is an address.
    sleep(Duration::from_millis(50));
    assert_eq!(script.told(), [""; 0]);
    guest.follow("first");
    script.then(Step::Picture(now()));
    picture(&mut guest, now().next());

    guest.follow("first");
    assert!(guest.take(now().next()).picture.is_some());
    guest.follow("second");
    let came = guest.take(now().next());
    assert!(came.picture.is_none(), "it is from the first address");
    assert_eq!(came.signal, Signal::Off);
    script.until("second");
    script.then(Step::Picture(now()));
    picture(&mut guest, now().next());

    guest.follow("");
    script.until("left");
    assert!(guest.take(now().next()).picture.is_none());
    assert_eq!(script.told(), ["first", "second", "left"]);
}

#[test]
fn it_goes_on_after_every_trouble() {
    let mixing = mixing(SIZE, LONG);
    let (mut guest, script) = guest(&mixing, SIZE);
    let start = Instant::now();
    guest.follow("here");
    for trouble in [Step::Fail("no such source"), Step::Break] {
        script.then(trouble);
        script.then(Step::Picture(now()));
    }
    until("both troubles are over", || {
        script.steps.lock().unwrap().is_empty()
    });
    picture(&mut guest, now().next());
    let rested = start.elapsed();
    assert!(rested > Duration::from_millis(1900), "only {rested:?}");
    // Everything is let go after each of them.
    assert_eq!(script.told(), ["here", "left", "here", "left", "here"]);
    // Another address does not wait until the last trouble is forgotten.
    script.then(Step::Fail("no such source"));
    until("it failed", || script.told().len() == 6);
    let start = Instant::now();
    guest.follow("there");
    script.until("there");
    assert!(start.elapsed() < Duration::from_millis(900));
}

#[test]
fn a_guest_that_is_gone_leaves_nothing_behind() {
    let mixing = mixing(SIZE, LONG);
    let (guest, script) = guest(&mixing, SIZE);
    guest.follow("here");
    script.until("here");
    assert_eq!(Arc::strong_count(&script.told), 2);
    drop(guest);
    assert_eq!(Arc::strong_count(&script.told), 1);
}

/// All guests and cameras of an engine end together, but not when only one of them was deleted.
#[test]
fn a_guest_that_was_deleted_ends_alone() {
    let mixing = mixing(SIZE, LONG);
    let ending = Arc::new(Ending::new(LONG));
    let start = |id: &str| {
        let script = Script {
            size: SIZE,
            steps: Arc::default(),
            told: Arc::default(),
            heard: Arc::default(),
        };
        let feed = Box::new(script.clone());
        let ending = Arc::clone(&ending);
        let guest = Guest::start(id.into(), grid(), mixing.shelf(), feed, LONG, ending);
        (guest.unwrap(), script)
    };
    let (deleted, its) = start("page-1");
    let (mut stays, script) = start("bible");
    deleted.follow("here");
    its.until("here");
    stays.follow("there");
    script.until("there");
    deleted.leave();
    until("it lets go", || Arc::strong_count(&its.told) == 1);
    script.then(Step::Picture(now().next()));
    picture(&mut stays, now().next());
    assert_eq!(Arc::strong_count(&script.told), 2);
}

/// The pictures of a card that was given up cannot be shown on the next one.
#[test]
fn after_a_failure_of_the_card_new_pictures_are_awaited() {
    let _end = CardsRest;
    let size = Size::FULL_HD;
    // Without any patience the card is given up soon.
    let mut mixing = mixing(size, Duration::ZERO);
    let (mut guest, script) = guest(&mixing, size);
    guest.follow("here");
    // A busy computer may be too late with one.
    let next = |guest: &mut Guest| {
        let mut came = guest.take(now().next());
        until("a picture", || {
            if script.steps.lock().unwrap().is_empty() {
                script.then(Step::Picture(now()));
            }
            came = guest.take(now().next());
            came.picture.is_some()
        });
        came
    };
    next(&mut guest);
    until("no more come", || script.steps.lock().unwrap().is_empty());

    let old = mixing.shelf().now();
    let black = vec![16; size.bytes()];
    let black = old.keep(&size.split(&black).unwrap()).unwrap();
    let mut slot = 0;
    let mut turn = |wanted: bool| {
        until("the other card", || {
            mixing.make(slot, Plan::cut(black.clone()), |_| {}).unwrap();
            slot += 1;
            mixing.has_card() == wanted
        });
    };
    turn(false);
    turn(true);
    let came = guest.take(now().next());
    assert!(came.picture.is_none(), "it is on the old card");
    assert_eq!(came.signal, Signal::Off);
    let layer = next(&mut guest).picture.unwrap();
    let new = mixing.shelf().now();
    assert!(new.has_layer(&layer) && !old.has_layer(&layer));
}

/// Only the stream is listened to. The operator sees whether its pictures come with sound.
#[test]
fn a_guest_is_heard_while_its_pictures_come() {
    let mixing = mixing(SIZE, LONG);
    let (mut guest, script) = guest(&mixing, SIZE);
    guest.follow("here");
    let next = |guest: &mut Guest, steps: Vec<Step>| {
        for step in steps {
            script.then(step);
        }
        script.then(Step::Nothing);
        until("it is taken", || script.steps.lock().unwrap().is_empty());
        guest.take(now().next());
        guest.heard()
    };
    let level = |heard| match heard {
        Some(Hearing::Level(channels)) => channels.map(|channel| channel.peak_db),
        other => panic!("{other:?}"),
    };
    let heard = next(&mut guest, vec![Step::Picture(now()), Step::Sound(1.0)]);
    assert_eq!(heard, None, "nobody wants to hear it");
    assert!(!*script.heard.lock().unwrap());

    guest.be_heard(true);
    until("it is told", || *script.heard.lock().unwrap());
    let heard = next(&mut guest, vec![Step::Picture(now())]);
    assert_eq!(level(heard), [-60.0, -60.0], "nothing yet");
    let heard = next(&mut guest, vec![Step::Sound(0.1), Step::Picture(now())]);
    assert_eq!(level(heard), [-20.0, -60.0]);
    // The same again and again changes nothing, and the pictures alone are not sound.
    guest.be_heard(true);
    let heard = next(&mut guest, Vec::new());
    assert_eq!(level(heard), [-20.0, -60.0]);
    let start = Instant::now();
    let nothing = loop {
        match next(&mut guest, vec![Step::Picture(now())]) {
            Some(Hearing::Level(_)) => assert!(start.elapsed() < LONG, "it is heard for ever"),
            other => break other,
        }
        sleep(Duration::from_millis(20));
    };
    assert_eq!(nothing, Some(Hearing::Nothing));
    let heard = next(&mut guest, vec![Step::Sound(0.1), Step::Picture(now())]);
    assert_eq!(level(heard), [-20.0, -60.0]);

    // Without pictures it is not the stream that is heard, and when they come back its sound may be behind them.
    let last = now();
    next(&mut guest, vec![Step::Picture(last), Step::Sound(0.1)]);
    until("it is lost", || {
        guest.take(now().next()).signal == Signal::Lost
    });
    assert_eq!(guest.heard(), None);
    // A second picture in the slot of the last one would not be shown.
    until("another slot", || now() > last);
    let heard = next(&mut guest, vec![Step::Picture(now())]);
    assert_eq!(level(heard), [-60.0, -60.0]);

    // So it is with pictures from elsewhere, and with a source that nobody listened to for a while.
    next(&mut guest, vec![Step::Sound(0.1)]);
    guest.follow("there");
    // Until then a picture is one from the other address.
    script.until("there");
    assert_eq!(
        level(next(&mut guest, vec![Step::Picture(now())])),
        [-60.0; 2]
    );
    next(&mut guest, vec![Step::Sound(0.1)]);
    guest.be_heard(false);
    assert_eq!(next(&mut guest, Vec::new()), None);
    guest.be_heard(true);
    assert_eq!(
        level(next(&mut guest, vec![Step::Picture(now())])),
        [-60.0; 2]
    );
}
