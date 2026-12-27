//! Fields that go through an own LUT, as in `views.rs` on the Vulkan that computes on the processor.

use std::sync::Arc;

use vs_gpu::{Error, Field, Inputs, LUT_SIDE, Lut, Plan, Size, Tint, Views, ViewsSetup};

use crate::views::{
    PATIENCE, PICTURE, cut, draw, field, keep, noise, odd_scale, open, pixel, rgb, scene, size,
};

/// A LUT with a colour for each colour, from 0 to 1.
fn lut(colour: impl Fn([f64; 3]) -> [f64; 3]) -> Lut {
    let at = |n: usize| n as f64 / (LUT_SIDE - 1) as f64;
    let colours = (0..LUT_SIDE.pow(3)).map(|n| {
        let of = [n, n / LUT_SIDE, n / LUT_SIDE.pow(2)].map(|n| at(n % LUT_SIDE));
        let [r, g, b] = colour(of).map(|one| (one * 1020.0).round() as u32);
        r | g << 10 | b << 20
    });
    colours.collect()
}

/// A LUT in which no colour has anything in common with the one beside it.
fn odd_lut(number: u32) -> Lut {
    let colour = |n: u32| {
        let mixed = (n + number).wrapping_mul(2_654_435_761);
        [mixed >> 22, mixed >> 12, mixed >> 2].map(|one| one % 1024 * 1020 / 1023)
    };
    let colours = (0..LUT_SIDE.pow(3) as u32).map(colour);
    colours.map(|[r, g, b]| r | g << 10 | b << 20).collect()
}

/// What a LUT makes of a colour from 0 to 255: every threshold between two points has one of the 8 points around the
/// colour, and the colour is the mean of them.
fn through(lut: &Lut, colour: [f64; 3]) -> [f64; 3] {
    let last = LUT_SIDE - 1;
    let place = colour.map(|one| one / 255.0 * last as f64);
    let cell = place.map(|at| (at as usize).min(last - 1));
    let part: [f64; 3] = std::array::from_fn(|n| place[n] - cell[n] as f64);
    let mut thresholds = [0.0, part[0], part[1], part[2], 1.0];
    thresholds.sort_by(f64::total_cmp);
    let mut mean = [0.0; 3];
    for pair in thresholds.windows(2) {
        let beyond: [usize; 3] =
            std::array::from_fn(|n| cell[n] + usize::from(part[n] >= pair[1] && part[n] > 0.0));
        let packed = lut[beyond[0] + LUT_SIDE * (beyond[1] + LUT_SIDE * beyond[2])];
        for (n, mean) in mean.iter_mut().enumerate() {
            let level = f64::from(packed >> (10 * n) & 1023) / 4.0;
            *mean += (pair[1] - pair[0]) * level;
        }
    }
    mean
}

fn with_luts(inputs: &Inputs, sizes: &[Size], luts: usize) -> Views {
    let setup = ViewsSetup {
        views: sizes.to_vec(),
        pictures: 2,
        slots: 1,
        scales: vec![odd_scale(200)],
        luts,
    };
    inputs.views(&setup).unwrap()
}

/// A picture in which every pixel is of another colour, and the colours of its pixels before they are rounded.
fn colourful(picture: Size) -> (Vec<u8>, Vec<[f64; 3]>) {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let mut bytes = noise(picture, 11);
    // Two pixels beside each other have the same red and blue, and all of them are really there.
    let (luma, chroma) = bytes.split_at_mut(width * height);
    luma.iter_mut().for_each(|y| *y = 16 + *y % 220);
    chroma.iter_mut().for_each(|c| *c = 88 + *c % 80);
    let of = |n: usize| {
        let at = n / width * (width / 2) + n % width / 2;
        let [y, u, v] = [luma[n], chroma[at], chroma[width * height / 2 + at]];
        rgb(f64::from(y), f64::from(u), f64::from(v))
    };
    let colours = (0..width * height).map(of).collect();
    (bytes, colours)
}

#[test]
fn a_field_goes_through_a_lut() {
    let picture = size(64, 32);
    let (inputs, _renderer) = open(picture, 1);
    let (bytes, colours) = colourful(picture);
    let plan = Plan::cut(keep(&inputs, picture, &bytes));
    let tints = [
        ("nothing", lut(|colour| colour)),
        ("red and blue", lut(|[r, g, b]| [b, g, r])),
        (
            "a look",
            lut(|[r, g, b]| [r * r, g.sqrt(), 0.8 * b + 0.2 * g]),
        ),
        ("noise", odd_lut(3)),
    ];
    let mut views = with_luts(&inputs, &[picture], 1);
    for (slot, (name, lut)) in tints.into_iter().enumerate() {
        let whole = Field {
            tint: Tint::Lut(Arc::clone(&lut)),
            ..field(0, 0, picture, plan.clone())
        };
        let drawn = draw(&mut views, slot as u64, scene(picture, vec![whole]));
        for (n, colour) in colours.iter().enumerate() {
            let wanted = match name {
                "nothing" => *colour,
                "red and blue" => [colour[2], colour[1], colour[0]],
                _ => through(&lut, *colour),
            };
            let [r, g, b, a] = drawn[n * 4..][..4] else {
                unreachable!()
            };
            assert_eq!(a, 255);
            for (found, wanted) in [r, g, b].into_iter().zip(wanted) {
                let far = (f64::from(found) - wanted).abs();
                assert!(far < 1.0, "{name}: {:?}, not {wanted:?}", [r, g, b]);
            }
        }
    }
}

#[test]
fn black_white_and_the_full_colours_are_points_of_a_lut() {
    let (inputs, _renderer) = open(PICTURE, 2);
    let odd = odd_lut(77);
    let mut views = with_luts(&inputs, &[PICTURE], 1);
    let last = LUT_SIDE - 1;
    // Far outside of the range, so that nothing is rounded.
    for (slot, (colour, point)) in [
        ([0, 128, 128], 0),
        ([255, 128, 128], LUT_SIDE.pow(3) - 1),
        ([45, 0, 255], last),
        ([16, 255, 110], last * LUT_SIDE.pow(2)),
    ]
    .into_iter()
    .enumerate()
    {
        let whole = Field {
            tint: Tint::Lut(Arc::clone(&odd)),
            ..field(0, 0, PICTURE, cut(&inputs, colour))
        };
        let drawn = draw(&mut views, slot as u64, scene(PICTURE, vec![whole]));
        let wanted = [0, 10, 20].map(|by| (odd[point] >> by & 1023).midpoint(1) / 2);
        let found = pixel(&drawn, PICTURE.width, 9, 9);
        let far = |(found, wanted): (&u8, u32)| u32::from(*found).abs_diff(wanted) <= 1;
        assert!(
            found.iter().zip(wanted).all(far),
            "{found:?}, not {wanted:?}"
        );
    }
}

/// The brightness of a grey, which is a LUT here.
fn flat(level: f64) -> Lut {
    lut(|_| [level, 0.0, 0.0])
}

#[test]
fn every_field_has_its_own_lut() {
    let (inputs, _renderer) = open(PICTURE, 1);
    let plan = cut(&inputs, [100, 128, 128]);
    let small = size(16, 8);
    let view = size(16, 40);
    let mut views = with_luts(&inputs, &[view, view], 2);
    let (dark, light) = (flat(0.2), flat(0.8));
    let fields = |tints: Vec<Tint>| {
        let fields = tints.into_iter().zip(0..).map(|(tint, n)| Field {
            tint,
            ..field(0, 8 * n, small, plan.clone())
        });
        scene(view, fields.collect())
    };
    let reds = |view: &[u8]| -> Vec<u8> { view.chunks(16 * 8 * 4).map(|all| all[0]).collect() };
    let (dark_tint, light_tint) = (Tint::Lut(dark.clone()), Tint::Lut(light.clone()));
    let first = fields(vec![
        dark_tint.clone(),
        Tint::Own,
        light_tint.clone(),
        Tint::Scale(0),
        dark_tint.clone(),
    ]);
    let second = fields(vec![light_tint.clone(), dark_tint.clone()]);
    views
        .draw(0, &[Some(first), Some(second.clone())], vec![])
        .unwrap();
    let drawn = views.finish(0, PATIENCE).unwrap();
    assert_eq!(reds(drawn.view(0).unwrap()), [51, 98, 204, 100, 51]);
    assert_eq!(reds(drawn.view(1).unwrap())[..2], [204, 51]);

    // The other view alone, so that the LUTs have changed their places. And one of them is another one.
    views.draw(1, &[None, Some(second)], vec![]).unwrap();
    let drawn = views.finish(1, PATIENCE).unwrap();
    assert_eq!(reds(drawn.view(1).unwrap())[..2], [204, 51]);
    let third = fields(vec![light_tint, Tint::Lut(flat(0.4))]);
    // Twice, the second time with the LUTs that are on the card.
    for slot in [2, 3] {
        views
            .draw(slot, &[None, Some(third.clone())], vec![])
            .unwrap();
        let drawn = views.finish(slot, PATIENCE).unwrap();
        assert_eq!(reds(drawn.view(1).unwrap())[..2], [204, 102]);
    }
}

#[test]
fn there_is_room_for_so_many_luts_and_each_has_its_size() {
    let (inputs, _renderer) = open(PICTURE, 1);
    let plan = cut(&inputs, [100, 128, 128]);
    let small = size(8, 8);
    let with = |luts: &[&Lut]| {
        let fields = luts.iter().zip(0..).map(|(lut, n)| Field {
            tint: Tint::Lut(Arc::clone(lut)),
            ..field(8 * n, 0, small, plan.clone())
        });
        [Some(scene(PICTURE, fields.collect()))]
    };
    let (one, two) = (flat(0.1), flat(0.2));
    let mut views = with_luts(&inputs, &[PICTURE], 1);
    assert!(matches!(
        views.draw(0, &with(&[&one, &two]), vec![]),
        Err(Error::Full)
    ));
    views.draw(0, &with(&[&one, &one]), vec![]).unwrap();
    views.finish(0, PATIENCE).unwrap();
    for length in [0, one.len() - 1, one.len() + 1] {
        let wrong: Lut = vec![0; length].into();
        let drawn = views.draw(1, &with(&[&wrong]), vec![]);
        assert!(matches!(drawn, Err(Error::WrongScene)), "{length}");
    }
    let mut none = with_luts(&inputs, &[PICTURE], 0);
    assert!(matches!(
        none.draw(0, &with(&[&one]), vec![]),
        Err(Error::Full)
    ));
}
