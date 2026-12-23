//! What the tests of the other programs need from the simulator.

use vs_api::{Signal, Source};
use vs_sim::Strih;

#[test]
fn a_strih_does_what_a_test_says() {
    let strih = Strih::start("127.0.0.1:0");
    let source = |id: &str| -> Source {
        let mut sources = strih.state().sources.into_iter();
        sources.find(|source| source.id.as_str() == id).unwrap()
    };
    let address = |id: &str| source(id).address;
    assert_eq!(address("bible").unwrap(), "http://bible.example/");
    assert_eq!(address("sp-program").unwrap(), "RESOLUME (SP-program)");
    assert_eq!(address("cam1"), None);

    strih.set_address("bible", "http://elsewhere.example/", Some(150));
    assert_eq!(address("bible").unwrap(), "http://elsewhere.example/");
    assert_eq!(source("bible").zoom, Some(150));
    assert_eq!(address("ableset").unwrap(), "http://ableset.example/");

    assert_ne!(source("cam2").signal, Signal::Late);
    strih.set_signal("cam2", Signal::Late);
    assert_eq!(source("cam2").signal, Signal::Late);
}
