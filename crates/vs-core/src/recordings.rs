//! What is to be recorded, and what the recorder says about it.

use std::collections::{BTreeMap, BTreeSet};

use crate::ndi::Told;
use vs_api::{Alert, AlertCode, Disk, Recording, Report, Signal, SourceId, TroubleReason};

pub(crate) const PROGRAM: &str = SourceId::PROGRAM;

/// The recorder reports every second. After so many seconds without a word it is gone, and a recording
/// without a file so long is told.
const PATIENCE: u64 = 3;

/// With less room than for so many minutes the operator is told.
const LITTLE: u32 = 60;

pub(crate) struct Recordings {
    /// [`PATIENCE`] in frames.
    patience: u64,
    /// What was asked for, and the last frame in which all was well with it: it was asked for, or it had its
    /// file.
    wanted: BTreeMap<SourceId, u64>,
    /// The last report and its frame.
    told: Option<(Report, u64)>,
    /// What somebody asked for or stopped before the first report. None after it.
    early: Option<BTreeSet<SourceId>>,
}

impl Recordings {
    pub fn new(rate: u32) -> Self {
        Self {
            patience: PATIENCE * u64::from(rate),
            wanted: BTreeMap::new(),
            told: None,
            early: Some(BTreeSet::new()),
        }
    }

    pub fn ask(&mut self, source: SourceId, active: bool, frame: u64) {
        if let Some(early) = &mut self.early {
            early.insert(source.clone());
        }
        if active {
            self.wanted.entry(source).or_insert(frame);
        } else {
            self.wanted.remove(&source);
        }
    }

    /// The recorder goes on while vswitcher is away. So what it does when vswitcher comes back is what was
    /// asked for, as far as the sources are `known`.
    pub fn tell(&mut self, report: Report, frame: u64, known: impl Fn(&SourceId) -> bool) {
        if let Some(early) = self.early.take() {
            let wanted = report.wanted.iter();
            let kept = wanted.filter(|source| !early.contains(*source) && known(source));
            self.wanted
                .extend(kept.map(|source| (source.clone(), frame)));
        }
        for source in report.recordings.iter().map(|r| &r.source) {
            if let Some(well) = self.wanted.get_mut(source) {
                *well = frame;
            }
        }
        self.told = Some((report, frame));
    }

    /// Whether the time alone changes something on the way from one frame to another.
    pub fn changes(&self, from: u64, to: u64) -> bool {
        let heard = [self.heard()].into_iter();
        let mut ends = heard
            .chain(self.wanted.values().copied())
            .map(|f| f + self.patience);
        ends.any(|end| from < end && end <= to)
    }

    /// The frame of the last report, or of the start.
    fn heard(&self) -> u64 {
        self.told.as_ref().map_or(0, |(_, frame)| *frame)
    }

    /// Whether the recorder does not run.
    pub fn is_silent(&self, frame: u64) -> bool {
        frame >= self.heard() + self.patience
    }

    fn report(&self, frame: u64) -> Option<&Report> {
        let (report, _) = self.told.as_ref()?;
        (!self.is_silent(frame)).then_some(report)
    }

    /// What it says of the outputs over NDI, which are its work, too.
    pub fn ndi(&self, frame: u64) -> Option<&Told> {
        self.report(frame).map(|report| &report.ndi)
    }

    pub fn of_program(&self, frame: u64) -> Recording {
        self.of(&PROGRAM.into(), frame)
    }

    pub fn of_cameras(&self, frame: u64) -> BTreeMap<SourceId, Recording> {
        let wanted = self.wanted.keys();
        let cameras = wanted.filter(|source| source.as_str() != PROGRAM);
        cameras
            .map(|source| (source.clone(), self.of(source, frame)))
            .collect()
    }

    fn of(&self, source: &SourceId, frame: u64) -> Recording {
        let report = self.report(frame);
        let file = report.and_then(|r| r.recordings.iter().find(|r| r.source == *source));
        Recording {
            active: self.wanted.contains_key(source),
            since: file.map(|f| f.since.clone()),
            file: file.map(|f| f.file.clone()),
        }
    }

    pub fn disk(&self, frame: u64) -> Option<Disk> {
        self.report(frame).map(|report| report.disk)
    }

    pub fn sound(&self, frame: u64) -> Signal {
        self.report(frame)
            .map_or(Signal::Off, |report| report.sound)
    }

    /// `name` gives the name of a camera.
    pub fn alerts(&self, frame: u64, name: impl Fn(&SourceId) -> String) -> Vec<Alert> {
        let report = self.report(frame);
        let named = |source: &SourceId| {
            let camera = Some(source).filter(|source| source.as_str() != PROGRAM);
            (camera.cloned(), camera.map_or("Program".into(), &name))
        };
        let not_recording = self.wanted.iter().filter_map(|(source, well)| {
            let troubles = report.map_or(&[][..], |report| &report.troubles);
            let trouble = troubles.iter().find(|t| t.source == *source);
            if trouble.is_none() && frame < well + self.patience {
                return None;
            }
            let why = match report {
                None => ", nahrávač nebeží",
                Some(_) => trouble.map_or("", |trouble| because(trouble.reason)),
            };
            let (source, what) = named(source);
            Some(Alert {
                code: AlertCode::NotRecording,
                source,
                text: format!("{what} sa nenahráva{why}"),
            })
        });
        let cut = report.map_or(&[][..], |report| &report.cut);
        let cut = cut.iter().map(|cut| {
            let (source, what) = named(&cut.source);
            let why = because(cut.reason);
            Alert {
                code: AlertCode::RecordingCut,
                source,
                text: format!("{what}: koniec nahrávky chýba{why}"),
            }
        });
        let little = report
            .filter(|report| !report.recordings.is_empty() && report.disk.minutes_left < LITTLE);
        let little = little.map(|report| Alert {
            code: AlertCode::DiskLow,
            source: None,
            text: format!(
                "Na disku je miesto už len na {} min nahrávania",
                report.disk.minutes_left
            ),
        });
        let silent = (self.sound(frame) == Signal::Lost).then(|| Alert {
            code: AlertCode::SoundLost,
            source: None,
            text: "Neprichádza zvuk programu".into(),
        });
        not_recording
            .chain(cut)
            .chain(little)
            .chain(silent)
            .collect()
    }
}

/// The end of a sentence for the operator.
fn because(reason: TroubleReason) -> &'static str {
    match reason {
        TroubleReason::DiskFull => ", disk je plný",
        TroubleReason::CannotWrite => ", na disk sa nedá zapisovať",
        TroubleReason::CannotEncode => ", grafická karta ho nekóduje",
        TroubleReason::NoPicture => ", neprichádza obraz",
        TroubleReason::Unknown => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_alone_changes_something_only_at_the_end_of_the_patience() {
        let mut recordings = Recordings::new(30);
        // Nothing was heard of the recorder since the start.
        assert!(!recordings.changes(0, 89));
        assert!(recordings.changes(89, 90));
        assert!(!recordings.changes(90, 1000));

        recordings.ask("cam1".into(), true, 110);
        for (from, to, changes) in [
            (110, 199, false),
            (110, 200, true),
            (199, 200, true),
            (199, 500, true),
            (200, 201, false),
        ] {
            assert_eq!(recordings.changes(from, to), changes, "from {from} to {to}");
        }

        let report = Report {
            wanted: Vec::new(),
            recordings: Vec::new(),
            disk: Disk::default(),
            sound: Signal::Ok,
            troubles: Vec::new(),
            cut: Vec::new(),
            ndi: Told::new(),
        };
        recordings.ask("cam1".into(), false, 300);
        recordings.tell(report, 300, |_| true);
        assert!(!recordings.changes(300, 389));
        assert!(recordings.changes(300, 390));
    }
}
