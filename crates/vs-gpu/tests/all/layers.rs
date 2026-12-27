//! What lies over a camera: pages and NDI pictures with transparency, on the Vulkan of the processor.

use std::sync::Arc;
use std::time::Duration;

use vs_gpu::{
    Choice, Error, Field, Form, Inputs, Kept, Layer, Layers, Overlay, Plan, Renderer, Scene, Setup,
    Share, Side, Size, Tint, ViewsSetup, cpu,
};

/// Rows that do not end with a whole word.
const SIZE: Size = Size {
    width: 6,
    height: 4,
};
const PATIENCE: Duration = Duration::from_secs(20);
const CLEAR: [u8; 4] = [0; 4];

fn open(size: Size, layers: usize) -> (Inputs, Renderer) {
    vs_gpu::open(&Setup {
        choice: Choice::Software,
        size,
        pictures: 4,
        layers,
        slots: 1,
    })
    .expect("Vulkan on the processor")
}

/// A camera whose bytes are all different.
fn camera(inputs: &Inputs, size: Size, number: usize) -> Kept {
    let bytes: Vec<u8> = (0..size.bytes())
        .map(|i| (16 + (i * 7 + number * 50) % 220) as u8)
        .collect();
    inputs.keep(&size.split(&bytes).unwrap()).unwrap()
}

fn grey(inputs: &Inputs, size: Size, level: u8) -> Kept {
    let mut bytes = vec![128; size.bytes()];
    bytes[..size.bytes() / 2].fill(level);
    inputs.keep(&size.split(&bytes).unwrap()).unwrap()
}

/// A layer in which every pixel is the same.
fn even(layers: &mut Layers, size: Size, form: Form, pixel: [u8; 4]) -> Layer {
    let pixels = pixel.repeat((size.width * size.height) as usize);
    let stride = size.width as usize * 4;
    layers.make(size, form, stride, &pixels).unwrap()
}

fn program(renderer: &mut Renderer, plan: Plan) -> Vec<u8> {
    renderer.render(0, plan).unwrap();
    let program = renderer.finish(0, PATIENCE).unwrap().picture;
    [program.y, program.u, program.v].concat()
}

fn over(picture: Kept, layers: &[(&Layer, Share)]) -> Side {
    let over = layers
        .iter()
        .map(|(layer, share)| ((*layer).clone(), *share));
    Side {
        picture,
        over: over.collect(),
    }
}

fn whole() -> Share {
    Share::of(1, 1)
}

/// BT.709 in the limited range, from colours between 0 and 1.
fn yuv([r, g, b]: [f64; 3]) -> [f64; 3] {
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [
        16.0 + 219.0 * y,
        128.0 + 224.0 * (b - y) / 1.8556,
        128.0 + 224.0 * (r - y) / 1.5748,
    ]
}

#[test]
fn a_layer_that_covers_all_has_the_right_colours() {
    let (inputs, mut renderer) = open(SIZE, 2);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let luma = SIZE.bytes() / 2;
    for rgb in [
        [255, 255, 255],
        [0, 0, 0],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [200, 30, 90],
    ] {
        let [r, g, b] = rgb;
        let exact = yuv(rgb.map(|c| f64::from(c) / 255.0));
        for (form, pixel) in [
            (Form::Rgba, [r, g, b, 255]),
            (Form::BgraStraight, [b, g, r, 255]),
            // The last byte has no meaning.
            (Form::Bgrx, [b, g, r, 0]),
        ] {
            let layer = even(&mut layers, SIZE, form, pixel);
            let side = over(camera(&inputs, SIZE, 0), &[(&layer, whole())]);
            let got = program(&mut renderer, Plan::cut(side));
            let planes = [&got[..luma], &got[luma..luma * 3 / 2], &got[luma * 3 / 2..]];
            for (plane, exact) in planes.into_iter().zip(exact) {
                assert!(plane.iter().all(|byte| *byte == plane[0]), "{got:?}");
                let off = (f64::from(plane[0]) - exact).abs();
                assert!(off < 0.6, "{rgb:?} as {form:?} gave {got:?}, not {exact}");
            }
        }
    }
}

/// Every pixel has its own place, also the two that share their colour.
#[test]
fn each_pixel_covers_what_is_under_it() {
    let (inputs, mut renderer) = open(SIZE, 2);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let kept = camera(&inputs, SIZE, 0);
    let under = {
        let p = kept.picture();
        [p.y, p.u, p.v].concat()
    };
    let (width, count) = (SIZE.width as usize, (SIZE.width * SIZE.height) as usize);
    let stride = width * 4 + 8;
    for lit in 0..count {
        // Its rows are longer than the picture, and the rest must not be seen.
        let mut pixels = vec![255; stride * SIZE.height as usize];
        for i in 0..count {
            let at = i / width * stride + i % width * 4;
            let white = if i == lit { [255; 4] } else { CLEAR };
            pixels[at..at + 4].copy_from_slice(&white);
        }
        let layer = layers.make(SIZE, Form::Rgba, stride, &pixels).unwrap();
        let side = over(kept.clone(), &[(&layer, whole())]);
        let got = program(&mut renderer, Plan::cut(side));
        let mut expected = under.clone();
        expected[lit] = 235;
        // White is without colour, and the pixel covers one half of what the two share.
        for at in [count + lit / 2, count * 3 / 2 + lit / 2] {
            let half = (f64::from(under[at]) * 127.0 / 255.0 + 128.0 * 128.0 / 255.0).round();
            let off = f64::from(got[at]) - half;
            assert!(off.abs() <= 1.0, "{} at {at}, not {half}", got[at]);
            expected[at] = got[at];
        }
        assert_eq!(got, expected, "pixel {lit}");
    }
}

#[test]
fn a_layer_covers_as_much_as_it_says_and_as_much_as_it_is_turned_on() {
    let (inputs, mut renderer) = open(SIZE, 2);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    // White that covers 40 %: as a page draws it, and as NDI sends it.
    let page = even(&mut layers, SIZE, Form::Rgba, [102; 4]);
    let ndi = even(&mut layers, SIZE, Form::BgraStraight, [255, 255, 255, 102]);
    let mut level = |layer: &Layer, share| {
        let side = over(grey(&inputs, SIZE, 35), &[(layer, share)]);
        let got = program(&mut renderer, Plan::cut(side));
        let (luma, colour) = got.split_at(SIZE.bytes() / 2);
        assert!(luma.iter().all(|byte| *byte == luma[0]), "{got:?}");
        assert!(colour.iter().all(|byte| *byte == 128), "{got:?}");
        luma[0]
    };
    // Each is somewhere else on the card.
    assert_ne!(format!("{page:?}"), format!("{ndi:?}"));
    for layer in [&page, &ndi] {
        assert!(format!("{layer:?}").starts_with("Layer(at "));
        assert_eq!(level(layer, whole()), 35 + 80);
        assert_eq!(level(layer, Share::of(1, 2)), 35 + 40);
        assert_eq!(level(layer, Share::of(0, 2)), 35);
    }
}

/// What the page paints brighter than it covers would shine through everything else.
#[test]
fn colours_that_are_not_multiplied_do_no_harm() {
    let (inputs, mut renderer) = open(SIZE, 1);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let wrong = even(&mut layers, SIZE, Form::Rgba, [255, 255, 255, 10]);
    let side = over(grey(&inputs, SIZE, 235), &[(&wrong, whole())]);
    let got = program(&mut renderer, Plan::cut(side));
    assert!(got[..SIZE.bytes() / 2].iter().all(|byte| *byte == 235));
}

#[test]
fn a_layer_with_nothing_in_it_changes_no_byte() {
    let size = Size::FULL_HD;
    let (inputs, mut renderer) = open(size, 1);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let clear = even(&mut layers, size, Form::Rgba, CLEAR);
    let kept = [camera(&inputs, size, 0), camera(&inputs, size, 1)];
    let bare = Plan::fade(kept[0].clone(), kept[1].clone(), Share::of(1, 3));
    let mut plan = bare.clone();
    assert_eq!(plan.sides_mut().count(), 2);
    for side in plan.sides_mut() {
        side.over = vec![(clear.clone(), whole()); Side::OVER];
    }
    let mut reference = vec![0; size.bytes()];
    // The processor has no layers, so it makes the same of both.
    cpu::mix(&plan, &mut size.split_mut(&mut reference).unwrap()).unwrap();
    assert!(program(&mut renderer, plan) == reference);
    assert!(program(&mut renderer, bare) == reference);
}

#[test]
fn the_later_layer_lies_above() {
    let (inputs, mut renderer) = open(SIZE, 2);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let white = even(&mut layers, SIZE, Form::Rgba, [255; 4]);
    let black = even(&mut layers, SIZE, Form::Rgba, [0, 0, 0, 255]);
    let mut luma = |list: &[(&Layer, Share)]| {
        let side = over(camera(&inputs, SIZE, 0), list);
        program(&mut renderer, Plan::cut(side))[0]
    };
    let half = Share::of(1, 2);
    assert_eq!(luma(&[(&white, whole()), (&black, whole())]), 16);
    assert_eq!(luma(&[(&black, whole()), (&white, whole())]), 235);
    // The middle between 16 and 235, and then the middle between that and black.
    assert_eq!(luma(&[(&black, whole()), (&white, half)]), 126);
    let three = [(&black, whole()), (&white, half), (&black, half)];
    assert_eq!(luma(&three), 71);
    // One that is off does not count, wherever it is.
    let off = Share::of(0, 1);
    let four = [&[(&white, off)], &three[..], &[(&white, off)]].concat();
    assert_eq!(luma(&four), 71);
    // Each place counts, and each above those before it.
    for n in 0..Side::OVER {
        let mut all = [(&white, off); Side::OVER];
        all[n].1 = whole();
        assert_eq!(luma(&all), 235, "place {n}");
        all[..n].fill((&black, whole()));
        all[n].1 = half;
        assert_eq!(
            luma(&all[..n + 1]),
            if n == 0 { luma(&[(&white, half)]) } else { 126 }
        );
    }
}

#[test]
fn each_side_of_a_fade_has_its_own_layers() {
    let (inputs, mut renderer) = open(SIZE, 2);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let white = even(&mut layers, SIZE, Form::Rgba, [255; 4]);
    let black = even(&mut layers, SIZE, Form::Rgba, [0, 0, 0, 255]);
    let mut luma = |from: &[(&Layer, Share)], to: &[(&Layer, Share)], share| {
        let [from, to] = [(from, 50), (to, 150)].map(|(list, level)| {
            // Both are over a camera of their own.
            over(grey(&inputs, SIZE, level), list)
        });
        program(&mut renderer, Plan::fade(from, to, share))[0]
    };
    let quarter = Share::of(1, 4);
    let on = [(&white, whole())];
    let off = [(&black, whole())];
    assert_eq!(luma(&[], &[], quarter), 75);
    assert_eq!(luma(&on, &[], quarter), 214);
    assert_eq!(luma(&[], &on, quarter), 96);
    assert_eq!(luma(&off, &on, quarter), 71);
    // CG that is over both cameras stands still.
    assert_eq!(luma(&on, &on, quarter), 235);
}

/// The preview and the multiview show the same as the program will.
#[test]
fn a_field_of_a_view_looks_like_the_program() {
    let (inputs, mut renderer) = open(SIZE, 3);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let count = (SIZE.width * SIZE.height) as usize;
    let mut make = |seed: usize| {
        let pixels: Vec<u8> = (0..count)
            .flat_map(|i| {
                let covers = ((i * 37 + seed * 91) % 256) as u8;
                let colour = |n: usize| ((i * 53 + n * 77 + seed) % (covers as usize + 1)) as u8;
                [colour(1), colour(2), colour(3), covers]
            })
            .collect();
        let stride = SIZE.width as usize * 4;
        layers.make(SIZE, Form::Rgba, stride, &pixels).unwrap()
    };
    let made = [make(1), make(2), make(3)];
    let half = Share::of(1, 2);
    // As many as there can be.
    let few = Share::of(1, 5);
    let list = [
        (&made[0], whole()),
        (&made[1], half),
        (&made[2], whole()),
        (&made[1], few),
        (&made[0], half),
        (&made[2], few),
    ];
    let from: Side = over(camera(&inputs, SIZE, 1), &list);
    assert_eq!(from.over.len(), Side::OVER);
    let to = over(camera(&inputs, SIZE, 2), &[(&made[1], whole())]);
    let plans = [
        Plan::cut(from.clone()),
        Plan::fade(from, to, Share::of(1, 3)),
    ];
    // The field is once as big as the picture, once smaller.
    for size in [
        SIZE,
        Size {
            width: 2,
            height: 1,
        },
    ] {
        let mut views = inputs
            .views(&ViewsSetup {
                views: vec![size],
                pictures: 2,
                slots: 1,
                scales: vec![],
                luts: 0,
            })
            .unwrap();
        for plan in &plans {
            let mut draw = |plan: Plan| {
                let scene = Scene {
                    fields: vec![Field {
                        x: 0,
                        y: 0,
                        size,
                        plan,
                        tint: Tint::Own,
                    }],
                    over: Arc::new(Overlay::clear(size)),
                    patches: Vec::new(),
                    is_read: true,
                };
                views.draw(0, &[Some(scene)], vec![]).unwrap();
                let drawn = views.finish(0, PATIENCE).unwrap();
                drawn.view(0).unwrap().to_vec()
            };
            let layered = draw(plan.clone());
            let made = program(&mut renderer, plan.clone());
            let kept = inputs.keep(&SIZE.split(&made).unwrap()).unwrap();
            assert_eq!(layered, draw(Plan::cut(kept)), "{size}");
        }
    }
}

#[test]
fn a_layer_stays_until_nobody_needs_it() {
    let (inputs, mut renderer) = open(SIZE, 2);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let mut other = inputs.layers(PATIENCE).unwrap();
    let pixels = [255; 6 * 4 * 4];
    let last = even(&mut layers, SIZE, Form::Rgba, [255; 4]);
    for n in 0..20 {
        // Any of them can take the free place.
        let one = if n % 2 == 0 { &mut layers } else { &mut other };
        let taken = even(one, SIZE, Form::Rgba, [0, 0, 0, 255]);
        let full = one.make(SIZE, Form::Rgba, 24, &pixels);
        assert!(matches!(full, Err(Error::Full)));
        drop(taken);
    }
    // The card holds it for as long as the slot is there.
    let side = over(camera(&inputs, SIZE, 0), &[(&last, whole())]);
    assert_eq!(program(&mut renderer, Plan::cut(side))[0], 235);
    drop(last);
    let _second = even(&mut layers, SIZE, Form::Rgba, CLEAR);
    let full = layers.make(SIZE, Form::Rgba, 24, &pixels);
    assert!(matches!(full, Err(Error::Full)));
    program(&mut renderer, Plan::cut(camera(&inputs, SIZE, 0)));
    even(&mut layers, SIZE, Form::Rgba, CLEAR);
}

#[test]
fn what_does_not_fit_is_refused() {
    let (inputs, mut renderer) = open(SIZE, 1);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let pixels = [9; 6 * 4 * 4];
    let turned = Size {
        width: 4,
        height: 6,
    };
    let mut make = |size, stride, pixels: &[u8]| {
        let made = layers.make(size, Form::Bgrx, stride, pixels);
        made.map(drop)
    };
    for (size, stride, pixels) in [
        (turned, 16, &pixels[..]),
        (SIZE, 23, &pixels[..]),
        (SIZE, 24, &pixels[1..]),
    ] {
        let e = make(size, stride, pixels).unwrap_err();
        assert!(matches!(e, Error::WrongPixels(SIZE)), "{e}");
    }
    // The last row may end with the picture.
    let long = [9; 28 * 3 + 24];
    make(SIZE, 28, &long).unwrap();
    make(SIZE, 24, &pixels).unwrap();

    let layer = even(&mut layers, SIZE, Form::Rgba, [255; 4]);
    let side = over(
        camera(&inputs, SIZE, 0),
        &[(&layer, whole()); Side::OVER + 1],
    );
    let e = renderer.render(0, Plan::cut(side)).unwrap_err();
    assert!(matches!(e, Error::TooManyLayers));

    let (others, _renderer) = open(SIZE, 1);
    assert!(inputs.has_layer(&layer) && !others.has_layer(&layer));
    assert!(layers.are_of(&inputs) && !layers.are_of(&others));
    let mut foreign = others.layers(PATIENCE).unwrap();
    let foreign = even(&mut foreign, SIZE, Form::Rgba, [255; 4]);
    let side = over(camera(&inputs, SIZE, 0), &[(&foreign, whole())]);
    let e = renderer.render(0, Plan::cut(side)).unwrap_err();
    assert!(matches!(e, Error::OtherCard));

    let without = Inputs::without_card(SIZE, 1).unwrap();
    assert!(matches!(without.layers(PATIENCE), Err(Error::WithoutCard)));
}

#[test]
fn without_places_there_are_no_layers() {
    let (inputs, _renderer) = open(SIZE, 0);
    let mut layers = inputs.layers(PATIENCE).unwrap();
    let made = layers.make(SIZE, Form::Rgba, 24, &[0; 96]);
    assert!(matches!(made, Err(Error::Full)));
}

#[test]
fn a_plan_is_taken_over_to_another_card_without_its_layers() {
    let (before, _old) = open(SIZE, 1);
    let (inputs, _renderer) = open(SIZE, 1);
    let of = |inputs: &Inputs| {
        let mut layers = inputs.layers(PATIENCE).unwrap();
        even(&mut layers, SIZE, Form::Rgba, [9, 9, 9, 90])
    };
    let (old, new) = (of(&before), of(&inputs));
    let from = over(
        camera(&before, SIZE, 1),
        &[(&old, whole()), (&new, whole())],
    );
    let here = camera(&inputs, SIZE, 2);
    let plan = Plan::fade(from.clone(), here.clone(), Share::of(1, 3));

    let mut own = inputs.with_own(&plan).unwrap();
    assert_eq!(own.fade.as_ref().unwrap().1, Share::of(1, 3));
    let sides: Vec<_> = own.sides_mut().collect();
    let was = [&from.picture, &here];
    for (side, was) in sides.iter().zip(was) {
        assert!(inputs.has(&side.picture));
        assert_eq!(side.picture.picture(), was.picture());
    }
    let over: Vec<_> = sides[0].over.iter().collect();
    assert_eq!(over.len(), 1);
    assert!(inputs.has_layer(&over[0].0));
    // What is here already does not need a second place: three of the four are taken, with the one below.
    let _last = [camera(&inputs, SIZE, 3), inputs.own(&here).unwrap()];
    assert!(inputs.own(&from.picture).is_ok());
}
