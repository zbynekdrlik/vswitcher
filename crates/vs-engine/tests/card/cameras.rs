//! A camera alone, as `vswitcher-live` takes it for a page, when more of them come than can be decoded whole.

use std::time::{Duration, Instant};

use vs_engine::{Engine, Sharing, Subject};
use vs_feed::{Follower, Turn};
use vs_gpu::{Choice, Easel, ShareName, Size};

use crate::common::*;

const LONG: Duration = Duration::from_secs(20);

#[test]
fn a_camera_is_whole_while_somebody_looks_at_it_alone() {
    let share = tempfile::tempdir().unwrap();
    let ports = [(); 6].map(|()| free_port());
    let mut config = config(&ports, free_port(), Choice::Best);
    config.size = Size::FULL_HD;
    config.sharing = Some(Sharing::under(share.path()));
    let engine = Engine::start(config).unwrap();
    let cameras = Columns::start(ports, 6);
    let mut previews = engine.wall.take(Subject::Previews);
    cameras.until_small(&mut previews, &[3, 4, 5, 6]);

    let easel = Easel::open(&Choice::Best, LONG).expect("a real card");
    let name = vs_feed::recorded("cam5");
    let mut follower = Follower::of_cameras(ShareName::under(share.path(), &name).unwrap());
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
    cameras.until_small(&mut previews, &[3, 4, 6]);
    drop(follower);
    cameras.until_small(&mut previews, &[3, 4, 5, 6]);
}
