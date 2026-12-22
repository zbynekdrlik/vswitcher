//! The simulator keeps the time of a real vswitcher. The clock of these tests is pretended too, so
//! they measure exactly and take no time.

use std::time::Duration;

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
    // It is counted, and the page is back.
    assert_eq!(done.rev, before.rev + 2);
    assert_eq!(after.rev, done.rev);
    assert!(after.alerts.is_empty());
}
