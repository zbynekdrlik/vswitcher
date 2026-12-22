//! The simulator keeps the time of a real vswitcher. The clock of these tests is pretended too, so
//! they measure exactly and take no time.

use std::time::Duration;

use futures_util::FutureExt;
use tokio::time::{Instant, timeout};
use vs_api::*;
use vs_server::Watch;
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
    assert_eq!(done.rev, before.rev + 1);
    assert_eq!(after.rev, done.rev);
    assert!(after.alerts.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_command_nobody_waits_for_any_more_is_not_done() {
    let simulator = start(strih("test"), None).await.unwrap();
    let before = simulator.link.watch().await.unwrap().state;
    let cut = Command::Take(TakeArgs {
        kind: TransitionKind::Cut,
        duration_ms: None,
    });
    let asked = simulator.link.command(cut);
    // The request is sent, but its sender goes away before vswitcher takes it.
    assert!(asked.now_or_never().is_none());
    let after = simulator.link.watch().await.unwrap().state;
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_disk_that_hangs_does_not_hold_a_cut() {
    let dir = std::env::temp_dir().join(format!("vs-sim-hang-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Opening a pipe for writing waits until somebody reads it.
    let pipe = dir.join("vswitcher.new");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());

    let simulator = start(strih("test"), Some(dir.join("vswitcher.json")))
        .await
        .unwrap();
    let link = simulator.link.clone();
    let settings = link.settings().await.unwrap();
    let storing = tokio::spawn(async move { link.set_settings(settings).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let cut = simulator.link.command(Command::Take(TakeArgs {
        kind: TransitionKind::Cut,
        duration_ms: None,
    }));
    let cut = timeout(Duration::from_millis(500), cut).await;

    // Lets every write go on. Nobody waits for this thread: without a write it would never end.
    std::thread::spawn(move || while std::fs::read(&pipe).is_ok() {});
    let stored = storing.await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    done(cut.expect("the disk holds the cut"));
    let Outcome::Failed(failed) = stored else {
        panic!("a pipe is no disk: {stored:?}");
    };
    assert_eq!(failed.error.code, ErrorCode::NotStored);
}
