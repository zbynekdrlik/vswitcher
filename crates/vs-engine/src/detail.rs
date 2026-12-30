//! Which cameras are seen only so small that half of their width and height is enough.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use vs_api::{Signal, SourceId, State, ViewId};
use vs_core::Look;
use vs_gpu::Size;
use vs_look::{Spot, spots, spots_now};

use crate::engine::zoom;

/// Up to so many cameras over JPEG XS come whole, whatever is seen of them: strih-snv holds them (#57).
const ALL_WHOLE: usize = 5;

/// So long no more than these have to come before they are whole again. One that comes and goes would change the
/// others each time, and whole ones cost more just when the box may have trouble.
const CALM: Duration = Duration::from_secs(60);

/// Who has a picture before them that is made only for as long as somebody has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Viewers {
    /// The cameras that somebody takes alone.
    pub alone: BTreeSet<SourceId>,
    /// Whether somebody takes the one large picture for shading.
    pub shading_big: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Detail {
    /// Whether more cameras came than can be whole.
    is_crowded: bool,
    /// Since when no more came than can be.
    calm: Option<Instant>,
}

impl Detail {
    /// Those of `cameras` that can be decoded in half of the size of the program. Each of them comes over JPEG XS.
    ///
    /// One that is taken to the program without having been in the preview has a few pictures in half size there:
    /// those that were decoded before. The same holds for one that somebody of `viewers` begins to look at. One that
    /// is taken alone is whole only as long as no more than can be are whole with it. Anybody can open it, and the
    /// program must not suffer.
    pub fn small(
        &mut self,
        state: &State,
        mut cameras: BTreeSet<SourceId>,
        viewers: &Viewers,
        program: Size,
        now: Instant,
    ) -> BTreeSet<SourceId> {
        let comes = |source: &SourceId| {
            let source = state.sources.iter().find(|one| one.id == *source);
            source.is_some_and(|source| matches!(source.signal, Signal::Ok | Signal::Late))
        };
        let coming = |cameras: &BTreeSet<_>| cameras.iter().filter(|camera| comes(camera)).count();
        let all = coming(&cameras);
        if !self.are_many(all, now) || program.half().is_none() {
            return BTreeSet::new();
        }
        for camera in whole(state, viewers, program) {
            cameras.remove(&camera);
        }
        let room = ALL_WHOLE.saturating_sub(all - coming(&cameras));
        for camera in viewers
            .alone
            .iter()
            .filter(|camera| comes(camera))
            .take(room)
        {
            cameras.remove(camera);
        }
        cameras
    }

    fn are_many(&mut self, coming: usize, now: Instant) -> bool {
        if coming > ALL_WHOLE {
            (self.is_crowded, self.calm) = (true, None);
        } else if self.is_crowded {
            let since = *self.calm.get_or_insert(now);
            self.is_crowded = now.duration_since(since) < CALM;
        }
        self.is_crowded
    }
}

/// The cameras that are seen large, or go to somebody who wants every pixel of them.
fn whole(state: &State, viewers: &Viewers, program: Size) -> impl Iterator<Item = SourceId> {
    let camera = |shown: &SourceId| Look::of(shown, state)?.camera;
    let outputs = state.ndi.values().filter(|output| output.on);
    let wanted = [&state.program, &state.preview]
        .into_iter()
        .chain(&state.transition.from)
        .chain(outputs.map(|output| &output.show))
        .filter_map(camera);
    // These get the camera itself, and not its scene.
    let alone = [&state.grading.source].into_iter();
    let alone = alone.chain(state.camera_recordings.keys()).cloned();
    let is_seen = |view: &ViewId| *view != ViewId::ShadingBig || viewers.shading_big;
    let views = ViewId::ALL.into_iter().filter(is_seen);
    let views = views.flat_map(|view| spots_now(view, state));
    let in_views = views.filter_map(move |spot| {
        let camera = camera(spot.source.as_ref()?)?;
        is_large(&spot, zoom(&state.sources, &camera), program).then_some(camera)
    });
    // They show it without the zoom.
    let previews = state.previews.iter().flat_map(spots);
    let in_previews = previews.filter(move |spot| is_large(spot, 100, program));
    wanted
        .chain(alone)
        .chain(in_views)
        .chain(in_previews.filter_map(|spot| spot.source))
}

/// Whether half of a camera, made so many percent large, has less than four of five pixels that the field has in a
/// row or in a column. Cutting the bars off a camera takes less than that, and in a small field nobody sees it.
fn is_large(spot: &Spot, percent: u32, program: Size) -> bool {
    let lacks = |field: u32, program: u32| field * percent > program / 2 * 125;
    lacks(spot.width, program.width) || lacks(spot.height, program.height)
}

#[cfg(test)]
mod tests {
    use vs_api::{Area, FalseColor, Field, Layout, NdiOutput, Recording, SceneItem};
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

    /// Somebody takes these cameras alone.
    fn taking(cameras: &[&str]) -> Viewers {
        Viewers {
            alone: cameras.iter().copied().map(SourceId::from).collect(),
            shading_big: false,
        }
    }

    fn small_of(state: &State) -> String {
        said(&Detail::default().small(
            state,
            all(),
            &Viewers::default(),
            Size::FULL_HD,
            Instant::now(),
        ))
    }

    fn all() -> BTreeSet<SourceId> {
        (1..=7).map(|n| format!("cam{n}").as_str().into()).collect()
    }

    fn said(small: &BTreeSet<SourceId>) -> String {
        let small: Vec<_> = small.iter().map(|id| id.as_str()).collect();
        small.join(" ").replace("cam", "")
    }

    fn signal(state: &mut State, camera: &str, signal: Signal) {
        let mut sources = state.sources.iter_mut();
        let source = sources.find(|source| source.id.as_str() == camera);
        source.unwrap().signal = signal;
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
        // The seventh begins as it is wanted.
        assert_eq!(small_of(&strih(6)), "3 4 5 6 7");
        assert_eq!(small_of(&strih(7)), "3 4 5 6 7");
        let mut state = strih(7);
        signal(&mut state, "cam6", Signal::Lost);
        signal(&mut state, "cam7", Signal::Lost);
        assert_eq!(small_of(&state), "", "two of them are gone");
        signal(&mut state, "cam7", Signal::Late);
        assert_eq!(small_of(&state), "3 4 5 6 7", "one is late and comes");
    }

    #[test]
    fn a_camera_that_comes_and_goes_does_not_change_the_others() {
        let (mut detail, mut state, begin) = (Detail::default(), strih(6), Instant::now());
        let mut small = |state: &State, seconds: u64| {
            let now = begin + Duration::from_secs(seconds);
            said(&detail.small(state, all(), &Viewers::default(), Size::FULL_HD, now))
        };
        assert_eq!(small(&state, 0), "3 4 5 6 7");
        signal(&mut state, "cam6", Signal::Lost);
        assert_eq!(small(&state, 1000), "3 4 5 6 7");
        assert_eq!(small(&state, 1059), "3 4 5 6 7");
        signal(&mut state, "cam6", Signal::Ok);
        assert_eq!(small(&state, 1060), "3 4 5 6 7");
        signal(&mut state, "cam6", Signal::Lost);
        assert_eq!(small(&state, 1061), "3 4 5 6 7");
        assert_eq!(small(&state, 1120), "3 4 5 6 7", "it was there meanwhile");
        assert_eq!(small(&state, 1121), "", "a minute without it");
        assert_eq!(small(&state, 1122), "");
        signal(&mut state, "cam6", Signal::Ok);
        assert_eq!(small(&state, 1123), "3 4 5 6 7");
        signal(&mut state, "cam6", Signal::Lost);
        assert_eq!(small(&state, 1124), "3 4 5 6 7", "a minute of its own");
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
    fn a_camera_that_somebody_takes_alone_is_whole() {
        let small = |alone: &[&str]| {
            let viewers = taking(alone);
            let mut detail = Detail::default();
            said(&detail.small(&strih(7), all(), &viewers, Size::FULL_HD, Instant::now()))
        };
        assert_eq!(small(&["cam4"]), "3 5 6 7");
        assert_eq!(small(&["cam4", "cam6", "cam7"]), "3 5");
    }

    #[test]
    fn those_who_look_at_cameras_alone_cannot_make_too_many_of_them_whole() {
        let small = |state: &State, alone: &[&str]| {
            let viewers = taking(alone);
            let mut detail = Detail::default();
            said(&detail.small(state, all(), &viewers, Size::FULL_HD, Instant::now()))
        };
        let mut state = strih(7);
        assert_eq!(small(&state, &["cam3", "cam4", "cam5", "cam6"]), "6 7");
        // What is recorded is whole in any case.
        for camera in ["cam5", "cam6"] {
            let recording = Recording::default();
            state.camera_recordings.insert(camera.into(), recording);
        }
        assert_eq!(small(&state, &["cam3", "cam4", "cam5"]), "4 7");
        state
            .camera_recordings
            .insert("cam7".into(), Recording::default());
        assert_eq!(small(&state, &["cam3", "cam4"]), "3 4");
        state
            .camera_recordings
            .insert("cam4".into(), Recording::default());
        assert_eq!(small(&state, &["cam3"]), "3", "more than can be already");
    }

    #[test]
    fn a_camera_that_does_not_come_takes_no_place_among_the_whole_ones() {
        let mut state = strih(7);
        for id in ["cam2", "cam3"] {
            let mut sources = state.sources.iter_mut();
            let source = sources.find(|one| one.id.as_str() == id).unwrap();
            source.signal = Signal::Lost;
        }
        let start = Instant::now();
        let viewers = taking(&["cam3", "cam4", "cam5", "cam6", "cam7"]);
        let mut detail = Detail::default();
        detail.small(&strih(7), all(), &Viewers::default(), Size::FULL_HD, start);
        // Camera 1 is in the program, and camera 2 is lost in the preview.
        let small = detail.small(&state, all(), &viewers, Size::FULL_HD, start);
        assert_eq!(said(&small), "3");
    }

    #[test]
    fn the_camera_of_a_composition_is_whole_with_it() {
        let mut state = strih(7);
        let scene = |ids: &[&str]| ids.iter().copied().map(SceneItem::on).collect();
        state.scenes.insert("moderatori".into(), scene(&["cam5"]));
        assert_eq!(small_of(&state), "3 4 5 6 7");
        state.preview = "moderatori".into();
        assert_eq!(small_of(&state), "2 3 4 6 7");
        // Camera 1 is in program, but its scene shows camera 3.
        state.scenes.insert("cam1".into(), scene(&["cam1", "cam3"]));
        assert_eq!(small_of(&state), "1 2 4 6 7");
        // Shading and a recording take the camera itself.
        state.grading.source = "cam1".into();
        assert_eq!(small_of(&state), "2 4 6 7");
    }

    #[test]
    fn a_camera_in_a_large_field_is_whole() {
        for (width, height, small) in [
            (960, 540, "3 4 5 6 7"),
            (1200, 675, "3 4 5 6 7"),
            (1201, 675, "3 4 5 6"),
            (1200, 676, "3 4 5 6"),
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
    fn a_camera_in_the_large_picture_for_shading_is_whole_while_somebody_takes_it() {
        let small = |state: &State, viewers: &Viewers| {
            let mut detail = Detail::default();
            said(&detail.small(state, all(), viewers, Size::FULL_HD, Instant::now()))
        };
        let mut state = strih(7);
        let big = state.views.get_mut(&ViewId::ShadingBig).unwrap();
        big.areas[0].fields[0].source = Some("cam6".into());
        assert_eq!(small(&state, &Viewers::default()), "3 4 5 6 7");
        let shader = Viewers {
            shading_big: true,
            ..Viewers::default()
        };
        assert_eq!(small(&state, &shader), "3 4 5 7");
        // Others who look at cameras have the places that are left.
        let mut all_of_them = taking(&["cam3", "cam4", "cam5"]);
        all_of_them.shading_big = true;
        assert_eq!(small(&state, &all_of_them), "5 7");
    }

    #[test]
    fn of_a_camera_that_is_made_larger_less_is_left_for_the_field() {
        let small_at = |zoom| {
            let mut state = strih(7);
            state.views.insert(ViewId::Crew, field(960, 540));
            state.previews = Some(field(1200, 675));
            let mut sources = state.sources.iter_mut();
            sources.find(|s| s.id == "cam7".into()).unwrap().zoom = Some(zoom);
            small_of(&state)
        };
        assert_eq!(small_at(110), "3 4 5 6 7");
        assert_eq!(small_at(125), "3 4 5 6 7");
        assert_eq!(small_at(126), "3 4 5 6");
        assert_eq!(small_at(200), "3 4 5 6");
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
        let odd = Size {
            width: 1282,
            height: 720,
        };
        let small =
            Detail::default().small(&strih(7), all(), &Viewers::default(), odd, Instant::now());
        assert!(small.is_empty());
    }
}
