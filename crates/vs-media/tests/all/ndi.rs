//! What vswitcher wants of the outputs, and what it is told of them. How they go out is tested in `ndi-output` of
//! vstack.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use ndi_output::Slot;
use tempfile::{TempDir, tempdir};
use vs_api::{Command, NdiArgs, NdiOutput, NdiSetting, RecordingArgs, Signal, State, Switch};
use vs_media::{Deaf, Media, Setup, place};

use crate::air::{Pretend, Sent, Sky, grid, look};
use crate::pretend;
use crate::sound::{hum, value};
use crate::vswitcher::Vswitcher;

/// How much later than it comes the sound belongs to the picture, on a strih that begins.
const DELAY_MS: i64 = 64;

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
        Self::open_with(Vswitcher::start(), Duration::from_millis(2))
    }

    /// The sound comes to the tape `every` so often.
    fn open_with(vswitcher: Vswitcher, every: Duration) -> Self {
        let (ends, folder) = (Arc::default(), tempdir().unwrap());
        let setup = Setup {
            memory: None,
            vswitcher: vswitcher.address.to_string(),
            folder: folder.path().into(),
            program_hours: 0,
            keep_free_gb: 0,
            rate: 30.try_into().unwrap(),
            sound: None,
        };
        let (card, air) = (pretend::Pretend::default(), Pretend::default());
        let media = Media::start(
            setup,
            Arc::new(card.clone()),
            air.air(),
            hum(&ends, every),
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

    fn turn(&self, output: &str, on: bool) {
        turn(&self.vswitcher, output, on);
    }

    /// Changes one output in the settings.
    fn change(&self, output: &str, change: impl FnOnce(&mut NdiSetting)) {
        let mut settings = self.vswitcher.settings();
        let mut all = settings.ndi.as_mut().unwrap().iter_mut();
        change(all.find(|it| it.id == output).unwrap());
        self.vswitcher.set(settings);
    }

    fn delay(&self, ms: i32) {
        let mut settings = self.vswitcher.settings();
        settings.sound_delay_ms = Some(ms);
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

pub fn turn(vswitcher: &Vswitcher, output: &str, on: bool) {
    vswitcher.command(Command::Ndi(NdiArgs {
        output: output.into(),
        on: Switch::Set(on),
    }));
}

/// Whether the sound of every slot is there once and in its order.
fn is_whole(sent: &Sent) -> bool {
    let is_next = |two: &[(Slot, Vec<f32>)]| two[1].0 == two[0].0.next();
    sent.sounds.len() > 30 && sent.sounds.windows(2).all(is_next)
}

/// Whether all of it is the sound that came as much before its pictures as on a strih that begins.
fn has_its_delay(sent: &Sent) -> bool {
    sent.sounds.iter().all(|sound| is_delayed(sound, DELAY_MS))
}

/// Whether it is the sound that came so many ms before the picture of its slot.
fn is_delayed((slot, planes): &(Slot, Vec<f32>), ms: i64) -> bool {
    let from = place(grid().start_ns(*slot)).strict_add_signed(-ms * 48);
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
    assert!(studio.air.sky().ports.is_empty(), "all of them begin off");
    studio.turn("multiview", true);
    let is_there = |sky: &Sky| sky.ports.keys().eq(["MULTIVIEW"]);
    studio.air.wait("the name", is_there);
    studio.told("multiview", Signal::Ok, 0);
    assert_eq!(studio.air.sky().asked, 0, "nobody wants it yet");

    studio.air.set(|sky| sky.receivers = 2);
    let sent = studio.shows("MULTIVIEW", Some("multiview"), 20);
    studio.told("multiview", Signal::Ok, 2);
    assert!(sent.sounds.is_empty(), "only the program has sound");

    studio.air.set(|sky| sky.receivers = 0);
    let is_over = |sky: &Sky| sky.feeds.is_empty();
    studio.air.wait("the end of the pictures", is_over);
    studio.told("multiview", Signal::Ok, 0);
    studio.turn("multiview", false);
    let is_gone = |sky: &Sky| sky.ports.is_empty();
    studio.air.wait("the end of the name", is_gone);
    studio.told("multiview", Signal::Off, 0);
    studio.vswitcher.wait("no alert", no_alert);
}

/// A receiver goes back to the port that it remembers. One that only this strih has comes after them, also when it is
/// the first by its name.
#[test]
fn every_output_is_on_the_port_that_the_receivers_know() {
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
    let studio = Studio::open_with(vswitcher, Duration::from_millis(2));
    let sky = (studio.air).wait("all of them", |sky| sky.ports.len() == 6);
    let known = [
        ("2ME PGM", 5961),
        ("interkom", 5962),
        ("MULTIVIEW", 5963),
        ("Grading", 5964),
        ("2ME PVW", 5965),
        ("Backup", 5966),
    ];
    assert_eq!(
        sky.ports,
        known.map(|(name, port)| (name.into(), port)).into()
    );
}

#[test]
fn the_program_has_its_sound_with_it() {
    let mut studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    let sent = studio.shows("2ME PGM", Some("program"), 40);
    assert!(is_whole(&sent) && has_its_delay(&sent));
    studio.media.take().unwrap().stop();
    assert!(
        studio.air.sky().ports.is_empty(),
        "it ends with the program"
    );
}

/// On a busy computer the tape is filled later than usual.
#[test]
fn sound_that_comes_late_goes_out_whole() {
    let studio = Studio::open_with(Vswitcher::start(), Duration::from_millis(100));
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    let sent = studio.shows("2ME PGM", Some("program"), 60);
    assert!(is_whole(&sent) && has_its_delay(&sent));
}

/// Nothing changes in the settings meanwhile.
#[test]
fn an_output_that_broke_comes_back_by_itself() {
    let studio = Studio::open();
    studio.turn("multiview", true);
    studio.told("multiview", Signal::Ok, 0);
    studio
        .air
        .set(|sky| (sky.panics, sky.receivers) = (true, 1));
    studio.told("multiview", Signal::Ok, 1);
    let sky = studio.air.sky();
    assert!(!sky.panics, "it did not break");
    assert!(sky.ports.keys().eq(["MULTIVIEW"]));
}

#[test]
fn another_delay_leaves_no_sound_out_and_sends_none_twice() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    for delay in [31, 600, 31, -500, 0] {
        studio.delay(delay);
        studio.shows("2ME PGM", Some("program"), 30);
        studio.air.wait("the sound of then", |sky| {
            let last = sky.sent["2ME PGM"].sounds.last();
            last.is_some_and(|last| is_delayed(last, delay.into()))
        });
    }
    assert!(is_whole(&studio.shows("2ME PGM", Some("program"), 5)));
    assert_eq!(studio.air.sky().asked, 1, "the pictures began anew");
}

#[test]
fn a_camera_in_the_place_of_the_program_has_no_sound() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    assert!(is_whole(&studio.shows("2ME PGM", Some("program"), 40)));
    studio.change("program", |program| program.show = "cam3".into());
    let sounds = studio.shows("2ME PGM", Some("cam3"), 5).sounds.len();
    let sent = studio.shows("2ME PGM", Some("cam3"), 5);
    assert_eq!(sent.sounds.len(), sounds);
}

#[test]
fn an_output_without_pictures_is_told_to_be_lost_until_they_come_again() {
    let studio = Studio::open();
    studio.air.set(|sky| sky.receivers = 1);
    studio.turn("program", true);
    studio.shows("2ME PGM", Some("program"), 5);
    studio.air.set(|sky| sky.is_dark = true);
    studio.shows("2ME PGM", None, 5);
    studio.vswitcher.alert("NDI výstup 2ME PGM nejde");
    studio.told("program", Signal::Lost, 1);

    studio.air.set(|sky| sky.is_dark = false);
    studio.told("program", Signal::Ok, 1);
    studio.vswitcher.wait("the end of the alert", no_alert);
}

#[test]
fn a_camera_that_is_off_is_black_and_no_trouble() {
    let studio = Studio::open();
    let is_off = |sky: &mut Sky| (sky.receivers, sky.is_dark) = (1, true);
    studio.air.set(is_off);
    studio.change("program", |program| {
        (program.show, program.on) = ("cam5".into(), true);
    });
    // The engine offers none for a camera that is off and is to be recorded.
    let sources = studio.vswitcher.state().sources;
    let cam5 = sources.iter().find(|it| it.id.as_str() == "cam5").unwrap();
    assert_eq!(cam5.signal, Signal::Off);
    studio.shows("2ME PGM", None, 45);
    studio.told("program", Signal::Ok, 1);
    // It is told every second.
    sleep(Duration::from_millis(1500));
    studio.told("program", Signal::Ok, 1);
    assert_eq!(no_alert(&studio.vswitcher.state()), Some(()));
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
    // This one ends, but it needs nearly all of the time, so it cannot wait for the recording.
    let slow = Some(("MULTIVIEW", Duration::from_secs(7)));
    studio.air.set(|sky| sky.is_slow = slow);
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
    assert!(studio.air.sky().ports.keys().eq(["2ME PGM"]));
}
