//! The list of what was on air as a timeline for DaVinci Resolve and Premiere Pro: `xmeml`, the XML of Final Cut Pro 7,
//! which both of them open.

use std::collections::BTreeMap;
use std::fmt::{Display, Write};

use crate::cuts::{List, OnAir, Recording};
use crate::tape::SAMPLES;
use crate::time_code::TimeCode;

/// The two channels of the sound.
const CHANNELS: [u32; 2] = [1, 2];

/// One sequence as long as the recording of the program. Below it has a track for each camera that was recorded alone,
/// and on top the program, divided where something else came on air. So it plays as it was, and where a piece of the
/// program is taken away, the camera under it is seen at the same moment. The sound of the program is not divided and
/// not tied to its pieces, so it stays.
///
/// The files are named without a folder, because they are carried to another computer.
pub(crate) fn xmeml(list: &List) -> String {
    let mut xml = Xml::default();
    xml.text
        .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE xmeml>\n");
    let (rate, program) = (list.rate, &list.program);
    let length = program.pictures;
    let mut files = Files {
        rate,
        told: Vec::new(),
    };
    xml.within("xmeml version=\"5\"", |xml| {
        xml.within("sequence id=\"sequence\"", |xml| {
            let name = program.file.trim_end_matches(".mkv");
            xml.leaf("name", format!("{name} cuts"));
            xml.leaf("duration", length);
            xml.rate(rate);
            xml.time_code(rate, program.timecode);
            xml.within("media", |xml| {
                xml.within("video", |xml| {
                    xml.within("format", |xml| xml.picture(program.size, Some(rate)));
                    for track in cameras(list) {
                        xml.within("track", |xml| {
                            for clip in track {
                                xml.clip(&mut files, &clip);
                            }
                        });
                    }
                    xml.within("track", |xml| {
                        for (number, piece) in list.on_air.iter().enumerate() {
                            xml.clip(&mut files, &Clip::of_program(number, piece, program));
                        }
                    });
                });
                xml.within("audio", |xml| {
                    xml.leaf("numOutputChannels", CHANNELS.len());
                    xml.within("format", Xml::sound);
                    for channel in CHANNELS {
                        xml.within("track", |xml| {
                            let clip = Clip::of_sound(channel, program);
                            xml.clip(&mut files, &clip);
                            xml.leaf("outputchannelindex", channel);
                        });
                    }
                });
            });
            // The first one was there from the start.
            for piece in list.on_air.iter().skip(1) {
                xml.within("marker", |xml| {
                    xml.leaf("name", &piece.title);
                    xml.leaf("comment", how(piece));
                    xml.leaf("in", piece.span.from_picture);
                    xml.leaf("out", -1);
                });
            }
        });
    });
    xml.text
}

fn how(piece: &OnAir) -> String {
    let about = if piece.span.exact { "" } else { ", not exact" };
    match piece.fade_seconds {
        Some(seconds) => format!("fade {seconds} s{about}"),
        None => format!("cut{about}"),
    }
}

/// A piece of a file in its place.
struct Clip<'a> {
    id: String,
    name: &'a str,
    /// The number of the file: the program is 0, and the cameras follow.
    file: usize,
    recording: &'a Recording,
    /// Its place in the sequence, in pictures.
    start: u64,
    end: u64,
    /// The first picture of the file that is in it.
    first: u64,
    /// The channel of the sound, when it is not the picture.
    channel: Option<u32>,
}

impl<'a> Clip<'a> {
    fn of_program(number: usize, piece: &'a OnAir, program: &'a Recording) -> Self {
        let (start, end) = (piece.span.from_picture, piece.span.to_picture);
        Self {
            id: format!("program-{number}"),
            name: &piece.title,
            file: 0,
            recording: program,
            start,
            end,
            first: start,
            channel: None,
        }
    }

    fn of_sound(channel: u32, program: &'a Recording) -> Self {
        Self {
            id: format!("sound-{channel}"),
            name: &program.file,
            file: 0,
            recording: program,
            start: 0,
            end: program.pictures,
            first: 0,
            channel: Some(channel),
        }
    }
}

/// The recordings of each camera, as far as they are beside the program. A sequence has nothing before its start.
fn cameras(list: &List) -> impl Iterator<Item = Vec<Clip<'_>>> {
    let mut tracks = BTreeMap::<_, Vec<Clip>>::new();
    for (number, camera) in (1..).zip(&list.cameras) {
        let recording = &camera.recording;
        let track = tracks.entry(&camera.source).or_default();
        // One file can have a picture or two that the one before it has, too. A track has room for one.
        let free = track.last().map_or(0, |before| before.end);
        let starts_at = camera.starts_at_picture;
        let ends_at = starts_at + recording.pictures as i64;
        let start = free.max(starts_at.max(0) as u64);
        let end = list.program.pictures.min(ends_at.max(0) as u64);
        if start < end {
            track.push(Clip {
                id: format!("camera-{number}"),
                name: &camera.name,
                file: number,
                recording,
                start,
                end,
                first: (start as i64 - starts_at) as u64,
                channel: None,
            });
        }
    }
    tracks.into_values()
}

struct Files {
    /// All have the same.
    rate: u64,
    /// The numbers of those that were described already. Later only the number is said.
    told: Vec<usize>,
}

/// XML as it grows. The names of the elements and what stands beside them are ours, only the texts are not.
#[derive(Default)]
struct Xml {
    text: String,
    depth: usize,
}

impl Xml {
    /// An element with others in it. `tag` can have attributes.
    fn within(&mut self, tag: &str, inside: impl FnOnce(&mut Self)) {
        self.line(format_args!("<{tag}>"));
        self.depth += 1;
        inside(self);
        self.depth -= 1;
        let name = tag.split(' ').next().unwrap_or(tag);
        self.line(format_args!("</{name}>"));
    }

    /// An element with a text.
    fn leaf(&mut self, name: &str, value: impl Display) {
        let value = escaped(&value.to_string());
        self.line(format_args!("<{name}>{value}</{name}>"));
    }

    fn line(&mut self, line: impl Display) {
        // A string takes everything.
        let _ = writeln!(self.text, "{:1$}{line}", "", self.depth);
    }

    fn rate(&mut self, rate: u64) {
        self.within("rate", |xml| {
            xml.leaf("timebase", rate);
            xml.leaf("ntsc", "FALSE");
        });
    }

    fn time_code(&mut self, rate: u64, code: TimeCode) {
        self.within("timecode", |xml| {
            xml.rate(rate);
            xml.leaf("string", code);
            xml.leaf("frame", code.pictures);
            xml.leaf("displayformat", "NDF");
        });
    }

    fn picture(&mut self, (width, height): (u32, u32), rate: Option<u64>) {
        self.within("samplecharacteristics", |xml| {
            if let Some(rate) = rate {
                xml.rate(rate);
            }
            xml.leaf("width", width);
            xml.leaf("height", height);
            xml.leaf("anamorphic", "FALSE");
            xml.leaf("pixelaspectratio", "square");
            xml.leaf("fielddominance", "none");
        });
    }

    fn sound(&mut self) {
        self.within("samplecharacteristics", |xml| {
            xml.leaf("depth", 24);
            xml.leaf("samplerate", SAMPLES);
        });
    }

    fn clip(&mut self, files: &mut Files, clip: &Clip) {
        self.within(&format!("clipitem id=\"{}\"", clip.id), |xml| {
            xml.leaf("name", clip.name);
            xml.leaf("duration", clip.recording.pictures);
            xml.rate(files.rate);
            xml.leaf("start", clip.start);
            xml.leaf("end", clip.end);
            xml.leaf("in", clip.first);
            xml.leaf("out", clip.first + clip.end - clip.start);
            xml.file(files, clip);
            if let Some(channel) = clip.channel {
                xml.within("sourcetrack", |xml| {
                    xml.leaf("mediatype", "audio");
                    xml.leaf("trackindex", channel);
                });
                // Whoever moves one of the channels moves both.
                for channel in CHANNELS {
                    xml.within("link", |xml| {
                        xml.leaf("linkclipref", format!("sound-{channel}"));
                        xml.leaf("mediatype", "audio");
                        xml.leaf("trackindex", channel);
                        xml.leaf("clipindex", 1);
                    });
                }
            }
        });
    }

    fn file(&mut self, files: &mut Files, clip: &Clip) {
        let id = format!("file id=\"file-{}\"", clip.file);
        if files.told.contains(&clip.file) {
            return self.line(format_args!("<{id}/>"));
        }
        files.told.push(clip.file);
        let Recording {
            file,
            timecode,
            pictures,
            size,
            ..
        } = clip.recording;
        self.within(&id, |xml| {
            xml.leaf("name", file);
            xml.leaf("pathurl", address(file));
            xml.rate(files.rate);
            xml.leaf("duration", pictures);
            xml.time_code(files.rate, *timecode);
            xml.within("media", |xml| {
                xml.within("video", |xml| xml.picture(*size, None));
                xml.within("audio", |xml| {
                    xml.sound();
                    xml.leaf("channelcount", CHANNELS.len());
                });
            });
        });
    }
}

/// What XML can have in a text. A name can have anything in it.
fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            // XML has no way to write these.
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped
}

/// The name of a file as a part of an address.
fn address(file: &str) -> String {
    let mut address = String::with_capacity(file.len());
    for byte in file.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                address.push(char::from(byte));
            }
            // A string takes everything.
            _ => drop(write!(address, "%{byte:02X}")),
        }
    }
    address
}

#[cfg(test)]
mod tests {
    use vs_api::Command;

    use super::*;
    use crate::cuts::{Cuts, Footage};
    use crate::rehearsal::{Rehearsal, cut, fade, moderatori, scene};

    /// The timeline of a recording from the picture 0 on, in which these things were done.
    fn timeline(
        commands: Vec<(u64, Command)>,
        pictures: u64,
        cameras: impl FnOnce(&Rehearsal) -> Vec<Footage>,
    ) -> String {
        let mut rehearsal = Rehearsal::new();
        let mut cuts = Cuts::new(rehearsal.grid);
        cuts.hear(&rehearsal.state_at(0));
        for (picture, command) in commands {
            for state in rehearsal.at(picture, command) {
                cuts.hear(&state);
            }
        }
        let program = rehearsal.file("program", 0, pictures);
        xmeml(&cuts.list(&program, &cameras(&rehearsal)))
    }

    /// What stands in the elements of this name, in their order.
    fn values<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
        let (open, close) = (format!("<{name}>"), format!("</{name}>"));
        let lines = xml.lines().map(str::trim);
        let values = lines.filter_map(|line| line.strip_prefix(&*open)?.strip_suffix(&*close));
        values.collect()
    }

    /// The parts of the text between these two.
    fn parts<'a>(xml: &'a str, open: &str, close: &str) -> Vec<&'a str> {
        let parts = xml.split(open).skip(1);
        parts
            .map(|part| part.split(close).next().unwrap())
            .collect()
    }

    /// Opened with the reader `fcp_xml` of OpenTimelineIO (27.12.2026).
    #[test]
    fn it_is_the_program_with_its_sound_over_the_cameras() {
        let commands = vec![
            (100, cut("cam3")),
            (150, scene("wide", "Široký & <celý>", "cam5")),
            (200, fade("wide", 500)),
        ];
        let xml = timeline(commands, 300, |rehearsal| {
            vec![
                rehearsal.file("cam5", 0, 300),
                rehearsal.file("cam3", 40, 100),
            ]
        });
        assert_eq!(xml, include_str!("../tests/timeline.xml"));
    }

    #[test]
    fn a_camera_stands_beside_the_program_as_far_as_that_goes() {
        let xml = timeline(vec![], 300, |rehearsal| {
            // The second one began before the first one had taken its last picture, and what is in the third one is
            // in them, too.
            let mut cameras = vec![
                rehearsal.file("cam2", 60, 42),
                rehearsal.file("cam2", 100, 900),
                rehearsal.file("cam2", 90, 910),
            ];
            let mut before = rehearsal.file("cam1", 60, 1000);
            before.first = before.first.back(70);
            cameras.push(before);
            cameras
        });
        let tracks = parts(&xml, "<track>", "</track>");
        let places = tracks.iter().map(|track| {
            let place = ["start", "end", "in", "out"].map(|name| values(track, name));
            place.map(|values| values.join(" "))
        });
        let expected = [
            ["0", "300", "10", "310"],
            ["60 102", "102 300", "0 2", "42 200"],
            // The program, and both channels of its sound.
            ["0", "300", "0", "300"],
            ["0", "300", "0", "300"],
            ["0", "300", "0", "300"],
        ];
        assert!(places.eq(expected), "{xml}");
        assert!(!xml.contains("<marker>"), "nothing was cut");
    }

    #[test]
    fn a_marker_says_how_it_came() {
        let mut rehearsal = Rehearsal::new();
        let mut cuts = Cuts::new(rehearsal.grid);
        cuts.hear(&rehearsal.state_at(0));
        let commands = [
            (30, cut("moderatori")),
            (60, moderatori("cam4")),
            (90, fade("cam5", 1500)),
            (200, cut("cam1")),
        ];
        for (picture, command) in commands {
            // Nobody heard that the fade was over.
            let told = rehearsal.at(picture, command);
            cuts.hear(told.last().unwrap());
        }
        let xml = xmeml(&cuts.list(&rehearsal.file("program", 0, 300), []));
        let markers = parts(&xml, "<marker>", "</marker>");
        let markers = markers.iter().map(|marker| {
            let marker = ["name", "comment", "in"].map(|name| values(marker, name));
            marker.concat()
        });
        let expected = [
            ["Moderatori (Cam 3)", "cut", "30"],
            ["Moderatori (Cam 4)", "cut", "60"],
            ["Cam 5", "fade 1.5 s, not exact", "90"],
            ["Cam 1", "cut, not exact", "200"],
        ];
        assert!(markers.eq(expected), "{xml}");
    }

    #[test]
    fn a_name_can_have_anything_in_it() {
        assert_eq!(escaped("a & <b> \"c\""), "a &amp; &lt;b&gt; \"c\"");
        assert_eq!(
            escaped("a\tb\u{0}c\u{fffe}\u{ffff}d\u{10ffff}"),
            "a b c  d\u{10ffff}"
        );
        let file = "2026-12-27 10-00-00 a_b.c~%š.mkv";
        assert_eq!(address(file), "2026-12-27%2010-00-00%20a_b.c~%25%C5%A1.mkv");
    }
}
