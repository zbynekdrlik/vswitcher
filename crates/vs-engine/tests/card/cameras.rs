//! What other programs take from the card, when more cameras come than can be decoded whole: one of them alone, as
//! `vswitcher-live` takes it for a page, and the large picture for shading.

use std::time::{Duration, Instant};

use vs_api::{Command, FieldArgs, Outcome, ViewId};
use vs_engine::{Engine, Sharing, Subject};
use vs_feed::{Follower, Turn};
use vs_gpu::{Choice, Easel, ShareName, Size};

use crate::common::*;

const LONG: Duration = Duration::from_secs(20);

#[test]
fn a_camera_is_whole_while_another_program_shows_it_large() {
    let share = tempfile::tempdir().unwrap();
    let ports = [(); 6].map(|()| free_port());
    let mut config = config(&ports, free_port(), Choice::Best);
    config.size = Size::FULL_HD;
    // On a strih the real vswitcher runs beside this test, and both have to fit into its 8 GB. Every slot of the
    // delay takes some 95 MB.
    config.delay = Duration::from_millis(3 * 1000 / 30 + 10);
    config.sharing = Some(Sharing::under(share.path()));
    let engine = Engine::start(config).unwrap();
    let cameras = Columns::start(ports, 6);
    let mut previews = engine.wall.take(Subject::Previews);
    cameras.until_small(&mut previews, &[3, 4, 5, 6]);

    let easel = Easel::open(&Choice::Best, LONG).expect("a real card");
    let takes_30 = |follower: &mut Follower| {
        let end = Instant::now() + LONG;
        let mut come = 0;
        while come < 30 {
            assert!(Instant::now() < end, "only {come} pictures came");
            let turn = follower.turn(easel.sharing().unwrap(), LONG, |offered| {
                Ok((offered.width, offered.height))
            });
            if let Turn::New(size) = turn {
                assert_eq!(size, (1920, 1080));
                come += 1;
            }
        }
    };
    let under = |name: &str| ShareName::under(share.path(), name).unwrap();
    let mut follower = Follower::of_cameras(under(&vs_feed::recorded("cam5")));
    takes_30(&mut follower);
    cameras.until_small(&mut previews, &[3, 4, 6]);
    drop(follower);
    cameras.until_small(&mut previews, &[3, 4, 5, 6]);

    let command = Command::Field(FieldArgs {
        view: ViewId::ShadingBig,
        area: 0,
        field: 0,
        source: Some("cam4".into()),
    });
    let outcome = block_on(engine.link.command(command));
    assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    let mut shader = Follower::new(under(&vs_feed::view(ViewId::ShadingBig)));
    takes_30(&mut shader);
    cameras.until_small(&mut previews, &[3, 5, 6]);
    drop(shader);
    cameras.until_small(&mut previews, &[3, 4, 5, 6]);
}
