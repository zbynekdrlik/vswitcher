//! How loud the program is.

use vs_api::{ChannelLevel, Level};

use crate::switcher::switcher;

fn level(peak_db: f64) -> Level {
    let held_db = -3.0;
    Level {
        channels: [ChannelLevel { peak_db, held_db }; 2],
        lufs: Some(-16.5),
    }
}

#[test]
fn a_level_holds_for_a_second_and_is_no_change_of_the_state() {
    let mut m = switcher();
    assert_eq!(m.level(), None);
    m.step(10);
    let before = m.state();
    m.set_level(level(-20.0));
    m.set_level(level(-9.0));
    assert_eq!(m.level(), Some(&level(-9.0)));
    assert_eq!(m.step(39), None);
    assert_eq!(m.level(), Some(&level(-9.0)));
    m.step(40);
    assert_eq!(m.level(), None);
    assert_eq!(m.state(), before);
}

/// Everybody on the network can send one.
#[test]
fn a_level_that_makes_no_sense_is_brought_into_its_limits() {
    let mut m = switcher();
    let with = |peak_db, held_db, lufs| Level {
        channels: [ChannelLevel { peak_db, held_db }; 2],
        lufs: Some(lufs),
    };
    m.set_level(with(-1e300, 1e300, -1e300));
    assert_eq!(m.level(), Some(&with(-60.0, 99.0, -99.0)));
    m.set_level(with(1e300, -61.0, 1e300));
    assert_eq!(m.level(), Some(&with(99.0, -60.0, 99.0)));
    // Too loud is a thing that happens.
    m.set_level(with(3.5, 6.0, 2.0));
    assert_eq!(m.level(), Some(&with(3.5, 6.0, 2.0)));
}
