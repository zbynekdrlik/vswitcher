//! A live picture and what is said while there is none.

use vs_ui::live::{comes, delay_ms, is_live, without_picture};
use wstack_view::page::{Shown, Stream};
use wstack_view::rules::{Numbers, Why};

#[test]
fn a_picture_is_live_only_while_pictures_come() {
    let mut shown = Shown::default();
    assert!(!is_live(&shown), "nothing came yet");
    shown.stream = Some(Stream {
        codec: "avc1.640032".into(),
        width: 2560,
        height: 1440,
    });
    assert!(is_live(&shown));
    shown.why = Some(Why::Stalled);
    assert!(
        !is_live(&shown),
        "the last one is still there, but it is old"
    );
}

#[test]
fn people_are_told_why_there_is_no_picture_when_they_can_do_something_or_it_should_be_there() {
    for silent in [Why::Connecting, Why::Starting, Why::NotThere, Why::Off] {
        assert_eq!(
            without_picture(silent, "", false, "nič"),
            None,
            "{silent:?}"
        );
    }
    let told = |why| without_picture(why, "no key", false, "multiview").unwrap();
    assert!(told(Why::NotSecure).contains("https://"));
    assert!(told(Why::Refused).ends_with(": no key"));
    assert_eq!(told(Why::NoWriter), "vswitcher teraz multiview nedáva.");
    let all = [
        Why::NotSecure,
        Why::NoDecoder,
        Why::NotThisCodec,
        Why::OtherVersion,
        Why::NoServer,
        Why::NotLoggedIn,
        Why::NoProgram,
        Why::NoWriter,
        Why::Refused,
        Why::Stalled,
    ];
    let different: std::collections::BTreeSet<_> = all.map(told).into();
    assert_eq!(different.len(), all.len());
}

#[test]
fn a_picture_that_does_not_come_for_long_is_missed() {
    for coming in [Why::Connecting, Why::Starting] {
        assert!(comes(Some(coming)));
        assert!(
            without_picture(coming, "", true, "").is_some(),
            "{coming:?}"
        );
    }
    // Nothing is to come here, however long it takes.
    for never in [Why::NotThere, Why::Off] {
        assert!(!comes(Some(never)));
        assert_eq!(without_picture(never, "", true, ""), None, "{never:?}");
    }
    assert!(!comes(None));
    let known = |is_long| without_picture(Why::NoWriter, "", is_long, "");
    assert_eq!(known(true), known(false));
}

#[test]
fn the_delay_is_the_usual_one_and_not_the_longest() {
    let mut shown = Shown::default();
    assert_eq!(delay_ms(&shown), None);
    shown.numbers = Some(Numbers {
        delay: Some((83.6, 140.2)),
        ..Numbers::default()
    });
    assert_eq!(delay_ms(&shown), Some(84.0));
}
