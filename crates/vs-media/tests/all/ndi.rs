use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use rig_core::slots::{Grid, Slot};
use tempfile::{TempDir, tempdir};
use vs_api::{Command, NdiArgs, NdiOutput, NdiSetting, RecordingArgs, Signal, State, Switch};
use vs_media::{Deaf, Media, Setup, place};

use crate::air::{Pretend, Sent, Sky, look};
use crate::log::Log;
use crate::pretend;
use crate::sound::{hum, value};
use crate::vswitcher::{LIMIT, Vswitcher};

/// How much later than it comes the sound belongs to the picture, on a strih that begins.
const DELAY_MS: i64 = 64;

/// The names of the outputs that every strih has, and the ports on which receivers know them.
const KNOWN: [(&str, u16); 5] = [
    ("2ME PGM", 5961),
    ("interkom", 5962),
    ("MULTIVIEW", 5963),
    ("Grading", 5964),
    ("2ME PVW", 5965),
];

/// The outputs, and what is around them.
struct Studio {
    vswitcher: Vswitcher,
    card: pretend::Pretend,
    air: Pretend,
    media: Option<Media>,
    ends: Arc<AtomicBool>,
    _folder: TempDir,
}

impl Studio {
    fn open() -> Self {
        Self::open_with(Vswitcher::start(), Pretend::default())
    }

    /// All outputs are on from the beginning.
    fn open_full(air: Pretend) -> Self {
        let vswitcher = Vswitcher::start();
        for output in ["crew", "grading", "multiview", "preview", "program"] {
            turn(&vswitcher, output, true);
        }
        Self::open_with(vswitcher, air)
    }

    fn open_with(vswitcher: Vswitcher, air: Pretend) -> Self {
        let (ends, folder) = (Arc::default(), tempdir().unwrap());
        let setup = Setup {
            memory: None,
            vswitcher: vswitcher.address.to_string(),
            folder: folder.path().into(),
            program_hours: 0,
            keep_free_gb: 0,
            rate: 30.try_into().unwrap(),
        };
        let card = pretend::Pretend::default();
        let media = Media::start(
            setup,
            Arc::new(card.clone()),
            air.air(),
            hum(&ends, Duration::from_millis(2)),
            Deaf,
        );
        let media = media.unwrap();
        vswitcher.wait("the recorder", |state| state.recorder.disk);
        Self {
            vswitcher,
            card,
            air,
            media: Some(media),
            ends,
            _folder: folder,
        }
    }

    /// Waits until all five are in the network and something is so there. Each has to be on its port.
    fn all_in_place(&self, what: &str, is_so: impl Fn(&Sky) -> bool) {
        let sky = (self.air).wait(what, |sky| sky.ports.len() == 5 && is_so(sky));
        assert_eq!(sky.ports, in_place(&KNOWN), "{what}");
    }

    fn turn(&self, output: &str, on: bool) {
        turn(&self.vswitcher, output, on);
    }

    /// Until what is told of it is newer than that.
    fn turn_off_and_on(&self, output: &str) {
        self.turn(output, false);
        self.told(output, Signal::Off, 0);
        self.turn(output, true);
        // It is told every second.
        sleep(Duration::from_millis(2500));
    }

    /// Changes the outputs in the settings.
    fn change(&self, change: impl FnOnce(&mut Vec<NdiSetting>)) {
        let mut settings = self.vswitcher.settings();
        change(settings.ndi.as_mut().unwrap());
        self.vswitcher.set(settings);
    }

    /// Waits until this is told of an output.
    fn told(&self, output: &str, signal: Signal, receivers: u32) {
        let what = format!("{output} {signal:?} {receivers}");
        self.vswitcher.wait(&what, |state| {
            let NdiOutput {
                signal: is,
                receivers: take,
                ..
            } = &state.ndi[output];
            ((*is, *take) == (signal, receivers)).then_some(())
        });
    }

    /// Waits until so many more pictures of this source went out under a name. Gives what was sent there.
    fn shows(&self, name: &str, show: Option<&str>, count: usize) -> Sent {
        let show = show.map(look);
        let of = |sent: Option<&Sent>| {
            sent.map_or(0, |sent| {
                sent.pictures.iter().filter(|it| it.1 == show).count()
            })
        };
        let before = of(self.air.sky().sent.get(name));
        let sky = self.air.wait(&format!("{show:?} in {name}"), |sky| {
            of(sky.sent.get(name)) >= before + count
        });
        sky.sent[name].clone()
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.ends.store(true, Ordering::Relaxed);
    }
}

fn in_place(known: &[(&str, u16)]) -> BTreeMap<String, u16> {
    known
        .iter()
        .map(|(name, port)| ((*name).into(), *port))
        .collect()
}

pub fn turn(vswitcher: &Vswitcher, output: &str, on: bool) {
    vswitcher.command(Command::Ndi(NdiArgs {
        output: output.into(),
        on: Switch::Set(on),
    }));
}

fn slots(times: impl Iterator<Item = i64>) -> Vec<Slot> {
    let grid = Grid::new(30.try_into().unwrap());
    times
        .map(|time| {
            let slot = grid.slot_of_stamp((time / 100) as u64);
            assert_eq!(grid.start_ns(slot), time, "it is off the grid");
            slot
        })
        .collect()
}

/// Whether the sound of every slot is there once and in its order.
fn is_whole(sent: &Sent) -> bool {
    let sounds = slots(sent.sounds.iter().map(|it| it.0));
    let is_next = |two: &[Slot]| two[1] == two[0].next();
    sounds.len() > 30 && sounds.windows(2).all(is_next)
}

/// Whether it is the sound that came so many ms before the picture of its time.
fn is_delayed((time, planes): &(i64, Vec<f32>), ms: i64) -> bool {
    let from = place(*time).strict_add_signed(-ms * 48);
    let left = (from..from + 1600).map(value);
    let right = (from..from + 1600).map(|place| -value(place));
    planes.iter().copied().eq(left.chain(right))
}

fn no_alert(state: &State) -> Option<()> {
    state.alerts.is_empty().then_some(())
}

#[test]
fn a_view_is_in_the_network_while_it_is_on_and_taken_while_somebody_wants_it() {
    let studio = Studio::open();
    assert_eq!(studio.air.sky().begun.len(), 0, "all of them begin off");
    studio.turn("multiview", true);
    studio
        .air
        .wait("the name", |sky| sky.names == ["MULTIVIEW"]);
    studio.told("multiview", Signal::Ok, 0);
    assert_eq!(studio.air.sky().asked, 0, "nobody wants it yet");

    studio.air.set(|sky| sky.receivers = 2);
    let sent = studio.shows("MULTIVIEW", Some("multiview"), 20);
    studio.told("multiview", Signal::Ok, 2);
    let slots = slots(sent.pictures.iter().map(|it| it.0));
    // A busy computer leaves one out now and then, but none goes out twice.
    let is_later = |two: &[Slot]| two[1] > two[0];
    assert!(slots.windows(2).all(is_later), "{slots:?}");
    assert_eq!(sent.sounds.len(), 0, "only the program has sound");
    let sky = studio.air.sky();
    assert_eq!((sky.asked, sky.feeds.len()), (1, 1));

    studio.air.set(|sky| sky.receivers = 0);
    studio
        .air
        .wait("the end of the pictures", |sky| sky.feeds.is_empty());
    studio.told("multiview", Signal::Ok, 0);
    studio.turn("multiview", false);
    studio
        .air
        .wait("the end of the name", |sky| sky.names.is_empty());
    studio.told("multiview", Signal::Off, 0);
    studio.vswitcher.wait("no alert", no_alert);
}

/// A receiver goes back to the port that it remembers.
#[test]
fn every_output_is_on_the_port_that_the_receivers_know() {
    let studio = Studio::open_full(Pretend::default());
    studio.all_in_place("the start", |_| true);
}

#[test]
fn outputs_that_are_turned_on_together_have_their_ports() {
    let studio = Studio::open();
    for _ in 0..5 {
        studio.change(|ndi| ndi.iter_mut().for_each(|output| output.on = true));
        studio.all_in_place("all of them", |_| true);
        studio.change(|ndi| ndi.iter_mut().for_each(|output| output.on = false));
        (studio.air).wait("their end", |sky| sky.names.is_empty());
    }
}

#[test]
fn the_program_keeps_its_port_when_it_fails_once() {
    let air = Pretend::default();
    air.set(|sky| sky.refused = Some(("2ME PGM", 1)));
    let studio = Studio::open_full(air);
    studio.all_in_place("one failure", |sky| sky.refused == Some(("2ME PGM", 0)));
}

#[test]
fn a_change_while_the_program_rests_does_not_cost_it_its_port() {
    let air = Pretend::default();
    air.set(|sky| sky.refused = Some(("2ME PGM", 9)));
    let studio = Studio::open_full(air);
    let has_failed_once = |sky: &Sky| sky.refused == Some(("2ME PGM", 8));
    (studio.air).wait("the first failure", has_failed_once);
    let mut settings = studio.vswitcher.settings();
    settings.sound_delay_ms = Some(40);
    studio.vswitcher.set(settings);
    sleep(Duration::from_millis(500));
    assert!(has_failed_once(&studio.air.sky()), "it did not rest");
    studio.air.set(|sky| sky.refused = None);
    studio.all_in_place("the second try", |_| true);
}

#[test]
fn every_output_keeps_its_port_when_the_network_changes() {
    let start = Instant::now();
    let studio = Studio::open_full(Pretend::default());
    studio.all_in_place("the start", |_| true);
    for network in 1..=3 {
        studio.air.set(|sky| sky.network = network);
        studio.all_in_place("another network", |sky| sky.moves == 5 * network);
    }
    let looks = studio.air.sky().looks;
    let most = 5 * (start.elapsed().as_secs() / 2 + 1);
    assert!(looks as u64 <= most, "{looks}, one every 2 s is enough");
}

#[test]
fn an_output_that_comes_into_the_network_does_not_hold_up_the_others() {
    let studio = Studio::open();
    (studio.air).set(|sky| (sky.receivers, sky.is_long) = (1, Some("MULTIVIEW")));
    studio.turn("program", true);
    studio.shows("2ME PGM", Some("program"), 5);
    studio.turn("multiview", true);
    (studio.air).wait("its beginning", |sky| sky.is_long.is_none());
    let sent = studio.shows("2ME PGM", Some("program"), 75);
    assert!(
        !studio.air.sky().ports.contains_key("MULTIVIEW"),
        "too soon"
    );
    let times: Vec<_> = sent.pictures.iter().map(|it| it.0).collect();
    let longest = times.windows(2).map(|two| two[1] - two[0]).max();
    assert!(longest < Some(500_000_000), "{longest:?}");
    studio.shows("MULTIVIEW", Some("multiview"), 1);
}

#[test]
fn an_output_that_does_not_get_into_another_network_at_once_keeps_its_port() {
    let studio = Studio::open_full(Pretend::default());
    studio.all_in_place("the start", |_| true);
    (studio.air).set(|sky| (sky.refused, sky.network) = (Some(("2ME PGM", 1)), 1));
    // It begins anew, and the others move.
    let is_over = |sky: &Sky| (sky.begun.len(), sky.moves) == (6, 5);
    studio.all_in_place("another network", is_over);
}

#[test]
fn an_output_that_breaks_while_the_network_changes_keeps_its_port() {
    let studio = Studio::open_full(Pretend::default());
    studio.air.set(|sky| sky.receivers = 1);
    studio.shows("2ME PGM", Some("program"), 5);
    studio.air.set(|sky| sky.mutes = Some("no room for it"));
    studio.air.wait("the failure", |sky| sky.mutes.is_none());
    studio.air.set(|sky| sky.network = 1);
    studio.all_in_place("another network", |sky| sky.moves == 5);
    assert_eq!(studio.air.sky().begun.len(), 5, "nobody began anew");
}

#[test]
fn an_output_with_another_name_keeps_its_port_while_another_one_comes_back() {
    let studio = Studio::open_full(Pretend::default());
    studio.all_in_place("the start", |_| true);
    (studio.air).set(|sky| (sky.is_long, sky.network) = (Some("interkom"), 1));
    (studio.air).wait("its way back", |sky| sky.is_long.is_none());
    studio.change(|all| all.iter_mut().find(|it| it.id == "program").unwrap().name = "PGM".into());
    let sky = (studio.air).wait("all of them", |sky| {
        sky.ports.len() == 5 && sky.ports.contains_key("PGM") && sky.moves >= 4
    });
    assert_eq!(
        sky.ports,
        in_place(&[&[("PGM", 5961)], &KNOWN[1..]].concat())
    );
}

#[test]
fn an_output_that_is_removed_leaves_its_port_to_nobody_who_just_comes_back() {
    let studio = Studio::open_full(Pretend::default());
    studio.all_in_place("the start", |_| true);
    (studio.air).set(|sky| (sky.is_long, sky.network) = (Some("interkom"), 1));
    (studio.air).wait("its way back", |sky| sky.is_long.is_none());
    studio.change(|all| all.retain(|it| it.id != "program"));
    let sky = (studio.air).wait("both", |sky| {
        !sky.ports.contains_key("2ME PGM") && sky.ports.contains_key("interkom")
    });
    assert_eq!(sky.ports["interkom"], 5962);
}

#[test]
fn an_output_that_waits_for_another_one_is_told_to_be_away() {
    let air = Pretend::default();
    air.set(|sky| sky.refused = Some(("2ME PGM", u32::MAX)));
    let studio = Studio::open_full(air);
    studio.told("crew", Signal::Lost, 0);
    studio.told("crew", Signal::Ok, 0);
}

#[test]
fn an_output_that_had_to_wait_begins_without_black() {
    let air = Pretend::default();
    air.set(|sky| {
        sky.refused = Some(("2ME PGM", 1));
        sky.receivers = 1;
        sky.first_after = Duration::from_millis(200);
    });
    let studio = Studio::open_full(air);
    let sent = studio.shows("interkom", Some("crew"), 5);
    let is_black = |(_, shows): &(i64, Option<u8>)| shows.is_none();
    assert!(
        !sent.pictures.iter().any(is_black),
        "nothing was wrong with it"
    );
}

#[test]
fn after_a_long_failure_of_the_network_every_output_has_its_port() {
    let air = Pretend::default();
    air.set(|sky| sky.refuses = Some("no network"));
    let studio = Studio::open_full(air);
    sleep(Duration::from_secs(8));
    // The program needs one time more than all others.
    (studio.air).set(|sky| (sky.refuses, sky.refused) = (None, Some(("2ME PGM", 1))));
    studio.all_in_place("the network", |_| true);
}

#[test]
fn another_name_while_it_rests_does_not_cost_the_program_its_port() {
    let air = Pretend::default();
    air.set(|sky| sky.refused = Some(("2ME PGM", 9)));
    let studio = Studio::open_full(air);
    (studio.air).wait("the failure", |sky| sky.refused < Some(("2ME PGM", 9)));
    studio.change(|all| all.iter_mut().find(|it| it.id == "program").unwrap().name = "PGM".into());
    let sky = (studio.air).wait("all of them", |sky| sky.ports.len() == 5);
    assert_eq!(
        sky.ports,
        in_place(&[&[("PGM", 5961)], &KNOWN[1..]].concat())
    );
}

#[test]
fn an_output_that_never_gets_into_the_network_holds_up_the_others_only_once() {
    let air = Pretend::default();
    air.set(|sky| sky.refused = Some(("2ME PGM", u32::MAX)));
    let studio = Studio::open_full(air);
    (studio.air).wait("the others", |sky| sky.ports.len() == 4);
    for network in 1..=2 {
        let start = Instant::now();
        studio.air.set(|sky| sky.network = network);
        (studio.air).wait("another network", |sky| sky.moves == 4 * network);
        // They look every 2 s.
        let long = start.elapsed();
        assert!(long < Duration::from_millis(2800), "{long:?}");
    }
}

/// The library left the network, and then it is the old one again: for the library nothing changed.
#[test]
fn an_output_comes_back_also_when_the_network_does() {
    let studio = Studio::open();
    studio.turn("program", true);
    studio.told("program", Signal::Ok, 0);
    (studio.air).set(|sky| (sky.refused, sky.network) = (Some(("2ME PGM", 1)), 1));
    studio.vswitcher.alert("NDI výstup 2ME PGM nejde");
    studio.air.set(|sky| sky.network = 0);
    studio.told("program", Signal::Ok, 0);
    assert_eq!(studio.air.sky().ports, in_place(&KNOWN[..1]));
}

#[test]
fn an_output_that_is_out_of_the_network_is_never_told_to_be_well() {
    let studio = Studio::open();
    let both = ["program", "crew"];
    for output in both {
        studio.turn(output, true);
        studio.told(output, Signal::Ok, 0);
    }
    (studio.air).set(|sky| (sky.refuses, sky.network) = (Some("no room"), 1));
    (studio.air).wait("the end of both", |sky| sky.ports.is_empty());
    for output in both {
        studio.told(output, Signal::Lost, 0);
    }
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        let told = studio.vswitcher.state().ndi;
        assert_eq!(both.map(|output| told[output].signal), [Signal::Lost; 2]);
        sleep(Duration::from_millis(3));
    }
}

#[test]
fn another_output_with_the_program_comes_after_those_that_every_strih_has() {
    let vswitcher = Vswitcher::start();
    let mut settings = vswitcher.settings();
    let ndi = settings.ndi.as_mut().unwrap();
    ndi.iter_mut().for_each(|output| output.on = true);
    ndi.push(NdiSetting {
        id: "backup".into(),
        name: "Backup".into(),
        show: "program".into(),
        on: true,
    });
    vswitcher.set(settings);
    let studio = Studio::open_with(vswitcher, Pretend::default());
    let sky = (studio.air).wait("all of them", |sky| sky.ports.len() == 6);
    let known = [&KNOWN[..], &[("Backup", 5966)]].concat();
    assert_eq!(sky.ports, in_place(&known));
}

#[test]
fn an_output_that_cannot_come_into_the_network_does_not_hold_up_the_others() {
    let air = Pretend::default();
    air.set(|sky| sky.refused = Some(("2ME PGM", u32::MAX)));
    let studio = Studio::open_full(air);
    let sky = (studio.air).wait("the others", |sky| sky.ports.len() == 4);
    let others = KNOWN[1..].iter().map(|(name, _)| *name);
    let ports: Vec<_> = others.map(|name| sky.ports[name]).collect();
    assert!(ports.is_sorted(), "{ports:?}");
    studio.told("program", Signal::Lost, 0);
    studio.air.set(|sky| sky.refused = None);
    studio.told("program", Signal::Ok, 0);
}

#[test]
fn the_program_has_its_sound_with_it() {
    let mut studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    let sent = studio.shows("2ME PGM", Some("program"), 40);
    assert!(is_whole(&sent));
    for sound in &sent.sounds {
        assert!(is_delayed(sound, DELAY_MS), "{}", sound.0);
    }
    studio.media.take().unwrap().stop();
    assert_eq!(studio.air.sky().names.len(), 0, "it ends with the program");
}

#[test]
fn a_card_that_hangs_does_not_hold_up_the_sound() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    studio.shows("2ME PGM", Some("program"), 5);
    let of = |sky: &Sky| {
        let sent = &sky.sent["2ME PGM"];
        (sent.pictures.len(), sent.sounds.len())
    };
    studio
        .air
        .set(|sky| sky.hangs = Some(Duration::from_millis(2500)));
    studio
        .air
        .wait("the picture that hangs", |sky| sky.hangs.is_none());
    let (pictures, sounds) = of(&studio.air.sky());
    let sky = studio.air.wait("its sound", |sky| of(sky).1 >= sounds + 45);
    assert_eq!(of(&sky).0, pictures, "there was one more picture");
    assert!(is_whole(&studio.shows("2ME PGM", Some("program"), 5)));
}

/// Nobody would know of it: it cannot say so itself.
#[test]
fn an_output_that_stands_still_is_told_to_be_lost() {
    let log = Log::start();
    let studio = Studio::open_full(Pretend::default());
    studio.air.set(|sky| sky.receivers = 1);
    studio.told("multiview", Signal::Ok, 1);
    studio.air.set(|sky| sky.is_stuck = Some("MULTIVIEW"));
    studio.told("multiview", Signal::Lost, 0);
    studio.told("program", Signal::Ok, 1);
    let still = "MULTIVIEW stands still";
    assert_eq!(log.lines_with(still).len(), 1);

    // It is still in there.
    studio.turn_off_and_on("multiview");
    studio.told("multiview", Signal::Lost, 0);
    assert_eq!(log.lines_with("MULTIVIEW goes on").len(), 0);

    studio.air.set(|sky| sky.is_stuck = None);
    studio.told("multiview", Signal::Ok, 1);
    let goes_on = "MULTIVIEW goes on";
    assert_eq!(log.lines_with(goes_on).len(), 1);
    assert_eq!(log.lines_with(still).len(), 1, "it is said once");
}

/// They come one after another, because each gets its port by that.
#[test]
fn an_output_that_waits_for_one_that_stands_still_does_not_go_on_by_itself() {
    let log = Log::start();
    let studio = Studio::open();
    studio.turn("crew", true);
    (studio.air).wait("its start", |sky| sky.names == ["interkom"]);
    studio.turn("crew", false);
    (studio.air).wait("its end", |sky| sky.names.is_empty());
    // It rests by now.
    sleep(Duration::from_millis(500));
    studio.air.set(|sky| sky.is_stuck = Some("2ME PGM"));
    studio.turn("program", true);
    studio.told("program", Signal::Lost, 0);
    studio.turn("crew", true);
    studio.told("crew", Signal::Lost, 0);
    studio.turn_off_and_on("crew");
    studio.told("crew", Signal::Lost, 0);
    assert_eq!(log.lines_with("interkom goes on").len(), 0);
    assert_eq!(log.lines_with("interkom stands still").len(), 1);

    studio.air.set(|sky| sky.is_stuck = None);
    studio.told("program", Signal::Ok, 0);
    studio.told("crew", Signal::Ok, 0);
}

#[test]
fn another_delay_leaves_no_sound_out_and_sends_none_twice() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    for delay in [31, 600, 31, -500, 0] {
        let mut settings = studio.vswitcher.settings();
        settings.sound_delay_ms = Some(delay);
        studio.vswitcher.set(settings);
        let sent = studio.shows("2ME PGM", Some("program"), 30);
        let (picture, _) = sent.pictures.last().unwrap();
        let (sound, _) = sent.sounds.last().unwrap();
        // No sound is for a time that is still to come. Two threads send them, so the picture of the last
        // slot can be on its way.
        let next = picture + 34_000_000;
        assert!(*sound <= next, "{delay}: {sound} {picture}");
        studio.air.wait("the sound of then", |sky| {
            let last = sky.sent["2ME PGM"].sounds.last().unwrap();
            is_delayed(last, delay.into())
        });
    }
    assert!(is_whole(&studio.shows("2ME PGM", Some("program"), 5)));
}

#[test]
fn black_goes_out_when_no_picture_comes_and_the_sound_goes_on() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    studio.shows("2ME PGM", Some("program"), 5);
    studio.air.set(|sky| sky.is_dark = true);
    let sent = studio.shows("2ME PGM", None, 30);
    studio.vswitcher.alert("NDI výstup 2ME PGM nejde");
    studio.told("program", Signal::Lost, 1);
    let of = |is_black: bool| {
        let those = sent.pictures.iter();
        let those = those.filter(|it| it.1.is_none() == is_black);
        slots(those.map(|it| it.0))
    };
    let (black, shown) = (of(true), of(false));
    let rest = black[0].0 - shown.last().unwrap().0;
    assert!(
        rest >= 29,
        "black after {rest} slots, and one second is short"
    );
    let passed = black.last().unwrap().0 - black[0].0;
    // It is a computer with other work, so not every picture is there, but they come as often as others.
    assert!((29..60).contains(&passed), "{passed}");
    assert!(is_whole(&sent));

    studio.air.set(|sky| sky.is_dark = false);
    studio.told("program", Signal::Ok, 1);
    studio.vswitcher.wait("the end of the alert", no_alert);
    let sky = studio.air.sky();
    assert_eq!((sky.asked, sky.begun.len()), (1, 1), "nothing began anew");
}

#[test]
fn a_camera_that_is_off_is_black_and_no_trouble() {
    let log = Log::start();
    let studio = Studio::open();
    studio
        .air
        .set(|sky| (sky.receivers, sky.is_dark) = (1, true));
    studio.change(|all| {
        let program = all.iter_mut().find(|it| it.id == "program").unwrap();
        (program.show, program.on) = ("cam5".into(), true);
    });
    // The engine offers none for a camera that is off and is to be recorded.
    let sources = studio.vswitcher.state().sources;
    let cam5 = sources.iter().find(|it| it.id.as_str() == "cam5").unwrap();
    assert_eq!(cam5.signal, Signal::Off);
    studio.shows("2ME PGM", None, 45);
    studio.told("program", Signal::Ok, 1);
    assert_eq!(no_alert(&studio.vswitcher.state()), Some(()));

    // What comes after it has as much time for its first picture as any other.
    studio.change(|all| {
        all.iter_mut().find(|it| it.id == "program").unwrap().show = "program".into()
    });
    studio.air.wait("another feed", |sky| sky.asked == 2);
    sleep(Duration::from_millis(150));
    studio.air.set(|sky| sky.is_dark = false);
    studio.shows("2ME PGM", Some("program"), 1);
    let told = log.lines_with("does not go out");
    assert!(told.is_empty(), "{told:#?}");
}

#[test]
fn a_missing_picture_is_told_although_the_settings_change_all_the_time() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    studio.shows("2ME PGM", Some("program"), 5);
    studio.air.set(|sky| sky.is_dark = true);
    let is_lost = |delay| {
        let mut settings = studio.vswitcher.settings();
        settings.sound_delay_ms = Some(delay);
        studio.vswitcher.set(settings);
        sleep(Duration::from_millis(300));
        studio.vswitcher.state().ndi["program"].signal == Signal::Lost
    };
    assert!((0..20).any(is_lost), "nobody was told in 6 s");
}

#[test]
fn a_picture_that_fails_is_tried_again_and_those_who_take_it_stay() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("crew", true);
    studio.shows("interkom", Some("crew"), 1);
    studio.air.set(|sky| sky.fails = Some("the card is away"));
    studio.shows("interkom", None, 30);
    studio.told("crew", Signal::Lost, 1);
    studio.air.wait("another try", |sky| sky.asked >= 3);
    // It is tried now and then, and black goes out in between.
    let sky = studio.air.sky();
    let black = sky.sent["interkom"].pictures.iter();
    let black = black.filter(|it| it.1.is_none()).count();
    assert!(black > 30 * (sky.asked - 2), "{black} {}", sky.asked);

    studio.air.set(|sky| sky.fails = None);
    studio.shows("interkom", Some("crew"), 1);
    studio.told("crew", Signal::Ok, 1);
    assert_eq!(studio.air.sky().begun, ["interkom"]);
}

#[test]
fn a_network_that_refuses_is_told_and_tried_again() {
    let studio = Studio::open();
    studio
        .air
        .set(|sky| sky.refuses = Some("there is no library"));
    studio.turn("grading", true);
    studio.vswitcher.alert("NDI výstup Grading nejde");
    studio.air.set(|sky| sky.refuses = None);
    studio.told("grading", Signal::Ok, 0);
    studio.vswitcher.wait("the end of the alert", no_alert);
    // One that breaks begins anew.
    studio.air.set(|sky| sky.panics = true);
    studio
        .air
        .wait("another beginning", |sky| sky.begun.len() == 2);
    studio.told("grading", Signal::Ok, 0);
    assert_eq!(studio.air.sky().names, ["Grading"]);
}

#[test]
fn an_output_can_change_while_it_goes_out() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    studio.turn("preview", true);
    studio.shows("2ME PGM", Some("program"), 5);
    studio.shows("2ME PVW", Some("preview"), 5);

    // Another picture under the same name: who takes it does not lose it.
    studio.change(|all| all.iter_mut().find(|it| it.id == "program").unwrap().show = "cam3".into());
    let sent = studio.shows("2ME PGM", Some("cam3"), 5);
    let sounds = sent.sounds.len();
    assert!(sounds > 0);
    let sent = studio.shows("2ME PGM", Some("cam3"), 5);
    assert_eq!(sent.sounds.len(), sounds, "a camera has no sound");
    assert_eq!(studio.air.sky().begun.len(), 2);

    // The two change their names with each other. NDI would give one of them another name if both had the
    // same one for a moment.
    studio.change(|all| {
        for it in all {
            match it.id.as_str() {
                "program" => it.name = "2ME PVW".into(),
                "preview" => it.name = "2ME PGM".into(),
                _ => {}
            }
        }
    });
    let start = Instant::now();
    let mut sky = studio.air.wait("both of them", |sky| sky.begun.len() == 4);
    let long = start.elapsed();
    assert!(long < Duration::from_secs(1), "one was gone for {long:?}");
    let ports = in_place(&[("2ME PVW", 5961), ("2ME PGM", 5962)]);
    assert_eq!(sky.ports, ports, "the picture stays on its port");
    studio.shows("2ME PVW", Some("cam3"), 5);
    studio.shows("2ME PGM", Some("preview"), 5);
    assert_eq!(no_alert(&studio.vswitcher.state()), Some(()));
    sky.names.sort();
    assert_eq!(sky.names, ["2ME PGM", "2ME PVW"]);
    assert!(!sky.is_mixed_up);

    // Another delay does not begin the pictures anew.
    let asked = studio.air.sky().asked;
    let mut settings = studio.vswitcher.settings();
    settings.sound_delay_ms = Some(40);
    studio.vswitcher.set(settings);
    studio.shows("2ME PGM", Some("preview"), 5);
    assert_eq!(studio.air.sky().asked, asked);
    studio.change(|all| all.retain(|it| it.id != "program"));
    studio
        .air
        .wait("the end of one", |sky| sky.names == ["2ME PGM"]);
    studio.shows("2ME PGM", Some("preview"), 5);
    studio.turn("preview", false);
    let is_over = |sky: &Sky| sky.names.is_empty() && sky.feeds.is_empty();
    studio.air.wait("the end of all", is_over);
}

#[test]
fn the_end_waits_for_an_output_that_was_going_already() {
    let mut studio = Studio::open();
    studio.turn("program", true);
    studio.air.wait("the name", |sky| sky.names == ["2ME PGM"]);
    studio.air.set(|sky| sky.is_slow = Some("2ME PGM"));
    studio.change(|all| all.retain(|it| it.id != "program"));
    let sky = studio.air.wait("its end", |sky| sky.is_slow.is_none());
    assert_eq!(sky.names.len(), 1, "it is still going");
    studio.media.take().unwrap().stop();
    assert_eq!(studio.air.sky().names.len(), 0);
}

#[test]
fn recordings_and_outputs_that_hang_have_one_time_to_end() {
    let mut studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    studio.shows("2ME PGM", Some("program"), 5);
    let hangs = Some(Duration::from_secs(30));
    studio.air.set(|sky| sky.hangs = hangs);
    (studio.air).wait("the picture that hangs", |sky| sky.hangs.is_none());
    // This one ends, but not at once.
    studio.air.set(|sky| sky.is_slow = Some("MULTIVIEW"));
    studio.turn("multiview", true);
    studio.shows("MULTIVIEW", Some("multiview"), 1);
    studio.card.set(|play| play.hangs = Some("the card hangs"));
    let record = Command::Recording(RecordingArgs { active: true });
    studio.vswitcher.command(record);
    let is_over = |_: &State| studio.card.play().hangs.is_none().then_some(());
    studio.vswitcher.wait("the recording that hangs", is_over);

    let start = Instant::now();
    studio.media.take().unwrap().stop();
    let long = start.elapsed();
    // The recording needs two of them.
    assert!(
        long < Duration::from_millis(9500),
        "8 s are for all: {long:?}"
    );
    assert_eq!(studio.air.sky().names, ["2ME PGM"]);
}

#[test]
fn the_log_says_every_change_once() {
    let log = Log::start();
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 3);
    studio.turn("program", true);
    studio.shows("2ME PGM", Some("program"), 5);
    studio.air.set(|sky| sky.is_dark = true);
    studio.shows("2ME PGM", None, 5);
    studio.air.set(|sky| sky.fails = Some("the card is away"));
    let asked = studio.air.sky().asked;
    studio
        .air
        .wait("two more tries", |sky| sky.asked >= asked + 2);
    studio
        .air
        .set(|sky| (sky.is_dark, sky.fails) = (false, None));
    studio.shows("2ME PGM", Some("program"), 5);
    let told = log.lines_with("2ME PGM");
    let expected = [
        "2ME PGM is in the network over NDI",
        "2ME PGM is on port 5961",
        "2ME PGM: 3 take it over NDI",
        "2ME PGM does not go out over NDI: no picture comes",
        "2ME PGM does not go out over NDI: the card is away",
        "2ME PGM goes out over NDI again",
    ];
    assert_eq!(told.len(), expected.len(), "{told:#?}");
    for (told, expected) in told.iter().zip(expected) {
        assert!(told.ends_with(expected), "{told}");
    }
}

#[test]
fn the_log_says_on_which_port_an_output_is_and_when_it_is_a_wrong_one() {
    let log = Log::start();
    let studio = Studio::open();
    let wrong =
        "2ME PGM is on port 5963 and not on 5961: some receivers show another output in its place";
    let says = |line: &str| {
        let end = Instant::now() + LIMIT;
        while log.lines_with(line).is_empty() {
            assert!(Instant::now() < end, "{line}");
            sleep(Duration::from_millis(5));
        }
    };
    studio.turn("program", true);
    says("2ME PGM is on port 5961");
    assert!(log.lines_with("and not on").is_empty());
    let foreign = [5961, 5962].into();
    (studio.air).set(|sky| (sky.foreign, sky.network) = (foreign, 1));
    says(wrong);
    studio.turn("multiview", true);
    says("MULTIVIEW is on port 5964 and not on 5963");
    sleep(Duration::from_millis(300));
    assert_eq!(log.lines_with("on port").len(), 3);
}

#[test]
fn a_sound_that_fails_begins_anew() {
    let studio = Studio::open();
    let first_after = Duration::from_millis(200);
    (studio.air).set(|sky| (sky.receivers, sky.first_after) = (1, first_after));
    studio.turn("program", true);
    studio.shows("2ME PGM", Some("program"), 5);
    studio.air.set(|sky| sky.mutes = Some("no room for it"));
    studio.vswitcher.alert("NDI výstup 2ME PGM nejde");
    let sounds = studio.air.sky().sent["2ME PGM"].sounds.len();
    studio.air.wait("more sound", |sky| {
        sky.sent["2ME PGM"].sounds.len() > sounds + 5
    });
    let sent = studio.shows("2ME PGM", Some("program"), 5);
    let is_black = |(_, shows): &(i64, Option<u8>)| shows.is_none();
    assert!(
        !sent.pictures.iter().any(is_black),
        "nothing was wrong with it"
    );
    studio.vswitcher.wait("the end of the alert", no_alert);
}
