//! What is to be recorded, and what the recorder says about it.

use std::collections::{BTreeMap, BTreeSet};
use std::mem;

use crate::ndi::Told;
use vs_api::{
    Alert, AlertCode, Disk, Recording, Report, Signal, SoundCounts, SourceId, TroubleReason,
};

pub(crate) const PROGRAM: &str = SourceId::PROGRAM;

/// The recorder reports every second. After so many seconds without a word it is gone, and a recording
/// without a file so long is told.
const PATIENCE: u64 = 3;

/// With less room than for so many minutes the operator is told.
const LITTLE: u32 = 60;

#[derive(Clone)]
pub(crate) struct Recordings {
    /// [`PATIENCE`] in frames.
    patience: u64,
    /// What was asked for, and the last frame in which all was well with it: it was asked for, or it had its
    /// file.
    wanted: BTreeMap<SourceId, u64>,
    /// The cameras among them that end with the program.
    with_program: BTreeSet<SourceId>,
    /// The last report and its frame.
    told: Option<(Report, u64)>,
    /// None after the first report.
    early: Option<Early>,
}

/// What came before the first report. Until then nobody knows what is recorded already.
#[derive(Clone, Default)]
struct Early {
    /// What somebody asked for or stopped.
    asked: BTreeSet<SourceId>,
    /// The cameras that begin with the program, when it was not recorded yet.
    cameras: Vec<SourceId>,
    /// What was to be recorded before the start, when it is known.
    stored: Option<BTreeSet<SourceId>>,
}

impl Recordings {
    pub fn new(rate: u32) -> Self {
        Self {
            patience: PATIENCE * u64::from(rate),
            wanted: BTreeMap::new(),
            with_program: BTreeSet::new(),
            told: None,
            early: Some(Early::default()),
        }
    }

    /// What was to be recorded before the start. The recorder may remember something that was stopped while it
    /// was down.
    pub fn restore(&mut self, stored: Option<BTreeSet<SourceId>>) {
        if let Some(early) = &mut self.early {
            early.stored = stored;
        }
    }

    /// What the next start should know. `None` as long as this one does not know it.
    pub fn stored(&self) -> Option<BTreeSet<SourceId>> {
        let wanted = self.wanted.keys();
        let Some(Early { asked, stored, .. }) = &self.early else {
            return Some(wanted.cloned().collect());
        };
        let before = stored.as_ref()?.difference(asked);
        Some(before.chain(wanted).cloned().collect())
    }

    pub fn ask(&mut self, source: SourceId, active: bool, frame: u64) {
        if let Some(early) = &mut self.early {
            early.asked.insert(source.clone());
        }
        if active {
            self.wanted.entry(source).or_insert(frame);
        } else {
            self.wanted.remove(&source);
            self.with_program.remove(&source);
        }
    }

    /// Begins the recording of the program and with it those of the `cameras`, or ends it and those that began
    /// with it. A camera that somebody records already goes on afterwards.
    pub fn ask_program(&mut self, active: bool, cameras: &[SourceId], frame: u64) {
        let begins = active && !self.is_wanted(PROGRAM);
        self.ask(PROGRAM.into(), active, frame);
        if begins {
            match &mut self.early {
                Some(early) => early.cameras = cameras.into(),
                None => self.begin_with_program(cameras, frame),
            }
        }
        self.end_with_program(frame);
    }

    fn begin_with_program(&mut self, cameras: &[SourceId], frame: u64) {
        for camera in cameras {
            if !self.wanted.contains_key(camera) {
                self.ask(camera.clone(), true, frame);
                self.with_program.insert(camera.clone());
            }
        }
    }

    /// Those that end with the program do not go on without it.
    fn end_with_program(&mut self, frame: u64) {
        if !self.is_wanted(PROGRAM) {
            for camera in mem::take(&mut self.with_program) {
                self.ask(camera, false, frame);
            }
        }
    }

    fn is_wanted(&self, source: &str) -> bool {
        self.wanted.contains_key(&SourceId::from(source))
    }

    /// The recorder goes on while vswitcher is away. So what it does when vswitcher comes back is what was
    /// asked for, as far as the sources are `known`. What it only remembers must have been asked for before the
    /// start, too.
    pub fn tell(&mut self, report: Report, frame: u64, known: impl Fn(&SourceId) -> bool) {
        if let Some(early) = self.early.take() {
            let Early {
                asked,
                mut cameras,
                stored,
            } = early;
            let runs = |source: &SourceId| report.recordings.iter().any(|r| r.source == *source);
            let was_wanted = |source| stored.as_ref().is_none_or(|stored| stored.contains(source));
            let begins = self.is_wanted(PROGRAM) && !report.wanted.contains(&PROGRAM.into());
            let wanted = report.wanted.iter();
            let kept = wanted.filter(|source| !asked.contains(*source) && known(source));
            let kept = kept.filter(|source| runs(source) || was_wanted(source));
            let kept: Vec<_> = kept.cloned().collect();
            let ends = report.with_program.iter().filter(|id| kept.contains(id));
            self.with_program.extend(ends.cloned());
            self.wanted
                .extend(kept.into_iter().map(|source| (source, frame)));
            if begins {
                cameras.retain(|camera| !asked.contains(camera));
                self.begin_with_program(&cameras, frame);
            }
            // Somebody may have stopped it meanwhile.
            self.end_with_program(frame);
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
            repeated: file.map_or(0, |f| f.repeated),
            with_program: self.with_program.contains(source),
        }
    }

    pub fn disk(&self, frame: u64) -> Option<Disk> {
        self.report(frame).map(|report| report.disk)
    }

    pub fn sound(&self, frame: u64) -> Signal {
        self.report(frame)
            .map_or(Signal::Off, |report| report.sound)
    }

    /// Nothing without a recorder, so that its last numbers do not look as if all were well.
    pub fn sound_counts(&self, frame: u64) -> Option<SoundCounts> {
        self.report(frame)?.sound_counts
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
            let is_full = trouble.is_some_and(|t| t.reason == TroubleReason::DiskFull);
            let why = match report {
                None => ", nahrávač nebeží",
                // It leaves the rest to the program.
                Some(_) if is_full && source.as_str() != PROGRAM => ", na disku je málo miesta",
                Some(_) => trouble.map_or("", |trouble| because(trouble.reason)),
            };
            let (source, what) = named(source);
            Some(Alert {
                code: AlertCode::NotRecording,
                source,
                text: format!("{what} sa nenahráva{why}"),
                reason: trouble.and_then(|trouble| known(trouble.reason)),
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
                reason: known(cut.reason),
            }
        });
        let little = report
            .filter(|report| !report.recordings.is_empty() && report.disk.minutes_left < LITTLE);
        let little = little.map(|report| {
            let minutes = report.disk.minutes_left;
            // The minutes are those of the cameras, which end first. One without a file counts too, as long as there would
            // be room for it.
            let has_room = |source: &SourceId| {
                let mut troubles = report.troubles.iter();
                !troubles.any(|t| t.source == *source && t.reason == TroubleReason::DiskFull)
            };
            let mut cameras = report.wanted.iter().filter(|it| it.as_str() != PROGRAM);
            let whom = match cameras.any(has_room) {
                true => " kamier",
                false => "",
            };
            Alert {
                code: AlertCode::DiskLow,
                source: None,
                text: format!("Na disku je miesto už len na {minutes} min nahrávania{whom}"),
                reason: None,
            }
        });
        let old = report.filter(|report| report.old_stay).map(|_| Alert {
            code: AlertCode::OldRecordingsStay,
            source: None,
            text: "Staré nahrávky sa nedajú zmazať, miesto na disku nepribúda".into(),
            reason: None,
        });
        let silent = (self.sound(frame) == Signal::Lost).then(|| Alert {
            code: AlertCode::SoundLost,
            source: None,
            text: "Neprichádza zvuk programu".into(),
            reason: None,
        });
        not_recording
            .chain(cut)
            .chain(little)
            .chain(old)
            .chain(silent)
            .collect()
    }
}

/// One that a client can read too.
fn known(reason: TroubleReason) -> Option<TroubleReason> {
    (reason != TroubleReason::Unknown).then_some(reason)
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
            with_program: Vec::new(),
            recordings: Vec::new(),
            disk: Disk::default(),
            old_stay: false,
            sound: Signal::Ok,
            sound_counts: None,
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
