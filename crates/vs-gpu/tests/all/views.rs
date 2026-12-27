//! The views from the card, on the Vulkan that computes on the processor. Without that driver
//! (Ubuntu: `mesa-vulkan-drivers`) these tests fail.

use std::sync::Arc;
use std::time::Duration;

use vs_gpu::{
    Choice, Colours, Error, Field, Inputs, Kept, LUT_SIDE, Lut, Overlay, Patch, Plan, Renderer,
    Scale, Scene, Setup, Share, ShareName, Size, Tint, Views, ViewsSetup,
};

const PICTURE: Size = size(64, 36);
/// Long enough for a busy computer; a test that needs it all fails.
const PATIENCE: Duration = Duration::from_secs(20);

const fn size(width: u32, height: u32) -> Size {
    Size { width, height }
}

fn open(picture: Size, pictures: usize) -> (Inputs, Renderer) {
    vs_gpu::open(&Setup {
        choice: Choice::Software,
        size: picture,
        pictures,
        layers: 0,
        slots: 1,
    })
    .expect("Vulkan on the processor")
}

fn views(inputs: &Inputs, views: &[Size], pictures: usize, slots: usize) -> Views {
    let setup = ViewsSetup {
        views: views.to_vec(),
        pictures,
        slots,
        scales: vec![],
        luts: 0,
    };
    inputs.views(&setup).unwrap()
}

fn field(x: u32, y: u32, size: Size, plan: Plan) -> Field {
    Field {
        x,
        y,
        size,
        plan,
        tint: Tint::Own,
    }
}

fn nothing_over(view: Size) -> Arc<Overlay> {
    let pixels = vec![0; (view.width * view.height * 4) as usize];
    Arc::new(Overlay::new(view, pixels).unwrap())
}

fn scene(view: Size, fields: Vec<Field>) -> Scene {
    Scene {
        fields,
        over: nothing_over(view),
        patches: Vec::new(),
        is_read: true,
    }
}

/// A picture of one colour.
fn plain(size: Size, [y, u, v]: [u8; 3]) -> Vec<u8> {
    let luma = size.bytes() / 2;
    [vec![y; luma], vec![u; luma / 2], vec![v; luma / 2]].concat()
}

/// A picture without a pattern, another one for every number.
fn noise(size: Size, number: u64) -> Vec<u8> {
    let mut state = number.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..size.bytes())
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        })
        .collect()
}

fn keep(inputs: &Inputs, size: Size, bytes: &[u8]) -> Kept {
    inputs.keep(&size.split(bytes).unwrap()).unwrap()
}

fn cut(inputs: &Inputs, colour: [u8; 3]) -> Plan {
    Plan::cut(keep(inputs, PICTURE, &plain(PICTURE, colour)))
}

/// Draws one slot with one view.
fn draw(views: &mut Views, slot: u64, scene: Scene) -> Vec<u8> {
    views.draw(slot, &[Some(scene)], vec![]).unwrap();
    let drawn = views.finish(slot, PATIENCE).unwrap();
    drawn.view(0).unwrap().to_vec()
}

fn pixel(view: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    view[at..at + 4].try_into().unwrap()
}

/// The average of a plane under the rectangle from `(x, y)`, everything measured in its pixels, as a whole
/// number. A half goes up, also when the sum came out a hair below it.
fn average(plane: &[u8], width: u32, (x, y): (f64, f64), (w, h): (f64, f64)) -> f64 {
    let covered = |i: u32, from: f64, length: f64| {
        (f64::from(i + 1).min(from + length) - f64::from(i).max(from)).max(0.0)
    };
    let mut sum = 0.0;
    for line in y.floor() as u32..(y + h).ceil() as u32 {
        for i in x.floor() as u32..(x + w).ceil() as u32 {
            let part = covered(i, x, w) * covered(line, y, h);
            if part > 1e-9 {
                sum += part * f64::from(plane[(line * width + i) as usize]);
            }
        }
    }
    (sum / (w * h) + 1e-7).round()
}

/// BT.709 in the limited range, as the standard writes it.
fn rgb(y: f64, u: f64, v: f64) -> [f64; 3] {
    let y = (y - 16.0) / 219.0;
    let (u, v) = ((u - 128.0) / 224.0, (v - 128.0) / 224.0);
    let (red, blue) = (0.2126, 0.0722);
    let r = y + 2.0 * (1.0 - red) * v;
    let b = y + 2.0 * (1.0 - blue) * u;
    let g = (y - red * r - blue * b) / (1.0 - red - blue);
    [r, g, b].map(|c| (c * 255.0).clamp(0.0, 255.0))
}

#[test]
fn a_field_is_the_picture_in_its_size() {
    let bytes = noise(PICTURE, 7);
    let (inputs, _renderer) = open(PICTURE, 1);
    let kept = keep(&inputs, PICTURE, &bytes);
    let planes = PICTURE.split(&bytes).unwrap();
    // Smaller in both directions by parts of a pixel, as big as the picture, and bigger.
    for of in [size(27, 13), PICTURE, size(150, 40), size(1, 1)] {
        let view = size(of.width + 5, of.height + 3);
        let mut views = views(&inputs, &[view], 1, 1);
        let plan = Plan::cut(kept.clone());
        let drawn = draw(&mut views, 0, scene(view, vec![field(3, 2, of, plan)]));
        let (w, h) = (
            f64::from(PICTURE.width) / f64::from(of.width),
            f64::from(PICTURE.height) / f64::from(of.height),
        );
        for y in 0..view.height {
            for x in 0..view.width {
                let [r, g, b, a] = pixel(&drawn, view.width, x, y);
                assert_eq!(a, 255);
                let inside = (3..3 + of.width).contains(&x) && (2..2 + of.height).contains(&y);
                if !inside {
                    assert_eq!([r, g, b], [0; 3], "{of} at {x} {y}");
                    continue;
                }
                let (column, row) = (f64::from(x - 3), f64::from(y - 2));
                let luma = average(planes.y, PICTURE.width, (column * w, row * h), (w, h));
                let half = (w / 2.0, h);
                let at = (column * half.0, row * h);
                let chroma = |plane| average(plane, PICTURE.width / 2, at, half);
                let wanted = rgb(luma, chroma(planes.u), chroma(planes.v));
                for (got, wanted) in [r, g, b].into_iter().zip(wanted) {
                    assert!(
                        (f64::from(got) - wanted).abs() <= 0.51,
                        "{of} at {x} {y}: {got}, not {wanted}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_colours_are_those_of_the_standard() {
    let (inputs, _renderer) = open(PICTURE, 2);
    let view = size(8, 8);
    let mut views = views(&inputs, &[view], 1, 1);
    let mut slot = 0;
    let mut colour = |yuv| {
        let whole = field(0, 0, view, cut(&inputs, yuv));
        slot += 1;
        pixel(&draw(&mut views, slot, scene(view, vec![whole])), 8, 5, 5)
    };
    assert_eq!(colour([16, 128, 128]), [0, 0, 0, 255]);
    assert_eq!(colour([235, 128, 128]), [255, 255, 255, 255]);
    assert_eq!(colour([126, 128, 128]), [128, 128, 128, 255]);
    // Blacker than black and whiter than white.
    assert_eq!(colour([0, 128, 128]), [0, 0, 0, 255]);
    assert_eq!(colour([255, 128, 128]), [255, 255, 255, 255]);
    // The colour bars of BT.709.
    assert_eq!(colour([63, 102, 240]), [255, 1, 0, 255]);
    assert_eq!(colour([173, 42, 26]), [0, 255, 1, 255]);
    assert_eq!(colour([32, 240, 118]), [1, 0, 255, 255]);
}

#[test]
fn a_fade_looks_like_the_program() {
    let (inputs, _renderer) = open(PICTURE, 2);
    let mut views = views(&inputs, &[PICTURE], 2, 1);
    let kept = |level| keep(&inputs, PICTURE, &plain(PICTURE, [level, 128, 128]));
    let (dark, bright) = (kept(16), kept(235));
    for (part, wanted) in [(0, 0), (1, 64), (2, 128), (4, 255)] {
        let share = Share::of(part, 4);
        let plan = Plan::fade(dark.clone(), bright.clone(), share);
        let fields = vec![field(0, 0, PICTURE, plan)];
        let drawn = draw(&mut views, part, scene(PICTURE, fields));
        let [r, g, b, _] = pixel(&drawn, PICTURE.width, 40, 20);
        assert_eq!([r, g, b], [wanted; 3], "{part} of 4");
    }
}

#[test]
fn a_later_field_lies_over_an_earlier_one() {
    let (inputs, _renderer) = open(PICTURE, 3);
    let view = size(300, 200);
    let mut views = views(&inputs, &[view], 3, 1);
    let plan = |level| cut(&inputs, [level, 128, 128]);
    let fields = vec![
        field(0, 0, size(300, 200), plan(235)),
        field(10, 20, size(200, 100), plan(126)),
        field(50, 60, size(200, 100), plan(16)),
    ];
    let drawn = draw(&mut views, 0, scene(view, fields));
    let level = |x, y| pixel(&drawn, view.width, x, y)[1];
    assert_eq!([level(9, 20), level(10, 19), level(210, 20)], [255; 3]);
    assert_eq!([level(10, 20), level(209, 59), level(49, 119)], [128; 3]);
    assert_eq!([level(50, 60), level(209, 119), level(249, 159)], [0; 3]);
    assert_eq!([level(250, 159), level(249, 160)], [255; 2]);
}

#[test]
fn what_lies_over_the_fields_covers_them_in_part() {
    let (inputs, _renderer) = open(PICTURE, 1);
    let view = size(20, 10);
    let mut views = views(&inputs, &[view], 1, 2);
    let grey = cut(&inputs, [126, 128, 128]);
    let with = |pixels: &[(usize, [u8; 4])]| {
        let mut all = vec![0; 20 * 10 * 4];
        for (at, pixel) in pixels {
            all[at * 4..at * 4 + 4].copy_from_slice(pixel);
        }
        Scene {
            fields: vec![field(0, 0, size(20, 5), grey.clone())],
            over: Arc::new(Overlay::new(view, all).unwrap()),
            patches: Vec::new(),
            is_read: true,
        }
    };
    let first = with(&[
        (0, [255, 0, 7, 255]),
        (1, [100, 0, 0, 128]),
        (2, [200, 0, 0, 0]),
        (3, [250, 255, 0, 1]),
        (199, [0, 60, 0, 60]),
    ]);
    let second = with(&[(2, [9, 9, 9, 255])]);
    // Each of the two places on the card gets the overlay it needs, also when it changes and comes back.
    for (slot, scene) in [&first, &first, &second, &first, &first, &second]
        .into_iter()
        .enumerate()
    {
        let drawn = draw(&mut views, slot as u64, scene.clone());
        let at = |x, y| pixel(&drawn, view.width, x, y);
        assert_eq!(at(4, 4), [128, 128, 128, 255]);
        assert_eq!(at(4, 5), [0, 0, 0, 255]);
        if Arc::ptr_eq(&scene.over, &second.over) {
            assert_eq!(at(0, 0), [128, 128, 128, 255]);
            assert_eq!(at(2, 0), [9, 9, 9, 255]);
            assert_eq!(at(19, 9), [0, 0, 0, 255]);
        } else {
            assert_eq!(at(0, 0), [255, 0, 7, 255]);
            assert_eq!(at(1, 0), [164, 64, 64, 255]);
            assert_eq!(at(2, 0), [128, 128, 128, 255]);
            assert_eq!(at(3, 0), [255, 255, 127, 255]);
            assert_eq!(at(19, 9), [0, 60, 0, 255]);
        }
    }
}

/// A grey view with a small picture of one colour over the layer of the whole view, at a place.
fn with_patch(inputs: &Inputs, at: [u32; 2], of: Size, colour: [u8; 4]) -> Scene {
    let grey = cut(inputs, [126, 128, 128]);
    let over = Overlay::new(of, colour.repeat(of.width as usize * of.height as usize)).unwrap();
    Scene {
        patches: vec![Patch {
            x: at[0],
            y: at[1],
            over: Arc::new(over),
        }],
        ..scene(size(40, 30), vec![field(0, 0, size(40, 30), grey)])
    }
}

#[test]
fn a_small_picture_lies_over_a_part_of_a_view_and_changes_with_every_slot() {
    let (inputs, _renderer) = open(PICTURE, 12);
    let view = size(40, 30);
    let mut views = views(&inputs, &[view, view], 2, 2);
    let mut scenes = |slot: u64, first: Option<Scene>, second: Option<Scene>| {
        views.draw(slot, &[first, second], Vec::new()).unwrap();
        let drawn = views.finish(slot, PATIENCE).unwrap();
        [0, 1].map(|n| drawn.view(n).map(<[u8]>::to_vec))
    };
    let colour_at = |drawn: &Option<Vec<u8>>, x: usize, y: usize| {
        let at = (y * 40 + x) * 4;
        <[u8; 3]>::try_from(&drawn.as_ref().unwrap()[at..at + 3]).unwrap()
    };
    // It is wider and higher than a group of the shader.
    for (slot, red) in [(0, 200), (1, 90), (2, 255)] {
        let red = [red, 0, 0, 255];
        let first = with_patch(&inputs, [21, 11], size(19, 19), red);
        let second = with_patch(&inputs, [0, 0], size(1, 1), [0, 9, 0, 128]);
        let [first, second] = scenes(slot, Some(first), Some(second));
        for (x, y) in [(21, 11), (39, 11), (21, 29), (39, 29), (30, 20)] {
            assert_eq!(colour_at(&first, x, y), [red[0], 0, 0], "{slot} {x} {y}");
        }
        for (x, y) in [(20, 11), (21, 10), (39, 10), (20, 29), (0, 0)] {
            assert_eq!(colour_at(&first, x, y), [128; 3], "{slot} {x} {y}");
        }
        assert_eq!(colour_at(&second, 0, 0), [64, 73, 64]);
        assert_eq!(colour_at(&second, 1, 0), [128; 3]);
        assert_eq!(colour_at(&second, 0, 1), [128; 3]);
    }
    // And it is gone again.
    let grey = cut(&inputs, [126, 128, 128]);
    let none = scene(view, vec![field(0, 0, view, grey)]);
    let [first, second] = scenes(3, Some(none), None);
    assert_eq!(colour_at(&first, 30, 20), [128; 3]);
    assert_eq!(second, None);
}

#[test]
fn two_small_pictures_lie_over_a_view_and_each_changes_for_itself() {
    let (inputs, _renderer) = open(PICTURE, 12);
    let view = size(40, 30);
    let mut views = views(&inputs, &[view, view], 2, 2);
    let small = |at, colour| {
        let mut scene = with_patch(&inputs, at, size(10, 10), colour);
        scene.patches.remove(0)
    };
    let red = small([5, 5], [200, 0, 0, 255]);
    let green = small([10, 10], [0, 90, 0, 255]);
    let blue = small([10, 10], [0, 0, 77, 255]);
    let none = with_patch(&inputs, [0, 0], size(1, 1), [0; 4]);
    let mut slot = 0;
    let mut draw = |patches: Vec<Patch>| {
        let scene = |patches| Scene {
            patches,
            ..none.clone()
        };
        let scenes = [Some(scene(vec![blue.clone()])), Some(scene(patches))];
        slot += 1;
        views.draw(slot, &scenes, Vec::new())?;
        let drawn = views.finish(slot, PATIENCE)?;
        assert_eq!(pixel(drawn.view(0).unwrap(), 40, 12, 12), [0, 0, 77, 255]);
        let at = |x, y| pixel(drawn.view(1).unwrap(), 40, x, y);
        Ok::<_, Error>([at(6, 6), at(12, 12), at(18, 18), at(25, 25)].map(|[r, g, b, _]| [r, g, b]))
    };
    let (r, g, b, grey) = ([200, 0, 0], [0, 90, 0], [0, 0, 77], [128; 3]);
    // The later one is above. Each of the two places on the card gets what it needs.
    for (patches, expected) in [
        (vec![&red, &green], [r, g, g, grey]),
        (vec![&red, &green], [r, g, g, grey]),
        (vec![&red, &blue], [r, b, b, grey]),
        (vec![&green, &red], [r, r, g, grey]),
        (vec![&red], [r, r, grey, grey]),
        (vec![&red, &green], [r, g, g, grey]),
        (vec![], [grey; 4]),
    ] {
        let patches = patches.into_iter().cloned().collect();
        assert_eq!(draw(patches).unwrap(), expected);
    }
    let three = vec![red.clone(), green.clone(), blue.clone()];
    assert!(matches!(draw(three), Err(Error::WrongScene)));
}

#[test]
fn a_small_picture_has_to_fit() {
    let (inputs, _renderer) = open(PICTURE, 4);
    let mut views = views(&inputs, &[size(40, 30)], 1, 1);
    let mut draw = |at, of| {
        let scene = with_patch(&inputs, at, of, [9; 4]);
        views.draw(0, &[Some(scene)], Vec::new())?;
        views.finish(0, PATIENCE).map(drop)
    };
    draw([0, 0], size(40, 30)).unwrap();
    for (at, of) in [
        ([1, 0], size(40, 30)),
        ([0, 1], size(40, 30)),
        ([40, 0], size(1, 1)),
        ([u32::MAX, 0], size(1, 1)),
    ] {
        assert!(matches!(draw(at, of), Err(Error::WrongScene)), "{at:?}");
    }
}

#[test]
fn a_small_picture_is_not_too_big() {
    let (inputs, _renderer) = open(PICTURE, 4);
    let view = size(1024, 1024);
    let mut views = views(&inputs, &[view], 1, 1);
    let mut draw = |height| {
        let of = size(1024, height);
        let over = Overlay::new(of, vec![7; 1024 * height as usize * 4]).unwrap();
        let patch = Patch {
            x: 0,
            y: 0,
            over: Arc::new(over),
        };
        let scene = Scene {
            patches: vec![patch],
            ..scene(view, Vec::new())
        };
        views.draw(0, &[Some(scene)], Vec::new())?;
        views.finish(0, PATIENCE).map(drop)
    };
    assert_eq!(Patch::most_bytes(size(3840, 2160)), 3840 * 540 * 4);
    assert_eq!(Patch::most_bytes(view), 1024 * 640 * 4);
    draw(640).unwrap();
    assert!(matches!(draw(641), Err(Error::WrongScene)));
}

#[test]
fn a_view_nobody_takes_is_not_drawn() {
    let (inputs, _renderer) = open(PICTURE, 4);
    let (small, big) = (size(16, 9), size(100, 50));
    let mut views = views(&inputs, &[small, big], 2, 1);
    let whole = |view, level| {
        let plan = cut(&inputs, [level, 128, 128]);
        Some(scene(view, vec![field(0, 0, view, plan)]))
    };
    let seen = |views: &Views, slot| {
        let drawn = views.finish(slot, PATIENCE).unwrap();
        assert!(drawn.view(2).is_none());
        [0, 1].map(|number| {
            let view = drawn.view(number)?;
            assert_eq!(view.len(), [16 * 9 * 4, 100 * 50 * 4][number]);
            assert!(view.chunks(4).all(|pixel| pixel == &view[..4]));
            Some(view[0])
        })
    };
    views
        .draw(0, &[whole(small, 16), whole(big, 235)], vec![])
        .unwrap();
    assert_eq!(seen(&views, 0), [Some(0), Some(255)]);
    views.draw(1, &[None, whole(big, 126)], vec![]).unwrap();
    assert_eq!(seen(&views, 1), [None, Some(128)]);
    views.draw(2, &[whole(small, 235), None], vec![]).unwrap();
    assert_eq!(seen(&views, 2), [Some(255), None]);
    views.draw(3, &[None, None], vec![]).unwrap();
    assert_eq!(seen(&views, 3), [None, None]);
    // It is drawn, but not for the processor.
    let mut for_others = whole(small, 235);
    for_others.as_mut().unwrap().is_read = false;
    let scenes = [for_others, whole(big, 126)];
    views.draw(4, &scenes, vec![]).unwrap();
    assert_eq!(seen(&views, 4), [None, Some(128)]);
}

#[test]
fn the_processor_does_not_share_its_pictures() {
    let name = ShareName::under("/nowhere", "vswitcher/multiview").unwrap();
    let (inputs, _renderer) = open(PICTURE, 1);
    let offer = inputs.offer(&name, PICTURE, Colours::Screen, None);
    // Mesa 25 does not have it, Mesa 26 has it and refuses.
    assert!(matches!(offer, Err(Error::CannotShare | Error::Sharing(_))));

    let without_card = Inputs::without_card(PICTURE, 1).unwrap();
    let offer = without_card.offer(&name, PICTURE, Colours::Screen, None);
    assert!(matches!(offer, Err(Error::WithoutCard)));
}

#[test]
fn two_views_of_two_slots_do_not_get_mixed_up() {
    let (inputs, _renderer) = open(PICTURE, 4);
    let sizes = [size(16, 9), size(20, 10)];
    let mut views = views(&inputs, &sizes, 2, 2);
    let slots = [[16, 70], [126, 235]];
    for (slot, levels) in slots.into_iter().enumerate() {
        let scenes = [0, 1].map(|number| {
            let plan = cut(&inputs, [levels[number], 128, 128]);
            let whole = field(0, 0, sizes[number], plan);
            let mut over = vec![0; (sizes[number].width * sizes[number].height * 4) as usize];
            over[..4].copy_from_slice(&[slot as u8, number as u8, 9, 255]);
            Some(Scene {
                fields: vec![whole],
                over: Arc::new(Overlay::new(sizes[number], over).unwrap()),
                patches: Vec::new(),
                is_read: true,
            })
        });
        views.draw(slot as u64, &scenes, vec![]).unwrap();
    }
    for (slot, wanted) in [[0, 63], [128, 255]].into_iter().enumerate() {
        let drawn = views.finish(slot as u64, PATIENCE).unwrap();
        for (number, wanted) in wanted.into_iter().enumerate() {
            let view = drawn.view(number).unwrap();
            assert_eq!(view[..4], [slot as u8, number as u8, 9, 255]);
            assert!(
                view[4..]
                    .chunks(4)
                    .all(|p| p == [wanted, wanted, wanted, 255])
            );
        }
    }
}

#[test]
fn many_fields_with_the_same_picture_need_it_once() {
    let (inputs, _renderer) = open(PICTURE, 3);
    let view = size(40, 10);
    let mut views = views(&inputs, &[view, view], 2, 1);
    let plans = [16, 126, 235].map(|level| cut(&inputs, [level, 128, 128]));
    let row = |numbers: [usize; 4]| {
        let fields = numbers.iter().enumerate();
        let fields = fields.map(|(i, n)| field(i as u32 * 10, 0, size(10, 10), plans[*n].clone()));
        Some(scene(view, fields.collect()))
    };
    views
        .draw(0, &[row([0, 1, 0, 1]), row([1, 1, 0, 0])], vec![])
        .unwrap();
    let drawn = views.finish(0, PATIENCE).unwrap();
    let levels = |number| {
        let view = drawn.view(number).unwrap();
        [5, 15, 25, 35].map(|x| pixel(view, 40, x, 5)[0])
    };
    assert_eq!(levels(0), [0, 128, 0, 128]);
    assert_eq!(levels(1), [128, 128, 0, 0]);

    let third = views.draw(1, &[row([0, 1, 0, 1]), row([1, 1, 0, 2])], vec![]);
    assert!(matches!(third, Err(Error::Full)));
    // What was refused changed nothing.
    assert!(views.finish(0, PATIENCE).is_ok());
}

#[test]
fn a_scene_must_fit_its_view() {
    let (inputs, _renderer) = open(PICTURE, 1);
    let view = size(40, 20);
    let mut views = views(&inputs, &[view], 1, 1);
    let plan = cut(&inputs, [16, 128, 128]);
    let mut try_field = |x, y, of| {
        let scene = scene(view, vec![field(x, y, of, plan.clone())]);
        match views.draw(0, &[Some(scene)], vec![]) {
            Ok(()) => views.finish(0, PATIENCE).is_ok(),
            Err(Error::WrongScene) => false,
            Err(e) => panic!("{e}"),
        }
    };
    assert!(try_field(30, 10, size(10, 10)));
    assert!(!try_field(31, 10, size(10, 10)));
    assert!(!try_field(30, 11, size(10, 10)));
    assert!(!try_field(0, 0, size(0, 10)));
    assert!(!try_field(0, 0, size(10, 0)));
    assert!(!try_field(u32::MAX, 0, size(10, 10)));

    let wrong_over = scene(size(20, 40), Vec::new());
    assert!(matches!(
        views.draw(0, &[Some(wrong_over)], vec![]),
        Err(Error::WrongScene)
    ));
    assert!(matches!(views.draw(0, &[], vec![]), Err(Error::WrongScene)));
    assert!(matches!(
        views.draw(0, &[None, None], vec![]),
        Err(Error::WrongScene)
    ));
    assert!(matches!(
        Overlay::new(view, vec![0; 40 * 20 * 4 - 1]),
        Err(Error::WrongPixels(wrong)) if wrong == view
    ));
}

#[test]
fn views_that_make_no_sense_are_not_opened() {
    let (inputs, _renderer) = open(PICTURE, 1);
    let open = |views: &[Size], pictures, slots| {
        inputs.views(&ViewsSetup {
            views: views.to_vec(),
            pictures,
            slots,
            scales: vec![],
            luts: 0,
        })
    };
    let good = size(40, 20);
    assert!(open(&[good], 1, 1).is_ok());
    assert!(matches!(open(&[], 1, 1), Err(Error::NothingToOpen)));
    assert!(matches!(open(&[good], 0, 1), Err(Error::NothingToOpen)));
    assert!(matches!(open(&[good], 1, 0), Err(Error::NothingToOpen)));
    let setup = ViewsSetup {
        views: vec![good],
        pictures: 1,
        slots: 1,
        scales: vec![],
        luts: 0,
    };
    let without_card = Inputs::without_card(PICTURE, 1).unwrap();
    assert!(matches!(
        without_card.views(&setup),
        Err(Error::WithoutCard)
    ));
    let empty = size(40, 0);
    assert!(matches!(open(&[good, empty], 1, 1), Err(Error::UnusableSize(s)) if s == empty));
    assert!(matches!(
        open(&[good], usize::MAX, 1),
        Err(Error::UnusableSize(PICTURE))
    ));
}

#[test]
fn a_slot_is_there_until_its_place_is_needed() {
    let (inputs, _renderer) = open(PICTURE, 3);
    let view = size(16, 9);
    let mut views = views(&inputs, &[view], 1, 2);
    let levels = [16, 126, 235];
    for (slot, level) in levels.into_iter().enumerate() {
        let plan = cut(&inputs, [level, 128, 128]);
        let scene = scene(view, vec![field(0, 0, view, plan)]);
        if slot == 2 {
            views.finish(0, PATIENCE).unwrap();
        }
        views.draw(slot as u64, &[Some(scene)], vec![]).unwrap();
    }
    let level = |slot| {
        let drawn = views.finish(slot, PATIENCE)?;
        Ok::<_, Error>(drawn.view(0).unwrap()[0])
    };
    assert!(matches!(level(0), Err(Error::NotRendered { slot: 0 })));
    assert_eq!(level(1).unwrap(), 128);
    assert_eq!(level(2).unwrap(), 255);
    assert!(matches!(level(3), Err(Error::NotRendered { slot: 3 })));
    // The card holds the pictures of the two slots, and nobody that of the first.
    let grey = plain(PICTURE, [1, 128, 128]);
    let picture = PICTURE.split(&grey).unwrap();
    let _free = inputs.keep(&picture).unwrap();
    assert!(matches!(inputs.keep(&picture), Err(Error::Full)));
    drop(views);
    assert!(inputs.keep(&picture).is_ok());
}

#[test]
fn pictures_of_another_card_are_refused() {
    let (inputs, _renderer) = open(PICTURE, 1);
    let (others, _other_renderer) = open(PICTURE, 2);
    let view = size(16, 9);
    let mut views = views(&inputs, &[view], 1, 1);
    let scene = scene(view, vec![field(0, 0, view, cut(&others, [16, 128, 128]))]);
    assert!(matches!(
        views.draw(0, &[Some(scene)], vec![]),
        Err(Error::OtherCard)
    ));
    assert!(views.are_of(&inputs) && !views.are_of(&others));
    let picture = keep(&others, PICTURE, &noise(PICTURE, 1));
    assert!(others.has(&picture) && !inputs.has(&picture));
}

#[test]
fn the_views_live_on_without_the_renderer() {
    let (inputs, renderer) = open(PICTURE, 1);
    let view = size(16, 9);
    let mut views = views(&inputs, &[view], 1, 1);
    drop(renderer);
    let scene = scene(view, vec![field(0, 0, view, cut(&inputs, [235, 128, 128]))]);
    drop(inputs);
    assert_eq!(draw(&mut views, 0, scene)[..4], [255; 4]);
}

#[test]
fn the_card_says_how_long_a_view_took() {
    let (inputs, _renderer) = open(Size::FULL_HD, 1);
    let view = size(640, 360);
    let mut views = views(&inputs, &[view], 1, 1);
    let kept = keep(&inputs, Size::FULL_HD, &noise(Size::FULL_HD, 3));
    let whole = field(0, 0, view, Plan::cut(kept));
    let started = std::time::Instant::now();
    views
        .draw(0, &[Some(scene(view, vec![whole]))], vec![])
        .unwrap();
    let times = views.finish(0, PATIENCE).unwrap().times.unwrap();
    for part in [times.upload, times.draw, times.download] {
        assert!(
            part > Duration::ZERO && part < started.elapsed(),
            "{times:?}"
        );
    }
}

/// A scale without a pattern: no two levels have the same colour, and none is grey.
fn odd_scale(number: u8) -> Scale {
    std::array::from_fn(|level| [level as u8, number, 255 - level as u8])
}

fn with_scales(inputs: &Inputs, view: Size, scales: Vec<Scale>) -> Views {
    let setup = ViewsSetup {
        views: vec![view],
        pictures: 2,
        slots: 1,
        scales,
        luts: 0,
    };
    inputs.views(&setup).unwrap()
}

#[test]
fn a_scale_gives_every_brightness_its_colour() {
    // Every level of the brightness is a pixel, and the colours are something else everywhere.
    let ramp = size(64, 4);
    let mut bytes = noise(ramp, 5);
    for (level, byte) in bytes[..256].iter_mut().enumerate() {
        *byte = level as u8;
    }
    let (inputs, _renderer) = open(ramp, 1);
    let plan = Plan::cut(keep(&inputs, ramp, &bytes));
    let view = size(64, 12);
    let mut views = with_scales(&inputs, view, vec![odd_scale(7), odd_scale(200)]);
    let tints = [Tint::Scale(1), Tint::Own, Tint::Scale(0)];
    let fields = tints.into_iter().zip([0, 4, 8]);
    let fields = fields.map(|(tint, y)| Field {
        tint,
        ..field(0, y, ramp, plan.clone())
    });
    let drawn = draw(&mut views, 0, scene(view, fields.collect()));
    for level in 0..=255 {
        let (x, y) = (level % 64, level / 64);
        let at = |field: u32| pixel(&drawn, 64, x, field + y);
        let level = level as u8;
        assert_eq!(at(0), [level, 200, 255 - level, 255]);
        assert_eq!(at(8), [level, 7, 255 - level, 255]);
        assert!(at(4)[1] != 200 || at(4)[0] != level, "as it is");
    }
}

#[test]
fn a_scale_is_for_what_is_seen_at_the_end() {
    let (inputs, _renderer) = open(PICTURE, 2);
    let (dark, light) = (cut(&inputs, [40, 90, 90]), cut(&inputs, [200, 90, 90]));
    let half = Share::of(1, 2);
    let fade = Plan::fade(dark.first, light.first, half);
    let mut views = with_scales(&inputs, PICTURE, vec![odd_scale(9)]);
    let whole = Field {
        tint: Tint::Scale(0),
        ..field(0, 0, PICTURE, fade)
    };
    let drawn = draw(&mut views, 0, scene(PICTURE, vec![whole]));
    assert_eq!(pixel(&drawn, PICTURE.width, 5, 5), [120, 9, 135, 255]);
}

#[test]
fn a_field_has_only_a_scale_that_is_there() {
    let (inputs, _renderer) = open(PICTURE, 1);
    let plan = cut(&inputs, [90; 3]);
    let scaled = |scale| {
        let field = Field {
            tint: Tint::Scale(scale),
            ..field(0, 0, PICTURE, plan.clone())
        };
        [Some(scene(PICTURE, vec![field]))]
    };
    for (scales, wrong) in [(0, 0), (1, 1), (3, 3)] {
        let mut views = with_scales(&inputs, PICTURE, vec![odd_scale(1); scales]);
        let drawn = views.draw(0, &scaled(wrong), vec![]);
        assert!(matches!(drawn, Err(Error::WrongScene)), "{scales}");
        if let Some(last) = wrong.checked_sub(1) {
            views.draw(0, &scaled(last), vec![]).unwrap();
            views.finish(0, PATIENCE).unwrap();
        }
    }
    // 64 of them are the most that the commands can carry.
    let setup = |scales| ViewsSetup {
        views: vec![PICTURE],
        pictures: 1,
        slots: 1,
        scales: vec![odd_scale(1); scales],
        luts: 0,
    };
    assert!(inputs.views(&setup(64)).is_ok());
    assert!(matches!(inputs.views(&setup(65)), Err(Error::Full)));
}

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
    views.draw(2, &[None, Some(third)], vec![]).unwrap();
    let drawn = views.finish(2, PATIENCE).unwrap();
    assert_eq!(reds(drawn.view(1).unwrap())[..2], [204, 102]);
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

#[test]
fn a_view_can_be_read_later_than_it_is_drawn() {
    let (inputs, _renderer) = open(PICTURE, 1);
    let plan = cut(&inputs, [235, 128, 128]);
    let mut views = views(&inputs, &[PICTURE], 1, 1);
    for (slot, is_read) in [(0, false), (1, true), (2, false), (3, true)] {
        let scene = Scene {
            patches: Vec::new(),
            is_read,
            ..scene(PICTURE, vec![field(0, 0, PICTURE, plan.clone())])
        };
        views.draw(slot, &[Some(scene)], vec![]).unwrap();
        let drawn = views.finish(slot, PATIENCE).unwrap();
        let first = drawn.view(0).map(|view| pixel(view, PICTURE.width, 0, 0));
        assert_eq!(first, is_read.then_some([255; 4]), "slot {slot}");
    }
}
