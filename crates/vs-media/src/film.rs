//! The file of a recording: Matroska with H.265 and sound without compression. A file that was cut, for example
//! by a power failure, opens as it is and plays up to the cut.

use std::io::{Seek, Write};
use std::num::NonZeroU32;

use anyhow::Context;
use oxideav_core::{
    CodecId, CodecParameters, Muxer, Packet, Rational, SampleFormat, StreamInfo, TimeBase,
};
use oxideav_mkv::demux::{ColourRange, MatrixCoefficients, Primaries, TransferCharacteristics};
use oxideav_mkv::mux::{MkvMuxer, MkvTag, MkvTrackTiming, MkvVideoColour};

use crate::h265::{self, Colour};
use crate::tape::{Frame, SAMPLES};

const PICTURE: u32 = 0;
const SOUND: u32 = 1;
/// A block of the file is closed after so many ms. Players find their way by the blocks.
const BLOCK_MS: u32 = 1000;
/// A block with more bytes is closed sooner. A second has 15 MB at the highest rate.
const BLOCK_BYTES: u64 = 64_000_000;
/// How much is written to the disk at once.
const PIECE: usize = 1_000_000;
/// Matroska counts its dates from the year 2001, in ns.
const SINCE_2001: i64 = 978_307_200 * 1_000_000_000;
const NS: TimeBase = TimeBase::new(1, 1_000_000_000);

/// What is in the file.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Head {
    pub width: u32,
    pub height: u32,
    pub colour: Colour,
    /// Pictures a second.
    pub rate: NonZeroU32,
    /// The time of its first picture, in ns since 1970.
    pub start: i64,
    /// The same as hours, minutes, seconds and pictures.
    pub time_code: String,
}

/// A file that is being written. Times are in ns from its first picture.
pub(crate) struct Film {
    muxer: MkvMuxer,
    /// How long one picture is shown.
    length: i64,
}

impl Film {
    /// `first` is the first access unit of the stream, as it comes from the encoder. It still has to be put in.
    pub fn begin(
        to: impl Write + Seek + Send + 'static,
        head: &Head,
        first: &[u8],
    ) -> anyhow::Result<Self> {
        let rate = head.rate.get();
        let mut picture = CodecParameters::video(CodecId::new("h265"));
        picture.width = Some(head.width);
        picture.height = Some(head.height);
        picture.frame_rate = Some(Rational::new(i64::from(rate), 1));
        picture.extradata = h265::description(first, head.colour)?;
        let mut sound = CodecParameters::audio(CodecId::new("pcm_s24le"));
        sound.sample_rate = Some(SAMPLES);
        sound.channels = Some(2);
        sound.sample_format = Some(SampleFormat::S24);
        let stream = |(index, params)| StreamInfo {
            index,
            time_base: NS,
            duration: None,
            start_time: Some(0),
            params,
        };
        let streams = [(PICTURE, picture), (SOUND, sound)].map(stream);

        let mut muxer = MkvMuxer::new_matroska(Box::new(to), &streams)?;
        muxer.with_output_buffer(PIECE)?;
        muxer.with_cluster_limits(BLOCK_MS, BLOCK_BYTES)?;
        let timing = MkvTrackTiming::from_frame_rate(f64::from(rate)).context("no rate")?;
        muxer.set_track_timing(PICTURE as usize, timing)?;
        let colour = MkvVideoColour::default()
            .with_matrix_coefficients(MatrixCoefficients::BT709)
            .with_primaries(Primaries::BT709)
            .with_transfer_characteristics(TransferCharacteristics::BT709)
            .with_range(ColourRange::Broadcast);
        muxer.set_video_colour(PICTURE as usize, colour)?;
        muxer.set_date_utc_ns(head.start - SINCE_2001)?;
        muxer.add_tag(MkvTag::global("TIMECODE", head.time_code.clone()))?;
        muxer.write_header()?;
        Ok(Self {
            muxer,
            length: 1_000_000_000 / i64::from(rate),
        })
    }

    pub fn picture(&mut self, at: i64, key: bool, access_unit: &[u8]) -> anyhow::Result<()> {
        self.put(PICTURE, at, key, h265::with_lengths(access_unit))
    }

    /// The sound of one picture.
    pub fn sound(&mut self, at: i64, frames: &[Frame]) -> anyhow::Result<()> {
        let mut data = Vec::with_capacity(frames.len() * 6);
        for value in frames.iter().flatten() {
            // One more than the highest value would be the lowest one.
            let value = (value.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
            data.extend(&value.to_le_bytes()[..3]);
        }
        self.put(SOUND, at, true, data)
    }

    fn put(&mut self, stream: u32, at: i64, key: bool, data: Vec<u8>) -> anyhow::Result<()> {
        let mut packet = Packet::new(stream, NS, data).with_pts(at);
        packet.duration = Some(self.length);
        packet.flags.keyframe = key;
        Ok(self.muxer.write_packet(&packet)?)
    }

    /// Writes the index, without which a player has to look for every place.
    pub fn end(mut self) -> anyhow::Result<()> {
        Ok(self.muxer.write_trailer()?)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::path::Path;
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use serde_json::json;
    use tempfile::tempdir;

    use super::*;
    use crate::disk::standing::Standing;
    use crate::disk::{Begun, Later};
    use crate::files::{self, HEIGHT, WIDTH, decode, look, probe, unit};

    const FRAMES: usize = SAMPLES as usize / 30;

    fn head() -> Head {
        Head {
            width: WIDTH,
            height: HEIGHT,
            colour: Colour::Quarter,
            rate: 30.try_into().unwrap(),
            start: 1_797_757_200_000_000_000,
            time_code: "10:00:00:00".into(),
        }
    }

    /// Two seconds and a half, whose sound counts its samples.
    fn film(path: &Path) -> Film {
        let file = File::create(path).unwrap();
        let mut film = Film::begin(file, &head(), &unit(0).0).unwrap();
        for n in 0..75 {
            let at = n as i64 * 1_000_000_000 / 30;
            let (data, key) = unit(n);
            film.picture(at, key, &data).unwrap();
            let value = |k: usize| (n * FRAMES + k) as f32 / 8_388_607.0;
            let frames: Vec<Frame> = (0..FRAMES).map(|k| [value(k), -value(k)]).collect();
            film.sound(at, &frames).unwrap();
        }
        film
    }

    /// The pictures as they were encoded.
    fn stream(count: usize) -> Vec<u8> {
        (0..count).flat_map(|n| unit(n).0).collect()
    }

    #[test]
    fn a_player_finds_the_pictures_and_the_sound() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("film.mkv");
        film(&path).end().unwrap();
        let is = probe(&path);
        let format = &is["format"];
        assert_eq!(format["format_name"], "matroska,webm");
        assert_eq!(format["duration"], "2.499000", "it counts in whole ms");
        let tags = &format["tags"];
        assert_eq!(tags["creation_time"], "2026-12-20T09:00:00.000000Z");
        assert_eq!(tags["TIMECODE"], "10:00:00:00");

        let of = |stream: usize, keys: &[&str]| {
            let all = keys.iter().map(|key| is["streams"][stream][key].clone());
            serde_json::Value::from_iter(all)
        };
        let picture = [
            "codec_name",
            "profile",
            "width",
            "height",
            "pix_fmt",
            "r_frame_rate",
        ];
        let wanted = json!(["hevc", "Main", 320, 180, "yuv420p", "30/1"]);
        assert_eq!(of(0, &picture), wanted);
        let colour = [
            "color_range",
            "color_space",
            "color_transfer",
            "color_primaries",
        ];
        // This is what the head says, without a look at the pictures.
        let (said, _) = files::ask(&path, "-nofind_stream_info -show_streams");
        let said = colour.map(|key| said["streams"][0][key].clone());
        assert_eq!(said, ["tv", "bt709", "bt709", "bt709"]);
        let sound = ["codec_name", "sample_rate", "channels"];
        assert_eq!(of(1, &sound), json!(["pcm_s24le", "48000", 2]));

        let packets = is["packets"].as_array().unwrap();
        let keys = packets.iter().filter(|p| p["stream_index"] == 0);
        let keys = keys.map(|p| p["flags"].as_str().unwrap().starts_with('K'));
        let expected: Vec<_> = (0..75).map(|n| n % 30 == 0).collect();
        assert_eq!(keys.collect::<Vec<_>>(), expected);

        let raw = dir.path().join("raw.h265");
        std::fs::write(&raw, stream(75)).unwrap();
        let pictures = "-map 0:v -fps_mode passthrough -f rawvideo";
        assert!(
            decode(&path, pictures) == decode(&raw, pictures),
            "another picture"
        );
        let heard = decode(&path, "-map 0:a -c:a pcm_s24le -f s24le");
        let sent = (0..75 * FRAMES as i32).flat_map(|n| [n, -n]);
        let sent: Vec<u8> = sent.flat_map(|n| n.to_le_bytes()[..3].to_vec()).collect();
        assert!(heard == sent, "another sound");
    }

    #[test]
    fn a_disk_that_stands_for_seconds_stops_nobody() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("film.mkv");
        let gate = Arc::new(Mutex::new(()));
        let stands = gate.lock().unwrap();
        let target = Standing {
            on: Box::new(File::create(&path).unwrap()) as Begun,
            gate: Arc::clone(&gate),
        };
        let (later, writing) = Later::new(target).unwrap();
        let (done, is_done) = channel();
        let thread = thread::spawn(move || {
            let mut film = Film::begin(later, &head(), &unit(0).0).unwrap();
            // Three seconds of a camera, which has 100 Mb/s.
            let mut data = vec![0xAA; 100_000_000 / 8 / 30];
            data[..6].copy_from_slice(&[0, 0, 0, 1, 2, 1]);
            for n in 0..90 {
                let at = n * 1_000_000_000 / 30;
                film.picture(at, n % 30 == 0, &data).unwrap();
                film.sound(at, &[[0.0; 2]; FRAMES]).unwrap();
            }
            done.send(()).unwrap();
            film.end().unwrap();
        });
        let waited = is_done.recv_timeout(Duration::from_secs(20));
        drop(stands);
        waited.expect("it waits for the disk");
        thread.join().unwrap();
        writing.end().unwrap();
        let packets = probe(&path)["packets"].as_array().unwrap().len();
        assert_eq!(packets, 2 * 90);
    }

    #[test]
    fn a_file_that_was_cut_plays_up_to_there() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("film.mkv");
        film(&path).end().unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        let mut last = 75;
        for part in [9, 7, 5, 3] {
            let cut = File::options().write(true).open(&path).unwrap();
            cut.set_len(size * part / 10).unwrap();
            let (is, _) = look(&path);
            let packets = is["packets"].as_array().unwrap();
            let pictures = packets.iter().filter(|p| p["stream_index"] == 0).count();
            assert!(
                pictures < last && pictures > 0,
                "{pictures} pictures of {last}"
            );
            last = pictures;
        }
    }

    #[test]
    fn a_sound_that_is_too_loud_does_not_turn_over() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("film.mkv");
        let file = File::create(&path).unwrap();
        let mut film = Film::begin(file, &head(), &unit(0).0).unwrap();
        film.picture(0, true, &unit(0).0).unwrap();
        film.sound(0, &[[1.5, -1.5], [1.0, -1.0], [0.5, 0.0]])
            .unwrap();
        film.end().unwrap();
        let heard = decode(&path, "-map 0:a -c:a pcm_s24le -f s24le");
        let value = |n: i32| n.to_le_bytes()[..3].to_vec();
        let most = 8_388_607;
        let sent = [most, -most, most, -most, 4_194_304, 0].map(value).concat();
        assert_eq!(heard, sent);
    }
}
