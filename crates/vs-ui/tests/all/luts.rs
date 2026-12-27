use vs_api::*;
use vs_ui::luts::*;

use crate::strih::state;

const CURVE: &str = "LUT_1D_SIZE 2\n0 0 0\n1 1 1\n";

fn with(luts: &[(&str, &str)]) -> State {
    let lut = |(id, name): &(&str, &str)| Lut {
        id: (*id).into(),
        name: (*name).into(),
        points: 33,
    };
    State {
        luts: luts.iter().map(lut).collect(),
        ..state()
    }
}

#[test]
fn a_file_becomes_a_lut_with_its_name() {
    let (id, lut) = new(&state(), "Look 709.cube", CURVE.into()).unwrap();
    assert_eq!(id, "lut-1");
    let expected = LutBody {
        name: "Look 709".into(),
        text: CURVE.into(),
        new: true,
    };
    assert_eq!(lut, expected);
}

#[test]
fn a_new_lut_has_an_id_and_a_name_that_no_other_one_has() {
    let state = with(&[("lut-1", "Look"), ("lut-3", "Look 2")]);
    let (id, lut) = new(&state, "Look.cube", CURVE.into()).unwrap();
    assert_eq!((id.as_str(), lut.name.as_str()), ("lut-2", "Look 3"));
}

#[test]
fn every_name_of_a_file_makes_a_name_that_vswitcher_takes() {
    let name = |file: &str| new(&state(), file, CURVE.into()).unwrap().1.name;
    for (file, expected) in [
        ("LOG.CUBE", "LOG"),
        ("bez konca", "bez konca"),
        (".cube", "LUT"),
        ("  .cube", "LUT"),
        ("", "LUT"),
        ("ľščť", "ľščť"),
        ("ľščťž.cube", "ľščťž"),
        ("a\nb\u{7}.cube", "ab"),
        ("look.v2.cube", "look.v2"),
    ] {
        assert_eq!(name(file), expected, "{file:?}");
    }
    let long = "ž".repeat(100);
    let (id, first) = new(&state(), &long, CURVE.into()).unwrap();
    assert_eq!(first.name.chars().count(), LONGEST_NAME - 3);
    let taken = with(&[(&id, &first.name)]);
    let second = new(&taken, &long, CURVE.into()).unwrap().1.name;
    assert!(second.ends_with("ž 2") && second.chars().count() <= LONGEST_NAME);
}

#[test]
fn the_operator_hears_why_a_file_cannot_be_taken() {
    for (text, words) in [
        ("%PDF-1.7", "chýba LUT_3D_SIZE alebo LUT_1D_SIZE"),
        (
            "LUT_1D_SIZE 2\nLUT_3D_SIZE 2\n",
            "Riadok 2: začína sa druhá",
        ),
        (
            "LUT_3D_SIZE 66\n",
            "Riadok 1: táto tabuľka môže mať 2 až 65",
        ),
        (
            "LUT_1D_SIZE 2\n0 0 0\n1 x 1\n",
            "Riadok 3: namiesto troch čísel",
        ),
        (
            "LUT_1D_SIZE 2\n0 0 0\n",
            "počet farieb má byť 2, je ich v ňom 1",
        ),
        (
            "DOMAIN_MAX 0 0 0\nLUT_1D_SIZE 2\n0 0 0\n1 1 1\n",
            "DOMAIN_MAX",
        ),
    ] {
        let why = new(&state(), "a.cube", text.into()).unwrap_err();
        assert!(why.contains(words), "{why}");
    }
    assert!(check_length(12e6).is_ok());
    assert!(check_length(12_000_001.0).unwrap_err().contains("12 MB"));
}

#[test]
fn there_is_room_for_so_many_luts() {
    let ids: Vec<_> = (0..MAX_LUTS).map(|n| format!("lut-{n}")).collect();
    let luts: Vec<_> = ids.iter().map(|id| (id.as_str(), "Look")).collect();
    assert!(is_full(&with(&luts)));
    assert!(!is_full(&with(&luts[1..])));
}

#[test]
fn a_lut_says_how_fine_it_is() {
    let about = |points| {
        let (id, name) = Default::default();
        about(&Lut { id, name, points })
    };
    assert_eq!([4, 5, 65].map(about), ["4 body", "5 bodov", "65 bodov"]);
}
