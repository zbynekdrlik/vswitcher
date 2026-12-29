//! Where the pictures of a camera come from. What is received, put on the grid and counted is a `Source` of
//! `grid-source`, and its types are made those of the API and of the mix here.

mod ndi;
mod planes;

use std::fmt::Display;
use std::sync::Arc;

use grid_source::{Arrived, Ending, Grid, HalfSize, JpegXs, ReceiverConfig, Source};
use vs_api::{Resends, Signal};
use vs_gpu::{Decoded, Picture, Size};

use self::ndi::Ndi;
use crate::ndi::Library;

/// How a camera sends its pictures.
#[derive(Clone, Debug)]
pub enum Origin {
    JpegXs(ReceiverConfig),
    /// The name of an NDI source or a part of it, and what takes it.
    Ndi(String, Library),
}

impl Origin {
    /// Starts to receive, see [`Source::start`]. The switch for half of the size is only where the way can do it.
    pub(crate) fn start<P: Clone + Send + 'static, E: Display + PartialEq + Send + 'static>(
        self,
        name: &str,
        grid: Grid,
        keep: impl FnMut(&Arrived) -> Result<P, E> + Send + 'static,
        ending: Arc<Ending>,
    ) -> anyhow::Result<(Source<P>, Option<HalfSize>)> {
        Ok(match self {
            Self::JpegXs(config) => {
                let origin = JpegXs::new(config);
                let half = origin.half_size();
                let source = Source::start(name, origin, grid, keep, ending)?;
                (source, Some(half))
            }
            Self::Ndi(source, library) => {
                let origin = Ndi { source, library };
                (Source::start(name, origin, grid, keep, ending)?, None)
            }
        })
    }
}

pub(crate) fn signal(signal: grid_source::Signal) -> Signal {
    match signal {
        grid_source::Signal::Ok => Signal::Ok,
        grid_source::Signal::Late => Signal::Late,
        grid_source::Signal::Lost => Signal::Lost,
        grid_source::Signal::Off => Signal::Off,
    }
}

pub(crate) fn resends(resends: grid_source::Resends) -> Resends {
    Resends {
        resend_hold_ms: resends.resend_hold_ms,
        asked: resends.asked,
        asked_slices: resends.asked_slices,
        recovered: resends.recovered,
        too_late: resends.too_late,
    }
}

pub(crate) fn size(size: grid_source::Size) -> Size {
    Size {
        width: size.width,
        height: size.height,
    }
}

pub(crate) fn decoded(decoded: grid_source::Decoded<'_>) -> Decoded<'_> {
    match decoded {
        grid_source::Decoded::Whole(whole) => Decoded::Whole(picture(whole)),
        grid_source::Decoded::Half(half) => Decoded::Half(picture(half)),
    }
}

fn picture(of: grid_source::Picture<'_>) -> Picture<'_> {
    Picture {
        y: of.y,
        u: of.u,
        v: of.v,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_is_told_as_the_source_has_it() {
        let all = [
            (grid_source::Signal::Ok, Signal::Ok),
            (grid_source::Signal::Late, Signal::Late),
            (grid_source::Signal::Lost, Signal::Lost),
            (grid_source::Signal::Off, Signal::Off),
        ];
        for (source, told) in all {
            assert_eq!(signal(source), told);
        }
    }

    #[test]
    fn a_picture_keeps_its_planes_and_says_how_much_of_it_there_is() {
        let of = grid_source::Picture {
            y: &[1, 2],
            u: &[3],
            v: &[4],
        };
        let planes = Picture {
            y: &[1, 2],
            u: &[3],
            v: &[4],
        };
        let whole = decoded(grid_source::Decoded::Whole(of));
        assert_eq!(whole, Decoded::Whole(planes));
        let half = decoded(grid_source::Decoded::Half(of));
        assert_eq!(half, Decoded::Half(planes));
    }
}
