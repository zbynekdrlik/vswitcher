//! A camera whose picture is made larger, so that the bars at its edges are not seen.

use vs_gpu::{Enlarger, Error, Inputs, Size};

const SIZE: Size = Size {
    width: 100,
    height: 80,
};

/// A picture with this brightness in each column and row. The colours change in the same places.
fn picture(of: impl Fn(u32, u32) -> u8) -> Vec<u8> {
    let plane = |step: u32| {
        let all = (0..SIZE.height).flat_map(move |y| (0..SIZE.width / step).map(move |x| (x, y)));
        all.map(|(x, y)| of(x * step, y)).collect::<Vec<_>>()
    };
    [plane(1), plane(2), plane(2)].concat()
}

/// The three planes of it when it is made so large.
fn enlarged(percent: u32, bytes: &[u8]) -> [Vec<u8>; 3] {
    let inputs = Inputs::without_card(SIZE, 1).unwrap();
    let picture = SIZE.split(bytes).unwrap();
    let kept = inputs.keep_enlarged(&picture, percent, &mut Enlarger::default());
    let kept = kept.unwrap();
    let seen = kept.picture();
    [seen.y, seen.u, seen.v].map(<[u8]>::to_vec)
}

/// Where the left column and the upper row of a plane go from dark to light, in its pixels.
fn edges(plane: &[u8], width: usize) -> [usize; 2] {
    let is_light = |value: &u8| *value > 120;
    let middle = &plane[SIZE.height as usize / 2 * width..][..width];
    let column = plane.iter().skip(width / 2).step_by(width);
    [
        middle.iter().position(is_light).unwrap(),
        column.into_iter().position(is_light).unwrap(),
    ]
}

#[test]
fn bars_at_the_edges_are_gone() {
    // Two rows above and below, as some cameras send them.
    let with_bars = picture(|_, y| if (2..78).contains(&y) { 200 } else { 16 });
    let [y, ..] = enlarged(100, &with_bars);
    assert_eq!((y[0], y[y.len() - 1]), (16, 16));
    for plane in enlarged(110, &with_bars) {
        assert!(plane.iter().all(|value| *value == 200), "{plane:?}");
    }
}

#[test]
fn it_grows_from_its_middle_and_the_colours_with_it() {
    // An edge 30 from the middle on the left and 20 above it.
    let corner = picture(|x, y| if x >= 20 && y >= 20 { 200 } else { 40 });
    for (percent, column, row) in [(100, 20, 20), (120, 14, 16), (140, 8, 12), (160, 2, 8)] {
        let [y, u, v] = enlarged(percent, &corner);
        assert_eq!(edges(&y, 100), [column, row], "{percent}");
        assert_eq!(edges(&u, 50), [column / 2, row], "{percent}");
        assert_eq!(u, v);
    }
    // What is on the right and below grows the other way.
    let opposite = picture(|x, y| if x >= 80 || y >= 60 { 200 } else { 40 });
    let [y, ..] = enlarged(120, &opposite);
    assert_eq!(edges(&y, 100), [86, 64]);
}

#[test]
fn a_picture_that_is_not_enlarged_stays_as_it_is() {
    let bytes = picture(|x, y| (x * 7 + y * 13) as u8);
    for percent in [0, 99, 100] {
        assert_eq!(enlarged(percent, &bytes).concat(), bytes, "{percent}");
    }
    assert_ne!(enlarged(101, &bytes).concat(), bytes);
}

#[test]
fn what_cannot_be_kept_takes_no_place() {
    let inputs = Inputs::without_card(SIZE, 1).unwrap();
    let bytes = picture(|_, _| 90);
    let small = Size {
        width: 50,
        height: 80,
    };
    let mut enlarger = Enlarger::default();
    let mut keep = |size: Size, bytes| {
        let picture = size.split(bytes).unwrap();
        inputs.keep_enlarged(&picture, 105, &mut enlarger)
    };
    let wrong = keep(small, &bytes[..small.bytes()]);
    assert!(matches!(wrong, Err(Error::WrongPlanes(SIZE))));
    let kept = keep(SIZE, &bytes).unwrap();
    assert!(matches!(keep(SIZE, &bytes), Err(Error::Full)));
    drop(kept);
    keep(SIZE, &bytes).unwrap();
}
