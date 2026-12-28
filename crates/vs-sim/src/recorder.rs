//! A recorder that writes nothing and sends nothing over NDI: it says what the real one would say.

use std::collections::BTreeMap;

use jiff::ZonedDateTime;
use vs_api::{Disk, NdiTold, Recorded, Report, Signal, SourceId, State};

/// The room on the pretended disk.
const FREE: u64 = 500_000_000_000;

#[derive(Default)]
pub(crate) struct Recorder {
    files: BTreeMap<SourceId, Recorded>,
    /// The outputs over NDI, as they were when it looked last.
    ndi: BTreeMap<String, NdiTold>,
}

impl Recorder {
    /// Begins and ends the files and the outputs that the state asks for. Gives the report when there is news in it.
    pub fn follow(&mut self, state: &State, clock: &ZonedDateTime) -> Option<Report> {
        let program = state.recording.active.then(|| SourceId::PROGRAM.into());
        let cameras = state.camera_recordings.keys().cloned();
        let wanted: Vec<SourceId> = program.into_iter().chain(cameras).collect();
        let before = self.files.len();
        self.files.retain(|source, _| wanted.contains(source));
        let mut news = self.files.len() != before;
        for source in wanted {
            self.files.entry(source).or_insert_with_key(|source| {
                news = true;
                Self::begin(source.clone(), clock)
            });
        }
        let ndi = outputs(state);
        news |= self.ndi != ndi;
        self.ndi = ndi;
        news.then(|| self.report(state))
    }

    pub fn report(&self, state: &State) -> Report {
        let rates = &state.recorder;
        let rate = |source: &SourceId| match source.as_str() {
            SourceId::PROGRAM => rates.program_mbps,
            _ => rates.camera_mbps,
        };
        let program = SourceId::from(SourceId::PROGRAM);
        let next = [&program].into_iter().chain(&rates.with_program);
        let files: Vec<_> = match self.files.is_empty() {
            true => next.collect(),
            false => self.files.keys().collect(),
        };
        let cameras = files.iter().filter(|s| **s != &program);
        let cameras = cameras.map(|s| rate(s) + Disk::SOUND_MBPS).sum();
        // Nobody records here for hours.
        let (mbps, minutes) = (rates.program_mbps, Disk::PROGRAM_HOURS * 60);
        let disk = match files.contains(&&program) {
            true if cameras > 0 => Disk::beside_the_program(FREE, mbps, cameras, minutes),
            true => Disk::of(FREE, mbps + Disk::SOUND_MBPS, Disk::KEPT),
            false => Disk::of(FREE, cameras, Disk::kept_by_cameras(minutes, mbps)),
        };
        Report {
            wanted: self.files.keys().cloned().collect(),
            // It ends with the vswitcher that knows it.
            with_program: Vec::new(),
            recordings: self.files.values().cloned().collect(),
            disk,
            old_stay: false,
            sound: Signal::Ok,
            sound_counts: Some(vs_api::SoundCounts::default()),
            troubles: Vec::new(),
            cut: Vec::new(),
            ndi: outputs(state),
        }
    }

    fn begin(source: SourceId, clock: &ZonedDateTime) -> Recorded {
        let start = clock.strftime("%Y-%m-%d %H-%M-%S");
        let file = match source.as_str() {
            SourceId::PROGRAM => format!("{start}.mkv"),
            camera => format!("{start} {camera}.mkv"),
        };
        Recorded {
            source,
            since: clock.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            file,
            repeated: 0,
        }
    }
}

/// Each output that is on goes out to one receiver.
fn outputs(state: &State) -> BTreeMap<String, NdiTold> {
    let on = state.ndi.iter().filter(|(_, output)| output.on);
    let taken = NdiTold {
        signal: Signal::Ok,
        receivers: 1,
    };
    on.map(|(id, _)| (id.clone(), taken)).collect()
}

#[cfg(test)]
mod tests {
    use vs_desk::Desk;

    use super::*;

    #[test]
    fn it_reports_what_began_and_what_ended_and_nothing_else() {
        let desk = Desk::open(vs_desk::strih("test", "0.0.0"), None).unwrap();
        let mut state = desk.switcher().state();
        let mut recorder = Recorder::default();
        let mut files = |state: &State| {
            let news = recorder.follow(state, &ZonedDateTime::now());
            news.map(|report| report.recordings.len())
        };
        assert_eq!(files(&state), None);
        state.recording.active = true;
        assert_eq!(files(&state), Some(1));
        assert_eq!(files(&state), None, "it goes on");
        state.recording.active = false;
        assert_eq!(files(&state), Some(0));
        assert_eq!(files(&state), None);
    }
}
