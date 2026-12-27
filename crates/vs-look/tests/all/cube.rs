//! A LUT that somebody has made in another program.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::process::{Command, Stdio};

use vs_core::LutTable;
use vs_look::{Cube, CubeError};

/// Every point of a side, from 0 to 1.
fn steps(points: usize) -> impl Iterator<Item = f32> + Clone {
    (0..points).map(move |n| n as f32 / (points - 1) as f32)
}

/// A file with a colour for each colour. Red changes the fastest.
fn cube(points: usize, colour: impl Fn([f32; 3]) -> [f32; 3]) -> String {
    let mut text = format!("LUT_3D_SIZE {points}\n");
    for blue in steps(points) {
        for green in steps(points) {
            for red in steps(points) {
                let [r, g, b] = colour([red, green, blue]);
                writeln!(text, "{r:.6} {g:.6} {b:.6}").unwrap();
            }
        }
    }
    text
}

/// A file with a curve for each of red, green and blue.
fn curves(points: usize, colour: impl Fn([f32; 3]) -> [f32; 3]) -> String {
    let mut text = format!("LUT_1D_SIZE {points}\n");
    for at in steps(points) {
        let [r, g, b] = colour([at; 3]);
        writeln!(text, "{r:.6} {g:.6} {b:.6}").unwrap();
    }
    text
}

/// Eight colours that have nothing in common, one for each corner.
const CORNERS: [[f32; 3]; 8] = [
    [0.1, 0.9, 0.3],
    [0.8, 0.2, 0.5],
    [0.4, 0.6, 1.0],
    [0.0, 0.7, 0.2],
    [0.9, 0.1, 0.6],
    [0.3, 0.5, 0.0],
    [0.7, 0.0, 0.8],
    [0.2, 1.0, 0.4],
];

fn corners() -> String {
    let rows = CORNERS.map(|[r, g, b]| format!("{r} {g} {b}\n"));
    format!("LUT_3D_SIZE 2\n{}", rows.concat())
}

fn read(text: &str) -> Cube {
    Cube::read(text).unwrap()
}

fn error(text: &str) -> CubeError {
    Cube::read(text).unwrap_err()
}

#[track_caller]
fn is_near(found: [f32; 3], wanted: [f32; 3]) {
    let is_near = found.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-5);
    assert!(is_near, "{found:?}, not {wanted:?}");
}

#[test]
fn red_changes_the_fastest() {
    let lut = read(&corners());
    assert_eq!(lut.points(), 2);
    for (n, wanted) in CORNERS.into_iter().enumerate() {
        let of = [n & 1, n >> 1 & 1, n >> 2].map(|bit| bit as f32);
        is_near(lut.colour(of), wanted);
    }
}

#[test]
fn between_the_points_four_of_them_are_mixed() {
    let lut = read(&corners());
    let tenths = [0.0, 0.1, 0.3, 0.5, 0.7, 1.0];
    for red in tenths {
        for green in tenths {
            for blue in tenths {
                // The way of the tetrahedra said in other words: each threshold between 0 and 1 has one corner, and the
                // colour is the mean of them.
                let mut wanted = [0.0; 3];
                for n in 0..1000 {
                    let threshold = (n as f32 + 0.5) / 1000.0;
                    let [r, g, b] = [red, green, blue].map(|part| usize::from(part > threshold));
                    let corner = CORNERS[r + 2 * g + 4 * b];
                    wanted = std::array::from_fn(|n| wanted[n] + corner[n] / 1000.0);
                }
                let found = lut.colour([red, green, blue]);
                let far = |(a, b): (&f32, f32)| (a - b).abs();
                assert!(
                    found.iter().zip(wanted).map(far).all(|far| far < 2e-4),
                    "{red} {green} {blue}: {found:?}, not {wanted:?}"
                );
            }
        }
    }
}

#[test]
fn a_curve_is_read_for_each_colour() {
    let lut = read("LUT_1D_SIZE 3\n0 1 0.5\n0.2 0.5 0.5\n1 0 0.7\n");
    assert_eq!(lut.points(), 3);
    is_near(lut.colour([0.0, 0.0, 0.0]), [0.0, 1.0, 0.5]);
    is_near(lut.colour([0.5, 0.5, 0.5]), [0.2, 0.5, 0.5]);
    is_near(lut.colour([0.25, 0.75, 1.0]), [0.1, 0.25, 0.7]);
    is_near(lut.colour([1.0, 1.0, 0.75]), [1.0, 0.0, 0.6]);
}

#[test]
fn a_file_says_from_which_to_which_number_it_goes() {
    // What a camera gives as 0.5 is in the middle of the second half.
    let with = |lines: &str| read(&format!("{lines}\n{}", cube(3, |of| of)));
    let lut = with("DOMAIN_MIN 0 0.25 0\nDOMAIN_MAX 2 0.75 1");
    is_near(lut.colour([1.0, 0.5, 0.5]), [0.5, 0.5, 0.5]);
    is_near(lut.colour([0.5, 0.625, 1.0]), [0.25, 0.75, 1.0]);
    // Outside of it the last colour goes on.
    is_near(lut.colour([0.0, 0.1, 0.0]), [0.0, 0.0, 0.0]);
    is_near(lut.colour([0.0, 0.9, 0.0]), [0.0, 1.0, 0.0]);
    // DaVinci Resolve says it in one line.
    let lut = with("LUT_3D_INPUT_RANGE 0.0 2.0");
    is_near(lut.colour([1.0, 0.5, 0.0]), [0.5, 0.25, 0.0]);
    let lut = read("LUT_1D_SIZE 2\nLUT_1D_INPUT_RANGE -1 1\n0 0 0\n1 1 1\n");
    is_near(lut.colour([0.0, 0.5, 1.0]), [0.5, 0.75, 1.0]);
}

#[test]
fn what_is_only_for_people_is_passed_over() {
    let plain = corners();
    let rows = plain.strip_prefix("LUT_3D_SIZE 2\n").unwrap();
    let text = format!(
        "\u{feff}# Made by hand\n\nTITLE \"LUT_1D_SIZE 7, of the wedding\"\n  LUT_3D_SIZE\t2  \n#0 0 0\n{rows}\n# The end\n"
    );
    for text in [text.replace('\n', "\r\n"), text] {
        assert_eq!(read(&text), read(&plain));
    }
}

#[test]
fn a_file_that_is_not_a_lut_is_told() {
    for text in [
        "",
        "\n\n",
        "# LUT_3D_SIZE 2\n",
        "Dear friends,\n",
        "0 0 0\n1 1 1\n",
        "PNG\u{fffd}\0",
    ] {
        assert_eq!(error(text), CubeError::NotALut, "{text:?}");
    }
}

#[test]
fn a_file_of_another_length_than_it_says_is_refused() {
    let whole = corners();
    let short = whole.strip_suffix("0.2 1 0.4\n").unwrap();
    let rows = |found| CubeError::Rows { expected: 8, found };
    assert_eq!(error(short), rows(7));
    assert_eq!(error(&format!("{whole}0 0 0\n0 0 0\n")), rows(10));
    assert_eq!(error("LUT_3D_SIZE 2\n"), rows(0));
}

#[test]
fn a_line_that_cannot_be_read_is_named() {
    let bad = [
        "0 zero 0",
        "0 NaN 0",
        "0 0 inf",
        "0 0 1e99",
        "0 0",
        "0 0 0 0",
        "0,0 0,0 0,0",
        "LUT_IN_VIDEO_RANGE",
        "DOMAIN_MIN 0 0",
        "DOMAIN_MAX 1 1 one",
        "LUT_3D_INPUT_RANGE 1",
    ];
    for bad in bad {
        let text = corners().replacen("0.8 0.2 0.5", bad, 1);
        assert_eq!(error(&text), CubeError::Line(3), "{bad}");
    }
}

#[test]
fn a_table_has_a_size_that_can_be_worked_with() {
    let size = |line: &str| Cube::read(&format!("\n{line}\n"));
    let wrong = |most| Err(CubeError::Size { line: 2, most });
    for size_3d in [
        "",
        "0",
        "1",
        "66",
        "-3",
        "3.0",
        "two",
        "3 3",
        "99999999999999999999",
    ] {
        assert_eq!(
            size(&format!("LUT_3D_SIZE {size_3d}")),
            wrong(65),
            "{size_3d}"
        );
    }
    assert_eq!(size("LUT_1D_SIZE 1"), wrong(65536));
    assert_eq!(size("LUT_1D_SIZE 65537"), wrong(65536));
    assert_eq!(read(&cube(65, |of| of)).points(), 65);
    assert_eq!(read(&curves(65536, |of| of)).points(), 65536);
}

#[test]
fn of_two_tables_in_a_file_none_is_taken() {
    // Some programs put a curve before the cube. Without the curve its colours would be wrong.
    let both = format!("LUT_1D_SIZE 2\n0 0 0\n1 1 1\n{}", corners());
    assert_eq!(error(&both), CubeError::TwoTables(4));
    let twice = format!("LUT_3D_SIZE 2\n{}", corners());
    assert_eq!(error(&twice), CubeError::TwoTables(2));
}

#[test]
fn a_domain_goes_up() {
    for (min, max) in [("0 0 0", "1 0 1"), ("0 0 2", "1 1 1")] {
        let text = format!("DOMAIN_MIN {min}\nDOMAIN_MAX {max}\n{}", corners());
        assert_eq!(error(&text), CubeError::Domain, "{min} {max}");
    }
}

#[test]
fn what_is_wrong_is_said_in_words() {
    let said = |error: CubeError| error.to_string();
    assert_eq!(
        said(CubeError::NotALut),
        "this is not a LUT: LUT_3D_SIZE or LUT_1D_SIZE is missing"
    );
    assert_eq!(
        said(CubeError::Size { line: 2, most: 65 }),
        "line 2: this table can have 2 to 65 points"
    );
    assert_eq!(
        said(CubeError::Line(7)),
        "line 7 is neither three numbers nor something that is known"
    );
    let (expected, found) = (8, 7);
    assert_eq!(
        said(CubeError::Rows { expected, found }),
        "the file has 7 colours instead of 8"
    );
}

/// A look as a camera maker would make one: flat colours of a camera get contrast and more colour, and the shadows are
/// colder than the lights.
fn look(of: [f32; 3]) -> [f32; 3] {
    let contrast = |x: f32| 1.0 / (1.0 + (-7.0 * (x - 0.42)).exp());
    let [r, g, b] = of.map(contrast);
    let light = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let full = [r, g, b].map(|x| light + 1.4 * (x - light));
    [
        full[0] + 0.05 * light,
        full[1],
        full[2] + 0.04 * (1.0 - light),
    ]
    .map(|x| x.clamp(0.0, 1.0))
}

/// What ffmpeg makes of these colours.
fn by_ffmpeg(filter: &str, text: &str, pixels: &[u8]) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("look.cube"), text).unwrap();
    let size = format!("{}x1", pixels.len() / 3);
    let mut ffmpeg = Command::new("ffmpeg")
        .current_dir(&folder)
        .args([
            "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &size, "-i", "-",
        ])
        .args(["-vf", filter, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("ffmpeg is needed");
    ffmpeg.stdin.take().unwrap().write_all(pixels).unwrap();
    let made = ffmpeg.wait_with_output().unwrap();
    assert!(made.status.success());
    made.stdout
}

/// Bands of a colour for each brightness, with an edge between two of them that nothing makes softer.
fn bands([r, g, b]: [f32; 3]) -> [f32; 3] {
    match 0.2126 * r + 0.7152 * g + 0.0722 * b {
        ..0.1 => [0.5, 0.0, 0.5],
        0.38..0.42 => [0.0, 1.0, 0.0],
        0.9.. => [1.0, 0.0, 0.0],
        light => [light; 3],
    }
}

/// The colours that vswitcher keeps of a file.
fn kept(text: &str) -> Cube {
    let lut = read(text);
    let kept = LutTable::of(|of| lut.colour(of));
    let level = |packed: &u32, by: u32| (packed >> by & 1023) as f32 / 1020.0;
    let row = |of| format!("{} {} {}\n", level(of, 0), level(of, 10), level(of, 20));
    let rows: String = kept.colours().iter().map(row).collect();
    read(&format!("LUT_3D_SIZE {}\n{rows}", LutTable::SIDE))
}

/// The most steps of 8 bits between two colours.
fn far(one: [f32; 3], other: [f32; 3]) -> f32 {
    let far = |n: usize| (one[n] - other[n]).abs() * 255.0;
    far(0).max(far(1)).max(far(2))
}

/// The LUT of a false colour has them. All points of these files are among those that vswitcher keeps, so nothing is lost.
#[test]
fn hard_edges_stay_as_they_are_in_the_usual_cubes() {
    for points in [17, 33, 65] {
        let text = cube(points, bands);
        let (lut, kept) = (read(&text), kept(&text));
        for level in 0..=1000 {
            let light = level as f32 / 1000.0;
            // Also beside the greys, where the cells are divided in other ways.
            for of in [[light; 3], [light, 1.0 - light, 0.4]] {
                let far = far(kept.colour(of), lut.colour(of));
                assert!(far < 0.5, "{points}: {of:?} is {far} away");
            }
        }
    }
}

/// A curve can have far more points than are kept, so an edge gets softer: beside it a colour can be far from that of the
/// file. Nothing changes farther from it than the next point that is kept.
#[test]
fn a_fine_curve_loses_only_what_is_beside_a_hard_edge() {
    let text = curves(1024, bands);
    let (lut, kept) = (read(&text), kept(&text));
    let mut beside = 0;
    for level in 0..=1000 {
        let light = level as f32 / 1000.0;
        let far = far(kept.colour([light; 3]), lut.colour([light; 3]));
        let is_beside = |edge: &f32| (light - edge).abs() <= 1.0 / 64.0;
        if [0.1, 0.38, 0.42, 0.9].iter().any(is_beside) {
            beside += usize::from(far > 2.0);
        } else {
            assert!(far < 0.6, "{light}: {far}");
        }
    }
    assert!(beside > 0, "nothing is lost, so docs/API.md is not true");
}

#[test]
fn a_look_is_the_same_as_in_another_program() {
    // Colours from all over the cube.
    let pixels: Vec<u8> = (0..3 * 4096u32)
        .map(|n| (n.wrapping_mul(2_654_435_761) >> 21) as u8)
        .collect();
    let cube_of = |points| ("lut3d=look.cube:interp=tetrahedral", cube(points, look));
    let curve = ("lut1d=look.cube", curves(1024, look));
    for (filter, text) in [cube_of(17), cube_of(33), cube_of(65), curve] {
        let wanted = by_ffmpeg(filter, &text, &pixels);
        let kept = kept(&text);
        assert_eq!(wanted.len(), pixels.len());
        for (of, wanted) in pixels.chunks(3).zip(wanted.chunks(3)) {
            let found = kept.colour([0, 1, 2].map(|n| f32::from(of[n]) / 255.0));
            for (found, wanted) in found.iter().zip(wanted) {
                let far = (found * 255.0 - f32::from(*wanted)).abs();
                assert!(far <= 2.0, "{filter}: {of:?} is {found:?}, not {wanted}");
            }
        }
    }
}
