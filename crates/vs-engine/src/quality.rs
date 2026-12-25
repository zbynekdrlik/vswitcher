//! In how many bits a pixel the streams over JPEG XS go, second by second.

use std::collections::VecDeque;
use std::mem;

use vs_api::Quality;

/// So many pictures in a second say how large each of them was. One that is only half there makes the quality
/// wrong by its part.
const ENOUGH: u64 = 20;
/// Pictures are counted when they are read, and their bytes when they come, so a busy second has too few pictures
/// and the next one too many. The middle one of so many seconds is right. A sender that went down stays there for
/// ten at least.
const MIDDLE_OF: usize = 5;
/// So many seconds a sender may need from the lowest quality to the highest, with ten for each step.
const WAY_UP: usize = 60;
/// After so many seconds without a picture the sender may begin anew.
const OFF: usize = 10;
const HOUR: usize = 3600;

/// How much came over JPEG XS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    /// Without the headers of the packets.
    pub bytes: u64,
    /// So many pictures they were, with those that nobody read.
    pub pictures: u64,
    /// The size of the newest one. 0 before the first.
    pub pixels: u64,
}

impl Volume {
    /// The bits a pixel of what came after `before`.
    fn bits_since(self, before: Self) -> Option<u32> {
        let bytes = self.bytes.saturating_sub(before.bytes);
        let pictures = self.pictures.saturating_sub(before.pictures);
        let is_known = pictures >= ENOUGH && self.pixels > 0;
        is_known.then(|| (bytes as f64 * 8.0 / (pictures * self.pixels) as f64).round() as u32)
    }
}

/// Measures the quality of a camera.
#[derive(Debug, Default)]
pub(crate) struct Measure {
    before: Volume,
    lately: VecDeque<Option<u32>>,
}

impl Measure {
    /// So much came until the end of this second. Says nothing of a camera that has just come or just gone.
    pub fn second(&mut self, now: Volume) -> Option<u32> {
        let bits = now.bits_since(mem::replace(&mut self.before, now));
        self.lately.push_back(bits);
        if self.lately.len() > MIDDLE_OF {
            self.lately.pop_front();
        }
        let mut known: Vec<_> = self.lately.iter().flatten().copied().collect();
        known.sort_unstable();
        (known.len() > MIDDLE_OF / 2).then(|| known[known.len() / 2])
    }
}

/// What the quality of a stream is and was. A sender begins at the lowest one and goes up from there, and that is
/// no fall.
#[derive(Debug)]
pub(crate) struct Grade {
    now: Option<u32>,
    /// The last one that was known.
    last: u32,
    /// So many seconds it may still be on its way up.
    way_up: usize,
    /// Nothing has come for so many seconds.
    silent: usize,
    /// That of every second, without those on the way up.
    hour: VecDeque<Option<u32>>,
}

impl Default for Grade {
    fn default() -> Self {
        Self {
            now: None,
            last: 0,
            way_up: WAY_UP,
            silent: 0,
            hour: VecDeque::new(),
        }
    }
}

impl Grade {
    /// Its sender begins again, at the lowest one.
    pub fn anew(&mut self) {
        (self.last, self.way_up) = (0, WAY_UP);
    }

    /// The quality in this second, or nothing when no picture came.
    pub fn second(&mut self, bits: Option<u32>) {
        self.now = bits;
        if let Some(bits) = bits {
            self.silent = 0;
            self.way_up = match bits < self.last {
                true => 0,
                false => self.way_up.saturating_sub(1),
            };
            self.last = bits;
        } else {
            self.silent += 1;
            if self.silent >= OFF {
                self.anew();
            }
        }
        self.hour.push_back(bits.filter(|_| self.way_up == 0));
        if self.hour.len() > HOUR {
            self.hour.pop_front();
        }
    }

    pub fn told(&self) -> Option<Quality> {
        let now = self.now?;
        let hour = self.hour.iter().flatten().copied();
        Some(Quality {
            bits_per_pixel: now,
            lowest_in_hour: hour.fold(now, u32::min),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::iter::repeat_n;

    use super::*;

    const PIXELS: u64 = 1920 * 1080;

    /// What a camera says after seconds with so many pictures read, and with the bytes of so many at this quality.
    fn measured(seconds: impl IntoIterator<Item = (u64, u64, u64)>) -> Vec<Option<u32>> {
        let mut measure = Measure::default();
        let mut all = Volume {
            pixels: PIXELS,
            ..Volume::default()
        };
        let second = |(pictures, came, bits): (u64, u64, u64)| {
            all.pictures += pictures;
            all.bytes += came * bits * PIXELS / 8;
            measure.second(all)
        };
        seconds.into_iter().map(second).collect()
    }

    #[test]
    fn the_quality_of_a_camera_is_the_size_of_its_pictures() {
        for bits in 4..=8 {
            let three = measured([(30, 30, bits); 3]);
            assert_eq!(three, [None, None, Some(bits as u32)]);
        }
        // Every tenth packet did not come.
        let all = Volume {
            bytes: 27 * PIXELS,
            pictures: 30,
            pixels: PIXELS,
        };
        assert_eq!(all.bits_since(Volume::default()), Some(7));
    }

    #[test]
    fn few_pictures_say_nothing() {
        let volume = |pictures, pixels| Volume {
            bytes: 1_000_000,
            pictures,
            pixels,
        };
        let bits = |pictures, pixels| volume(pictures, pixels).bits_since(Volume::default());
        assert_eq!(bits(20, 100_000), Some(4));
        assert_eq!(bits(19, 100_000), None);
        assert_eq!(bits(30, 0), None, "none was read yet");
        // It was at 8 and went off.
        let on = repeat_n((30, 30, 8), 5);
        let gone = measured(on.chain([(0, 0, 8); 3]));
        assert_eq!(gone[4..], [Some(8), Some(8), Some(8), None]);
    }

    #[test]
    fn a_busy_second_is_no_fall_and_a_real_one_is_seen() {
        let on = || repeat_n((30, 30, 8), 5);
        // Twelve pictures were read a second later than they came.
        let late = [(18, 30, 8), (42, 30, 8)];
        let late = measured(on().chain(late).chain(on()));
        assert_eq!(late[2..], [Some(8); 10]);
        let fallen = measured(
            on().chain([(30, 30, 7), (30, 30, 6)])
                .chain([(30, 30, 4); 3]),
        );
        assert_eq!(fallen[5..], [Some(8), Some(8), Some(7), Some(6), Some(4)]);
    }

    /// Now and the lowest of the hour after these seconds.
    fn graded(seconds: impl IntoIterator<Item = Option<u32>>) -> Option<(u32, u32)> {
        let mut grade = Grade::default();
        for bits in seconds {
            grade.second(bits);
        }
        let told = grade.told()?;
        Some((told.bits_per_pixel, told.lowest_in_hour))
    }

    /// The way up after a start, and the highest until the end of the first minute.
    fn start() -> impl Iterator<Item = Option<u32>> + Clone {
        let step = |bits| repeat_n(Some(bits), 10);
        (4..=7).flat_map(step).chain(repeat_n(Some(8), 20))
    }

    #[test]
    fn the_way_up_after_a_start_is_no_fall() {
        assert_eq!(graded([]), None);
        assert_eq!(graded(start().take(1)), Some((4, 4)));
        assert_eq!(graded(start().take(35)), Some((7, 7)));
        assert_eq!(graded(start()), Some((8, 8)));
        // One that never gets up is low after the minute too.
        let low = |seconds| repeat_n(Some(4), seconds);
        assert_eq!(graded(low(59).chain([Some(8)])), Some((8, 8)));
        assert_eq!(graded(low(60).chain([Some(8)])), Some((8, 4)));
        // It was off, and its sender began anew.
        let off = |seconds| repeat_n(None, seconds);
        assert_eq!(graded(start().chain(off(10)).chain(start())), Some((8, 8)));
        assert_eq!(graded(start().chain(off(9)).chain(start())), Some((8, 4)));
    }

    #[test]
    fn a_fall_to_the_lowest_is_seen_and_remembered_for_an_hour() {
        let fall = start().chain([Some(4)]);
        assert_eq!(graded(fall.clone()), Some((4, 4)));
        let after = |seconds| fall.clone().chain(repeat_n(Some(8), seconds));
        assert_eq!(graded(after(1)), Some((8, 4)));
        assert_eq!(graded(after(3599)), Some((8, 4)));
        assert_eq!(graded(after(3600)), Some((8, 8)));
        // It may fall right after the start too, when everything is started together.
        assert_eq!(graded([Some(8), Some(6), Some(8)]), Some((8, 6)));
    }

    #[test]
    fn a_stream_without_pictures_says_nothing_and_forgets_nothing() {
        let gone = start().chain([Some(5), None]);
        assert_eq!(graded(gone.clone()), None);
        assert_eq!(graded(gone.chain([Some(8)])), Some((8, 5)));
    }
}
