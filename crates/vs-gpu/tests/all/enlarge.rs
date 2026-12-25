//! A camera whose picture is made larger, so that the bars at its edges are not seen.

use std::time::Duration;

use vs_gpu::{Choice, Decoded, Enlarger, Error, Inputs, Setup, Size};

const SIZE: Size = Size {
    width: 104,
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

/// The Vulkan of the processor takes its time with a new shader.
fn enlarger() -> Enlarger {
    Enlarger::new(Duration::from_secs(20))
}

/// So many places for pictures, on the card or without one.
fn inputs(size: Size, pictures: usize, on_card: bool) -> Inputs {
    if !on_card {
        return Inputs::without_card(size, pictures).unwrap();
    }
    let setup = Setup {
        choice: Choice::Software,
        size,
        pictures,
        layers: 0,
        slots: 1,
    };
    vs_gpu::open(&setup).expect("Vulkan on the processor").0
}

/// The three planes of it when it is made so large.
fn enlarged_by(on_card: bool, percent: u32, bytes: &[u8]) -> [Vec<u8>; 3] {
    let picture = SIZE.split(bytes).unwrap();
    let inputs = inputs(SIZE, 1, on_card);
    let kept = inputs.keep_enlarged(&picture, percent, &mut enlarger());
    let kept = kept.unwrap();
    let seen = kept.picture();
    [seen.y, seen.u, seen.v].map(<[u8]>::to_vec)
}

/// The same from the processor, after the card has shown no other one.
fn enlarged(percent: u32, bytes: &[u8]) -> [Vec<u8>; 3] {
    let own = enlarged_by(false, percent, bytes);
    let of_card = enlarged_by(true, percent, bytes);
    let far = furthest(&own.concat(), &of_card.concat());
    assert!(far <= ROUNDING, "{far} at {percent} %");
    own
}

/// The processor has its shares in whole numbers, and the card in broken ones.
const ROUNDING: u8 = 2;

fn furthest(one: &[u8], other: &[u8]) -> u8 {
    assert_eq!(one.len(), other.len());
    let apart = one.iter().zip(other).map(|(a, b)| a.abs_diff(*b));
    apart.max().unwrap()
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
    let corner = picture(|x, y| if x >= 22 && y >= 20 { 200 } else { 40 });
    for (percent, column, row) in [(100, 22, 20), (120, 16, 16), (140, 10, 12), (160, 4, 8)] {
        let [y, u, v] = enlarged(percent, &corner);
        assert_eq!(edges(&y, 104), [column, row], "{percent}");
        assert_eq!(edges(&u, 52), [column / 2, row], "{percent}");
        assert_eq!(u, v);
    }
    // What is on the right and below grows the other way.
    let opposite = picture(|x, y| if x >= 82 || y >= 60 { 200 } else { 40 });
    let [y, ..] = enlarged(120, &opposite);
    assert_eq!(edges(&y, 104), [88, 64]);
}

#[test]
fn a_picture_that_is_not_enlarged_stays_as_it_is() {
    let bytes = picture(|x, y| (x * 7 + y * 13) as u8);
    for percent in [0, 99, 100] {
        assert_eq!(enlarged(percent, &bytes).concat(), bytes, "{percent}");
    }
    assert_ne!(enlarged(101, &bytes).concat(), bytes);
}

const HALF: Size = Size {
    width: SIZE.width / 2,
    height: SIZE.height / 2,
};

/// What a picture in half size becomes: every pixel is there twice in its row, and every row twice.
fn doubled(bytes: &[u8]) -> [Vec<u8>; 3] {
    let small = HALF.split(bytes).unwrap();
    let width = HALF.width as usize;
    [(small.y, width), (small.u, width / 2), (small.v, width / 2)].map(|(plane, width)| {
        let twice = |row: &[u8]| row.iter().flat_map(|value| [*value; 2]).collect::<Vec<_>>();
        let rows = plane.chunks(width).flat_map(|row| [twice(row), twice(row)]);
        rows.collect::<Vec<_>>().concat()
    })
}

#[test]
fn half_of_a_picture_fills_the_whole_place() {
    let bytes: Vec<u8> = (0..HALF.bytes()).map(|i| (i * 7 % 251) as u8).collect();
    let half = Decoded::Half(HALF.split(&bytes).unwrap());
    for on_card in [false, true] {
        let kept = inputs(SIZE, 1, on_card).keep(half).unwrap();
        let seen = kept.picture();
        let seen = [seen.y, seen.u, seen.v].map(<[u8]>::to_vec);
        assert_eq!(seen, doubled(&bytes), "{on_card}");
    }
}

#[test]
fn half_of_a_picture_is_made_larger_as_the_whole_one() {
    // Smooth, as the picture of a camera.
    let bytes: Vec<u8> = (0..HALF.bytes()).map(|i| (i % 26 * 8) as u8).collect();
    let half = Decoded::Half(HALF.split(&bytes).unwrap());
    let whole = doubled(&bytes).concat();
    for on_card in [false, true] {
        for percent in [100, 110] {
            let kept = inputs(SIZE, 1, on_card).keep_enlarged(half, percent, &mut enlarger());
            let kept = kept.unwrap();
            let seen = kept.picture();
            let seen = [seen.y, seen.u, seen.v].map(<[u8]>::to_vec);
            assert_eq!(seen, enlarged_by(on_card, percent, &whole), "{percent}");
        }
    }
}

#[test]
fn half_of_another_picture_is_refused() {
    let inputs = inputs(SIZE, 1, false);
    let bytes = vec![90; SIZE.bytes()];
    let whole = SIZE.split(&bytes).unwrap();
    let half = HALF.split(&bytes[..HALF.bytes()]).unwrap();
    let refused = |picture| matches!(inputs.keep(picture), Err(Error::WrongPlanes(SIZE)));
    assert!(refused(Decoded::Half(whole)));
    // A camera that sends so small pictures is no camera of this strih.
    assert!(refused(Decoded::Whole(half)));
    assert!(!refused(Decoded::Half(half)));
}

#[test]
fn only_an_even_picture_has_a_half() {
    let half = |width, height| Size { width, height }.half();
    assert_eq!(half(104, 80), Some(HALF));
    assert_eq!([half(102, 80), half(104, 81)], [None, None]);
}

#[test]
fn what_cannot_be_kept_takes_no_place() {
    let inputs = inputs(SIZE, 1, true);
    let bytes = picture(|_, _| 90);
    let small = Size {
        width: 50,
        height: 80,
    };
    let mut enlarger = enlarger();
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
