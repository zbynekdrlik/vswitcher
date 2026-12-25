//! Which cameras are seen only so small that half of their width and height is enough.

use std::collections::BTreeSet;

use vs_api::{Signal, SourceId, State, ViewId};
use vs_core::Look;
use vs_gpu::Size;
use vs_look::{Spot, spots, spots_now};

/// Up to so many cameras over JPEG XS come whole, whatever is seen of them: strih-snv holds them (#57).
const ALL_WHOLE: usize = 5;

/// Those of `cameras` that can be decoded in half of the size of the program. Each of them comes over JPEG XS.
pub(crate) fn small<'a>(
    state: &State,
    cameras: impl Iterator<Item = &'a SourceId>,
    program: Size,
) -> BTreeSet<&'a SourceId> {
    let comes = |id: &&SourceId| {
        let source = state.sources.iter().find(|source| source.id == **id);
        source.is_some_and(|source| matches!(source.signal, Signal::Ok | Signal::Late))
    };
    let mut small: BTreeSet<_> = cameras.filter(comes).collect();
    if small.len() <= ALL_WHOLE || program.half().is_none() {
        return BTreeSet::new();
    }
    for camera in whole(state, program) {
        small.remove(&camera);
    }
    small
}

/// The cameras that are seen large, or go to somebody who wants every pixel of them.
fn whole(state: &State, program: Size) -> impl Iterator<Item = SourceId> {
    let on_air = [&state.program, &state.preview, &state.grading.source];
    let outputs = state.ndi.values().filter(|output| output.on);
    let views = ViewId::ALL.iter().flat_map(|view| spots_now(*view, state));
    let previews = state.previews.iter().flat_map(spots);
    let large = views
        .chain(previews)
        .filter(move |spot| is_large(spot, program));
    let ids = (on_air.into_iter())
        .chain(&state.transition.from)
        .chain(state.camera_recordings.keys())
        .chain(outputs.map(|output| &output.show))
        .cloned();
    ids.chain(large.filter_map(|spot| spot.source))
        .filter_map(|id| Look::of(&id, state)?.camera)
}

/// Whether half of a picture has fewer pixels than the field.
fn is_large(spot: &Spot, program: Size) -> bool {
    spot.width > program.width / 2 || spot.height > program.height / 2
}

#[cfg(test)]
mod tests {
    use vs_api::{Area, FalseColor, Field, Layout, NdiOutput, Recording};
    use vs_core::Switcher;

    use super::*;

    /// A strih where so many cameras come. Camera 1 is in program and camera 2 in preview.
    fn strih(coming: usize) -> State {
        let mut state = Switcher::new(vs_desk::strih("test", "0.0.0"))
            .unwrap()
            .state();
        let cameras = state
            .sources
            .iter_mut()
            .filter(|s| s.id.as_str().starts_with("cam"));
        for source in cameras.take(coming) {
            source.signal = Signal::Ok;
        }
        state.program = "cam1".into();
        state.preview = "cam2".into();
        state.grading.source = "program".into();
        state
    }

    fn small_of(state: &State) -> String {
        let cameras: Vec<SourceId> = (1..=7).map(|n| format!("cam{n}").as_str().into()).collect();
        let small = small(state, cameras.iter(), Size::FULL_HD);
        let small: Vec<_> = small.iter().map(|id| id.as_str()).collect();
        small.join(" ").replace("cam", "")
    }

    /// One field of this size with camera 7.
    fn field(width: u32, height: u32) -> Layout {
        Layout {
            width: 2560,
            height: 1440,
            areas: vec![Area {
                x: 0,
                y: 0,
                width,
                height,
                cols: 1,
                rows: 1,
                fields: vec![Field {
                    source: Some("cam7".into()),
                    false_color: FalseColor::Off,
                }],
            }],
        }
    }

    #[test]
    fn up_to_five_cameras_are_whole() {
        assert_eq!(small_of(&strih(5)), "");
        assert_eq!(small_of(&strih(6)), "3 4 5 6");
        assert_eq!(small_of(&strih(7)), "3 4 5 6 7");
        let mut state = strih(7);
        for source in &mut state.sources {
            if ["cam6", "cam7"].contains(&source.id.as_str()) {
                source.signal = Signal::Lost;
            }
        }
        assert_eq!(small_of(&state), "", "two of them are gone");
        state
            .sources
            .iter_mut()
            .find(|s| s.id == "cam7".into())
            .unwrap()
            .signal = Signal::Late;
        assert_eq!(small_of(&state), "3 4 5 7", "one is late and comes");
    }

    #[test]
    fn what_goes_out_or_is_looked_at_is_whole() {
        let changed = |change: &dyn Fn(&mut State)| {
            let mut state = strih(7);
            change(&mut state);
            small_of(&state)
        };
        assert_eq!(changed(&|s| s.program = "cam5".into()), "1 3 4 6 7");
        assert_eq!(changed(&|s| s.preview = "bible".into()), "2 3 4 5 6 7");
        assert_eq!(
            changed(&|s| s.transition.from = Some("cam3".into())),
            "4 5 6 7"
        );
        assert_eq!(changed(&|s| s.grading.source = "cam4".into()), "3 5 6 7");
        let recorded = |s: &mut State| {
            s.camera_recordings
                .insert("cam6".into(), Recording::default());
        };
        assert_eq!(changed(&recorded), "3 4 5 7");
        let output = |on| {
            move |s: &mut State| {
                let output = NdiOutput {
                    on,
                    show: "cam7".into(),
                    ..s.ndi.values().next().unwrap().clone()
                };
                s.ndi.insert("another".into(), output);
            }
        };
        assert_eq!(changed(&output(true)), "3 4 5 6");
        assert_eq!(changed(&output(false)), "3 4 5 6 7");
    }

    #[test]
    fn the_camera_of_a_composition_is_whole_with_it() {
        let mut state = strih(7);
        state.moderatori.camera = "cam5".into();
        assert_eq!(small_of(&state), "3 4 5 6 7");
        state.preview = "moderatori".into();
        assert_eq!(small_of(&state), "2 3 4 6 7");
    }

    #[test]
    fn a_camera_in_a_large_field_is_whole() {
        for (width, height, small) in [
            (960, 540, "3 4 5 6 7"),
            (961, 540, "3 4 5 6"),
            (960, 541, "3 4 5 6"),
            (1280, 720, "3 4 5 6"),
        ] {
            let mut state = strih(7);
            state.views.insert(ViewId::Shading, field(width, height));
            assert_eq!(small_of(&state), small, "{width}x{height}");
            let mut state = strih(7);
            state.previews = Some(field(width, height));
            assert_eq!(small_of(&state), small, "{width}x{height} of the previews");
        }
    }

    #[test]
    fn camera_4_over_ableset_counts() {
        let mut state = strih(7);
        let mut layout = field(1280, 720);
        layout.areas[0].fields[0].source = Some("ableset".into());
        state.views.insert(ViewId::Crew, layout);
        assert_eq!(small_of(&state), "3 4 5 6 7");
        state.crew.cam4 = true;
        assert_eq!(small_of(&state), "3 5 6 7");
    }

    #[test]
    fn a_program_that_has_no_half_takes_them_whole() {
        let state = strih(7);
        let cameras: Vec<SourceId> = (1..=7).map(|n| format!("cam{n}").as_str().into()).collect();
        let odd = Size {
            width: 1282,
            height: 720,
        };
        assert!(small(&state, cameras.iter(), odd).is_empty());
    }
}
