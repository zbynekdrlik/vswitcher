//! The simulator keeps the time of a real vswitcher. The clock of these tests is pretended too, so
//! they measure exactly and take no time.

use std::time::Duration;

use tokio::time::{Instant, timeout};
use vs_api::*;
use vs_link::{Questions, Watch};
use vs_sim::{Control, start, strih};

fn done(outcome: Outcome) -> Done {
    match outcome {
        Outcome::Done(done) => done,
        Outcome::Failed(failed) => panic!("{failed:?}"),
    }
}

async fn next_change(watch: &mut Watch) -> Change {
    timeout(Duration::from_secs(60), watch.changes.recv())
        .await
        .expect("no change for a minute")
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_fade_takes_as_long_as_it_should() {
    let simulator = start(strih("test"), None).await.unwrap();
    // Not at a round moment, and long after the start.
    tokio::time::sleep(Duration::from_millis(61_234)).await;
    let mut watch = simulator.link.watch().await.unwrap();
    let begun = Instant::now();
    let fade = Command::Take(TakeArgs {
        kind: TransitionKind::Fade,
        duration_ms: Some(2000),
    });
    let done = done(simulator.link.command(fade).await);

    let first = next_change(&mut watch).await;
    assert_eq!(first.rev, done.rev);
    assert_eq!(first.set["transition"]["active"], true);
    let last = next_change(&mut watch).await;
    assert_eq!(last.set["transition"]["active"], false);
    let took = begun.elapsed().as_millis();
    assert!((1960..=2040).contains(&took), "{took} ms");
}

/// As the engine does: whoever tries it without a strih finds the pictures in the same way.
#[tokio::test(start_paused = true)]
async fn a_change_has_the_time_of_a_picture_on_the_grid() {
    let simulator = start(strih("test"), None).await.unwrap();
    let mut watch = simulator.link.watch().await.unwrap();
    let first = watch.state.at_ms.unwrap();
    let real = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let age = real.unwrap().as_millis() as u64 - first;
    assert!(age < 20_000, "{age} ms ago");
    tokio::time::sleep(Duration::from_millis(5_010)).await;
    let fade = Command::Take(TakeArgs {
        kind: TransitionKind::Fade,
        duration_ms: Some(2000),
    });
    done(simulator.link.command(fade).await);
    let change = async |watch: &mut Watch| {
        let change = next_change(watch).await;
        (change.at_ms.unwrap(), change.set["transition"].clone())
    };
    let (begins, transition) = change(&mut watch).await;
    assert_eq!(transition["active"], true);
    // The clock of the test stands but for the sleep.
    assert!((begins - first).abs_diff(5_010) <= 34, "{first} {begins}");
    let (ends, transition) = change(&mut watch).await;
    assert_eq!(transition["active"], false);
    assert_eq!((ends - begins).abs_diff(2000), 0, "{begins} {ends}");
    for ms in [first, begins, ends] {
        // The start of a slot, rounded down.
        let slot = (ms % 1000 * 30).div_ceil(1000);
        assert_eq!(slot * 1000 / 30, ms % 1000, "{ms}");
    }
    assert_eq!(
        simulator.link.watch().await.unwrap().state.at_ms,
        Some(ends)
    );
}

#[tokio::test(start_paused = true)]
async fn the_answer_to_a_reload_has_the_number_of_the_state() {
    let simulator = start(strih("test"), None).await.unwrap();
    let control = Control::from(&simulator);
    let bible = SourceId::from("bible");
    let lost = control.set_signal(bible.clone(), Signal::Lost);
    lost.await.unwrap();
    let before = simulator.link.watch().await.unwrap().state;
    assert_eq!(before.alerts.len(), 1);

    let reload = Command::Reload(ReloadArgs { source: bible });
    let done = done(simulator.link.command(reload).await);
    let after = simulator.link.watch().await.unwrap().state;
    // It is counted, and the page is back.
    assert_eq!(done.rev, before.rev + 2);
    assert_eq!(after.rev, done.rev);
    assert!(after.alerts.is_empty());
}

#[tokio::test(start_paused = true)]
async fn it_records_what_it_is_asked_for() {
    let simulator = start(strih("test"), None).await.unwrap();
    let state = async || simulator.link.watch().await.unwrap().state;
    let record = async |command: Command| {
        done(simulator.link.command(command).await);
        // The recorder says it only after it was asked.
        state().await
    };
    let program = |active| Command::Recording(RecordingArgs { active });
    let camera = |active| {
        let source = "cam2".into();
        Command::CameraRecording(CameraRecordingArgs { source, active })
    };
    let before = state().await;
    // 20 Mb/s and the sound on a disk with 500 GB, of which 2 stay free.
    let disk = before.recorder.disk.unwrap();
    assert_eq!((disk.free_gb, disk.minutes_left), (500, 2886));
    assert_eq!(before.sound.signal, Signal::Ok);

    let one = record(program(true)).await.recording;
    let start = one.since.unwrap();
    let written = |since: &str| since[..19].replace('T', " ").replace(':', "-");
    assert_eq!(one.file.unwrap(), format!("{}.mkv", written(&start)));
    tokio::time::sleep(Duration::from_secs(5)).await;
    let both = record(camera(true)).await;
    assert_eq!(both.recording.since.as_ref(), Some(&start), "it goes on");
    // The camera ends when there is room for three hours of the program and no more.
    assert_eq!(both.recorder.disk.unwrap().minutes_left, 494);
    let second = &both.camera_recordings[&"cam2".into()];
    let start = written(second.since.as_ref().unwrap());
    assert_eq!(second.file, Some(format!("{start} cam2.mkv")));

    let camera_only = record(program(false)).await;
    assert_eq!(camera_only.recording, Recording::default());
    assert_eq!(camera_only.recorder.disk.unwrap().minutes_left, 604);
    let nothing = record(camera(false)).await;
    assert_eq!(nothing.camera_recordings, Default::default());
    assert_eq!(nothing.alerts, []);
}

#[tokio::test(start_paused = true)]
async fn an_output_over_ndi_that_is_on_goes_out() {
    let simulator = start(strih("test"), None).await.unwrap();
    let turned = async |on| {
        let output = "multiview".into();
        let command = Command::Ndi(NdiArgs { output, on });
        done(simulator.link.command(command).await);
        let state = simulator.link.watch().await.unwrap().state;
        let output = &state.ndi["multiview"];
        (output.signal, output.receivers, state.alerts)
    };
    assert_eq!(turned(Switch::Set(true)).await, (Signal::Ok, 1, vec![]));
    assert_eq!(turned(Switch::Set(false)).await, (Signal::Off, 0, vec![]));
}

#[tokio::test]
async fn its_computer_keeps_up_and_its_cameras_come_in_time() {
    let simulator = start(strih("test"), None).await.unwrap();
    let told = simulator.link.performance().await.unwrap();
    assert_eq!((told.seconds.len(), told.missed), (60, 0));
    let reserves = told.cameras.iter();
    let reserves = reserves.map(|it| (it.camera.as_str(), it.reserve_ms));
    let cameras = simulator.link.cameras().await.unwrap();
    let expected = cameras.iter().map(|it| {
        let comes = it.signal == Signal::Ok;
        (it.camera.as_str(), comes.then_some(19))
    });
    assert!(reserves.eq(expected), "{told:?}");
    assert!(told.cameras.iter().any(|it| it.reserve_ms.is_some()));
    let in_time = |it: &CameraReserve| it.reserve_ms.is_some() == it.quality.is_some();
    assert!(told.cameras.iter().all(in_time), "{told:?}");
    let program = told.stream.unwrap().quality.unwrap();
    assert_eq!((program.bits_per_pixel, program.lowest_in_hour), (8, 8));
}

#[tokio::test]
async fn it_has_the_seven_cameras_at_their_ports() {
    let simulator = start(strih("test"), None).await.unwrap();
    let cameras = simulator.link.cameras().await.unwrap();
    let said = cameras
        .iter()
        .map(|it| (it.camera.as_str(), it.address.as_str()));
    let expected = (1..=7).map(|n| (format!("cam{n}"), format!("0.0.0.0:{}", 7000 + n)));
    let expected = expected.collect::<Vec<_>>();
    let expected = expected
        .iter()
        .map(|(id, address)| (id.as_str(), address.as_str()));
    assert!(said.eq(expected), "{cameras:?}");
    // They ask again as the engine does.
    let holds = cameras
        .iter()
        .map(|it| it.resends.map(|it| it.resend_hold_ms));
    assert!(holds.eq([Some(27); 7]), "{cameras:?}");
}

#[tokio::test(start_paused = true)]
async fn a_source_that_was_added_has_a_picture() {
    let simulator = start(strih("test"), None).await.unwrap();
    let control = Control::from(&simulator);
    let bible = SourceId::from("bible");
    control
        .set_signal(bible.clone(), Signal::Lost)
        .await
        .unwrap();
    let new = Command::Source(SourceArgs {
        source: "clock".into(),
        change: SourceChange {
            kind: Some(SourceKind::Page),
            name: Some("Hodiny".into()),
            address: Some("http://clock/".into()),
            ..SourceChange::default()
        },
    });
    done(simulator.link.command(new).await);
    let state = simulator.link.watch().await.unwrap().state;
    let signal = |id: &str| {
        let source = state.sources.iter().find(|s| s.id.as_str() == id);
        source.unwrap().signal
    };
    assert_eq!(signal("clock"), Signal::Ok);
    assert_eq!(signal("bible"), Signal::Lost, "it was there before");
}
