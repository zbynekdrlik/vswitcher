//! The same pictures and the same commands give the same program, whoever makes it and whenever.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt;
use vs_api::{AlertCode, Command, ErrorCode, Outcome, ProgramArgs, Signal, TransitionKind};
use vs_desk::Desk;
use vs_engine::{Mixing, Program, Shown};
use vs_gpu::{Choice, Setup, Size};
use vs_server::Link;

const SIZE: Size = Size {
    width: 64,
    height: 16,
};

fn program(choice: Choice) -> (Program, Link) {
    let setup = Setup {
        choice,
        size: SIZE,
        pictures: 12,
        slots: 2,
    };
    let long = Duration::from_secs(20);
    let mixing = Mixing::start(setup, long, long).unwrap();
    let desk = Desk::open(vs_desk::strih("test", "0.0.0"), None).unwrap();
    let (link, requests) = Link::new();
    (Program::new(desk, requests, mixing, SIZE), link)
}

/// What camera `n` captured in a slot: every byte is another one.
fn captured(n: usize, slot: usize) -> Vec<u8> {
    let byte = |i: usize| (i * 7 + slot * 13 + n * 101) as u8;
    (0..SIZE.bytes()).map(byte).collect()
}

/// The command for a slot of the recorded show.
fn command(slot: usize) -> Option<Command> {
    let (source, kind, duration_ms) = match slot {
        3 => ("cam2", TransitionKind::Cut, None),
        6 => ("cam3", TransitionKind::Fade, Some(400)),
        // Camera 3 is inside Moderatori.
        20 => ("moderatori", TransitionKind::Cut, None),
        22 => ("bible", TransitionKind::Fade, Some(200)),
        _ => return None,
    };
    Some(Command::Program(ProgramArgs {
        source: source.into(),
        kind,
        duration_ms,
    }))
}

/// Plays the recorded show and gives back the program of every slot.
async fn play(choice: Choice) -> Vec<Vec<u8>> {
    let (mut program, link) = program(choice);
    let mut made = Vec::new();
    for slot in 0..30 {
        let shown: Vec<_> = (1..=3)
            .map(|n| {
                let bytes = captured(n, slot);
                let picture = SIZE.split(&bytes).unwrap();
                Shown {
                    camera: format!("cam{n}").as_str().into(),
                    picture: Some(program.mixing().shelf().keep(&picture).unwrap()),
                    signal: Signal::Ok,
                }
            })
            .collect();
        let mut asked = pin!(async {
            match command(slot) {
                Some(command) => Some(link.command(command).await),
                None => None,
            }
        });
        // Sends the command, which waits for the slot to be made.
        let early = asked.as_mut().now_or_never();
        let keep = |p: &vs_gpu::Picture| made.push([p.y, p.u, p.v].concat());
        program.make(0, &shown, keep).unwrap();
        if early.is_none() {
            let outcome = asked.await.unwrap();
            assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
        }
    }
    made
}

#[tokio::test]
async fn the_same_show_gives_the_same_program() {
    let first = play(Choice::Software).await;
    assert_eq!(first.len(), 30);
    // No assert_eq for the pictures: nobody can read thousands of bytes.
    assert!(first == play(Choice::Software).await, "the second time");
    let without_card = Choice::Named("no such card".into());
    assert!(first == play(without_card).await, "on the processor");

    // Every slot shows what the cameras captured in that very slot.
    let same = |slot: usize, camera: usize| first[slot] == captured(camera, slot);
    assert!((0..3).all(|slot| same(slot, 1)), "camera 1 before the cut");
    assert!((3..6).all(|slot| same(slot, 2)), "the cut at once");
    // 400 ms are 12 slots, and the first one is still whole camera 2.
    assert!(same(6, 2));
    for (slot, made) in first.iter().enumerate().take(18).skip(7) {
        let part = slot - 6;
        let (from, to) = (captured(2, slot), captured(3, slot));
        for (i, got) in made.iter().enumerate() {
            let sum = usize::from(from[i]) * (12 - part) + usize::from(to[i]) * part;
            let off = (usize::from(*got) * 12).abs_diff(sum);
            assert!(off <= 12, "slot {slot}, byte {i}: {got}");
        }
    }
    assert!((18..22).all(|slot| same(slot, 3)), "the end of the fade");
    // 200 ms are 6 slots. The Bible has no picture yet, so it is black.
    assert!(same(22, 3));
    let (light, colour) = first[29].split_at(SIZE.bytes() / 2);
    assert!(light.iter().all(|byte| *byte == 16));
    assert!(colour.iter().all(|byte| *byte == 128));
}

#[tokio::test]
async fn missed_slots_do_not_make_a_fade_longer() {
    let (mut program, link) = program(Choice::Software);
    let fade = Command::Program(ProgramArgs {
        source: "cam2".into(),
        kind: TransitionKind::Fade,
        duration_ms: Some(1000),
    });
    let mut asked = pin!(link.command(fade));
    assert!(asked.as_mut().now_or_never().is_none());
    program.make(0, &[], |_| {}).unwrap();
    asked.await;
    program.make(28, &[], |_| {}).unwrap();
    let state = async |program: &mut Program| {
        let mut asked = pin!(link.watch());
        assert!(asked.as_mut().now_or_never().is_none());
        program.make(0, &[], |_| {}).unwrap();
        asked.await.unwrap().state
    };
    // The requests of a slot are served before its step, so the state is that of slot 29.
    assert!(state(&mut program).await.transition.active);
    assert!(!state(&mut program).await.transition.active);
}

#[tokio::test]
async fn signals_and_the_card_are_in_the_state() {
    let (mut program, link) = program(Choice::Named("no such card".into()));
    let lost = Shown {
        camera: "cam4".into(),
        picture: None,
        signal: Signal::Lost,
    };
    program.make(0, &[lost], |_| {}).unwrap();
    let mut asked = pin!(link.watch());
    assert!(asked.as_mut().now_or_never().is_none());
    program.make(0, &[], |_| {}).unwrap();
    let state = asked.await.unwrap().state;
    let alerts: Vec<_> = state.alerts.iter().map(|alert| alert.code).collect();
    assert_eq!(alerts, [AlertCode::CardFailed, AlertCode::SourceLost]);
    assert_eq!(state.sources[3].signal, Signal::Lost);
}

#[tokio::test]
async fn what_it_cannot_do_yet_is_refused() {
    let (mut program, link) = program(Choice::Software);
    let watch = |link: Link| async move { link.watch().await.unwrap().state };
    let mut ask = async |command: &str| {
        let command = serde_json::from_str(command).unwrap();
        let mut asked = pin!(link.command(command));
        assert!(asked.as_mut().now_or_never().is_none());
        program.make(0, &[], |_| ()).unwrap();
        asked.await
    };
    for command in [
        r#"{"name":"recording","args":{"active":true}}"#,
        r#"{"name":"cg","args":{"layer":"presenter","on":true}}"#,
        r#"{"name":"reload","args":{"source":"bible"}}"#,
    ] {
        let Outcome::Failed(failed) = ask(command).await else {
            panic!("{command} is not refused");
        };
        assert_eq!(failed.error.code, ErrorCode::NotSupported, "{failed:?}");
    }
    let mut state = pin!(watch(link.clone()));
    assert!(state.as_mut().now_or_never().is_none());
    program.make(0, &[], |_| ()).unwrap();
    assert!(!state.await.recording.active);
}

#[tokio::test]
async fn the_views_get_what_the_program_was_made_of() {
    let (mut program, link) = program(Choice::Software);
    assert!(
        program.moment(700, Vec::new()).is_none(),
        "nothing was made yet"
    );
    let bytes = captured(1, 0);
    let picture = program.mixing().shelf().keep(&SIZE.split(&bytes).unwrap());
    let shown = vec![Shown {
        camera: "cam1".into(),
        picture: Some(picture.unwrap()),
        signal: Signal::Ok,
    }];
    program.make(0, &shown, |_| ()).unwrap();
    let first = program.moment(700, shown.clone()).unwrap();
    assert!(first.has_card && first.program.fade.is_none());
    assert_eq!(first.program.picture.picture(), SIZE.split(&bytes).unwrap());
    assert_eq!(first.shown.len(), 1);
    assert_eq!(first.state.sources[0].signal, Signal::Ok);

    program.make(3, &shown, |_| ()).unwrap();
    let second = program.moment(700, shown.clone()).unwrap();
    assert_eq!(second.frame, first.frame + 4);
    assert!(Arc::ptr_eq(&first.state, &second.state), "nothing changed");

    let preview = r#"{"name":"preview","args":{"source":"cam5"}}"#;
    let mut asked = pin!(link.command(serde_json::from_str(preview).unwrap()));
    assert!(asked.as_mut().now_or_never().is_none());
    program.make(0, &shown, |_| ()).unwrap();
    let third = program.moment(700, shown).unwrap();
    assert_eq!(third.state.preview.as_str(), "cam5");
}
