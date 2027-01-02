//! What the tests of Bounce in Place share: the songs, the session they are
//! open in, and the files that a job made.
#![allow(dead_code)]

use core_engine::fixtures::{Builder, Q};
use core_media::caf::{CafReader, CafWriter, WriteMode};
use core_model::automation::AutomationTarget;
use core_model::command::{
    Command, EventCmd, LaneCmd, LooperCmd, MixerCmd, NewLoop, NewMedia, RegionCmd, SequenceCmd,
};
use core_model::document::{Document, DocumentRepr};
use core_model::event::{EventBody, EventSpec, Fade, LoopCount};
use core_model::format::BitDepth;
use core_model::ids::{DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId};
use core_model::input_fx::{Arp, InputFx, InputFxKind};
use core_model::lane::FxActsOn;
use core_model::looper::LoopUnit;
use core_model::mixer::{ParamId, PluginFormat, PluginRef, StripKind};
use core_model::time::Tick;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::recovery::set_autosave_interval_ms;
use vizdaw_ffi::{
    BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSettingsRow, BounceSourceRow,
    ContainerRow, InPlaceCheckRow, InPlaceRequestRow, JobRow, JobStateRow, Session, SlotStatus,
    VizError, set_bounce_settings,
};

static SERIAL: Mutex<()> = Mutex::new(());

pub fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(None);
    reset_host();
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    tail_limit(10_000);
    set_autosave_interval_ms(120_000);
    g
}

pub fn plugin(id: &str, name: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Clap,
        id: id.into(),
        name: name.into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    }
}

pub fn note(beat: i64, beats: i64) -> EventSpec {
    EventSpec::new(Tick(beat * Q), EventBody::note(60, 100, Tick(beats * Q)))
}

/// A song whose first track, "Pad", plays an instrument "Synth".
pub struct Song {
    pub b: Builder,
    pub seq: SeqId,
    pub pad: LaneId,
    pub synth: DestId,
    pub strip: StripId,
}

impl Song {
    pub fn new() -> Song {
        let mut b = Builder::new();
        let instrument = plugin("vizdaw.test.synth4", "Test Synth 4-Out");
        let (synth, _) = b.plugin_dest("Synth", instrument).unwrap();
        let (seq, pad) = b.sequence("Song", "Pad", Some(synth)).unwrap();
        let strip = b.strip_of(StripKind::Instrument(synth)).unwrap();
        Song {
            b,
            seq,
            pad,
            synth,
            strip,
        }
    }

    /// With a note on the pad.
    pub fn played() -> Song {
        let mut s = Song::new();
        s.notes(s.pad, vec![note(0, 1)]);
        s
    }

    pub fn run(&mut self, c: Command) {
        self.b.run(c).unwrap();
    }

    pub fn notes(&mut self, lane: LaneId, events: Vec<EventSpec>) {
        let seq = self.seq;
        self.run(Command::Event(EventCmd::Insert { seq, lane, events }));
    }

    pub fn region(&mut self, lane: LaneId, beat: i64, beats: i64) -> EventId {
        let seq = self.seq;
        self.run(Command::Region(RegionCmd::Insert {
            seq,
            lane,
            tick: Tick(beat * Q),
            length: Tick(beats * Q),
            name: None,
            events: vec![note(beat, 1)],
        }));
        let take = self.b.doc().lane(seq, lane).unwrap().active().unwrap();
        let found = take
            .events
            .values()
            .find(|e| e.tick == Tick(beat * Q) && matches!(e.body, EventBody::MidiRegion { .. }));
        found.unwrap().id
    }

    /// A note in no region, as older songs have them: an edit puts each in
    /// one.
    pub fn loose(&mut self, lane: LaneId, note: EventSpec) {
        let mut repr = DocumentRepr::from(self.b.doc().clone());
        let e = note.with_id(EventId(repr.counters.event));
        repr.counters.event += 1;
        let song = repr.sequences.iter_mut().find(|s| s.id == self.seq);
        let mut lanes = song.unwrap().lanes.iter_mut();
        let l = lanes.find(|l| l.id == lane).unwrap();
        let active = l.active_take;
        let take = l.takes.iter_mut().find(|t| t.id == active).unwrap();
        take.events.insert(e.key(), e);
        self.b = Builder::from_doc(Document::from_parts(repr).unwrap());
    }

    /// Two beats of audio at `beat`, whose file is not there.
    pub fn audio(&mut self, lane: LaneId, name: &str, beat: i64) -> EventId {
        let path = format!("Media/{name}.caf");
        let m = self.b.media(&path, 48_000, 2).unwrap();
        let none = Fade::default();
        self.b
            .region(self.seq, lane, beat * Q, m, 0, 48_000, 0.0, none, none)
            .unwrap()
    }

    pub fn effect(&mut self, lane: LaneId, latch: bool) {
        let seq = self.seq;
        let arp = Arp {
            latch,
            ..Arp::default()
        };
        let chain = vec![InputFx::new(InputFxKind::Arpeggiator(arp))];
        self.run(Command::Lane(LaneCmd::SetInputFx { seq, lane, chain }));
        let acts_on = FxActsOn::Playback;
        self.run(Command::Lane(LaneCmd::SetFxActsOn { seq, lane, acts_on }));
    }

    pub fn looper(&mut self, strip: StripId) {
        let looper = core_host::builtin::looper::looper_ref();
        let slot = self.b.insert(strip, looper).unwrap();
        let seq = self.seq;
        self.run(Command::Looper(LooperCmd::AddLayer {
            slot,
            seq,
            loop_: 0,
            media: NewMedia {
                path: "Media/Loops/Loop 1.caf".into(),
                sample_rate: 48_000,
                channels: 2,
                length_frames: 48_000,
                content_hash: "00".into(),
                name: "Loop 1".into(),
            },
            row: NewLoop {
                unit: LoopUnit::Beats,
                count: 0,
                beats: Some(2),
                frames_exact: 48_000.0,
                rate: 48_000.0,
                bpm: 120.0,
                beats_per_bar: 4,
                offset_beats: 0.0,
                on: true,
                speed: 1.0,
                reversed: false,
            },
        }));
    }

    pub fn key(&mut self, on: StripId, from: StripId, p: PluginRef) -> PluginInstanceId {
        let slot = self.b.insert(on, p).unwrap();
        self.run(Command::Mixer(MixerCmd::SetSidechain {
            slot,
            source: Some(from),
        }));
        slot
    }

    pub fn mute(&mut self, region: EventId) {
        let (events, mute) = (vec![region], true);
        self.run(Command::Event(EventCmd::SetMute { events, mute }));
    }

    /// Open from a folder that has `files`.
    pub fn open_with(self, files: &[&str]) -> (Open, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("P.vizdaw");
        let doc = self.b.finish();
        let depth = doc.settings().format.depth;
        core_model::file::save(&doc, &pkg).unwrap();
        std::fs::create_dir_all(pkg.join("Media")).unwrap();
        for name in files {
            let path = pkg.join(format!("Media/{name}.caf"));
            let mut w = CafWriter::create(&path, 48_000, 2, depth, WriteMode::Normal).unwrap();
            w.write(&[0.5; 96_000]).unwrap();
            w.finish().unwrap();
        }
        let s = Session::open(pkg.display().to_string()).unwrap();
        (Open { s, seq: self.seq }, dir)
    }

    pub fn open(self) -> Open {
        let s = Session::from_document(self.b.finish()).unwrap();
        Open { s, seq: self.seq }
    }
}

pub struct Open {
    pub s: Arc<Session>,
    pub seq: SeqId,
}

impl Open {
    #[track_caller]
    pub fn tracks(&self, lanes: &[LaneId]) -> InPlaceCheckRow {
        self.ask(lanes, &[]).unwrap()
    }

    #[track_caller]
    pub fn regions(&self, regions: &[EventId]) -> InPlaceCheckRow {
        self.ask(&[], regions).unwrap()
    }

    pub fn ask(&self, lanes: &[LaneId], regions: &[EventId]) -> Result<InPlaceCheckRow, VizError> {
        self.s.bounce_in_place_check(InPlaceRequestRow {
            seq: self.seq.0,
            lanes: lanes.iter().map(|l| l.0).collect(),
            regions: regions.iter().map(|r| r.0).collect(),
        })
    }

    #[track_caller]
    pub fn until(&self, what: &str, done: impl Fn() -> bool) {
        let until = Instant::now() + crate::common::wait_limit();
        while !done() {
            assert!(Instant::now() < until, "waited for {what}");
            self.s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until no plug-in loads any more.
    #[track_caller]
    pub fn loaded(&self) {
        self.until("the plug-ins", || {
            let slots = self.s.plugin_slots().unwrap();
            slots.iter().all(|r| r.status != SlotStatus::Loading)
        });
    }
}

#[track_caller]
pub fn refusal(row: InPlaceCheckRow, why: &str) {
    let only = InPlaceCheckRow {
        refusal: Some(why.into()),
        question: None,
        will: vec![],
        notes: vec![],
    };
    assert_eq!(row, only);
}

#[track_caller]
pub fn done(x: Open) {
    x.s.close().unwrap();
}

pub const RATE: u32 = 48_000;
/// A beat at 120 BPM.
pub const BEAT: u64 = 24_000;
/// The ramp of a region's edge, which the new region must have outside the
/// sound.
pub const EDGE: u64 = 72;
/// Test Gain's Gain, up to 2.
pub const GAIN: u64 = 0;
/// And its latency, in frames.
pub const LATENCY: u64 = 1;

pub fn tail_limit(tail_cap_ms: u32) {
    set_bounce_settings(BounceSettingsRow { tail_cap_ms });
}

pub fn mix(seq: SeqId, dir: &Path) -> BounceRequestRow {
    BounceRequestRow {
        seq: seq.0,
        source: BounceSourceRow::Mix,
        range: BounceRangeRow::Song,
        container: ContainerRow::Wav,
        depth: BitDepthRow::Int24,
        rate: RATE,
        dither: false,
        path: Some(dir.join("mix.wav").display().to_string()),
        add_to_project: false,
        replace: false,
        loudness: None,
    }
}

impl Song {
    pub fn gain(&mut self, strip: StripId, value: f64) -> PluginInstanceId {
        let slot = self
            .b
            .insert(strip, plugin("vizdaw.test.gain", "Test Gain"))
            .unwrap();
        let params = vec![(ParamId(GAIN), value)];
        self.run(Command::Mixer(MixerCmd::SetPluginParams { slot, params }));
        slot
    }

    /// The song in a folder of its own, and open. `audio` are its files, each
    /// the same on both sides.
    pub fn saved(self, audio: &[(&str, &[f32])]) -> Disk {
        let both = |(name, x): &(&str, &[f32])| (name.to_string(), [x.to_vec(), x.to_vec()]);
        self.saved_in_stereo(&audio.iter().map(both).collect::<Vec<_>>())
    }

    /// The same, with each file's left and right side.
    pub fn saved_in_stereo(self, audio: &[(String, [Vec<f32>; 2])]) -> Disk {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("P.vizdaw");
        let doc = self.b.finish();
        let depth = doc.settings().format.depth;
        core_model::file::save(&doc, &pkg).unwrap();
        std::fs::create_dir_all(pkg.join("Media")).unwrap();
        for (name, [left, right]) in audio {
            let path = pkg.join(format!("Media/{name}.caf"));
            let mut w = CafWriter::create(&path, RATE, 2, depth, WriteMode::Normal).unwrap();
            let both: Vec<f32> = left.iter().zip(right).flat_map(|(l, r)| [*l, *r]).collect();
            w.write(&both).unwrap();
            w.finish().unwrap();
        }
        let s = Session::open(pkg.display().to_string()).unwrap();
        let trash = dir.path().join("Trash").display().to_string();
        s.debug_set_trash_dir(Some(trash));
        let x = Open { s, seq: self.seq };
        x.loaded();
        // The plug-ins' settings are in the song from here on.
        x.s.save().unwrap();
        Disk { x, pkg, dir }
    }
}

/// A song that is saved.
pub struct Disk {
    pub x: Open,
    pub pkg: PathBuf,
    pub dir: tempfile::TempDir,
}

/// A file that was made.
pub struct File {
    pub part: usize,
    pub from: StripId,
    pub tick: i64,
    pub name: String,
    pub tail_cut: bool,
    pub depth: BitDepth,
    /// The left side.
    pub left: Vec<f32>,
}

impl File {
    /// The first and last frames of the file that are heard.
    pub fn heard(&self) -> (u64, u64) {
        let loud = |x: &f32| x.abs() >= core_engine::bounce::TAIL_THRESHOLD;
        let first = self.left.iter().position(loud).unwrap();
        let last = self.left.iter().rposition(loud).unwrap();
        (first as u64, last as u64)
    }

    pub fn peak(&self) -> f32 {
        self.left.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    pub fn frames(&self) -> u64 {
        self.left.len() as u64
    }
}

impl Disk {
    pub fn start(&self, lanes: &[LaneId]) -> Result<u64, VizError> {
        self.ask(lanes, &[], false)
    }

    pub fn ask(
        &self,
        lanes: &[LaneId],
        regions: &[EventId],
        anyway: bool,
    ) -> Result<u64, VizError> {
        let r = InPlaceRequestRow {
            seq: self.x.seq.0,
            lanes: lanes.iter().map(|l| l.0).collect(),
            regions: regions.iter().map(|r| r.0).collect(),
        };
        self.x.s.bounce_in_place(r, anyway)
    }

    #[track_caller]
    pub fn wait(&self, job: u64) -> JobRow {
        self.x.until("the job", || {
            self.x.s.job(job).unwrap().state != JobStateRow::Running
        });
        self.x.s.job(job).unwrap()
    }

    /// Until the jobs are finished, without `idle`, which would land them. Not
    /// for one with plug-ins, which needs it.
    pub fn settled(&self) {
        let until = Instant::now() + crate::common::wait_limit();
        while !self.x.s.debug_jobs_settled() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The files of a job that is done.
    #[track_caller]
    pub fn made(&self, job: u64) -> Vec<File> {
        let row = self.wait(job);
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
        self.files(job)
    }

    #[track_caller]
    pub fn files(&self, job: u64) -> Vec<File> {
        let made = self.x.s.debug_in_place_made(job);
        let file = |(part, from, tick, path, tail_cut): (_, _, Tick, String, _)| {
            let r = CafReader::open(&self.pkg.join(&path)).unwrap();
            let info = r.info().clone();
            assert_eq!((info.sample_rate, info.channels), (RATE, 2));
            let mut both = vec![0.0; info.frames as usize * 2];
            let read = r.read(0, &mut both, &mut Vec::new()).unwrap();
            assert_eq!(read as u64, info.frames);
            File {
                part,
                from,
                tick: tick.0,
                name: path,
                tail_cut,
                depth: info.depth,
                left: both.iter().step_by(2).copied().collect(),
            }
        };
        made.into_iter().map(file).collect()
    }

    /// Every file in the song's folder that audio goes in.
    pub fn on_disk(&self) -> Vec<String> {
        on_disk(&self.pkg)
    }

    #[track_caller]
    pub fn busy(&self, r: Result<u64, VizError>) {
        assert!(matches!(r, Err(VizError::Busy { .. })), "{r:?}");
    }
}

pub fn on_disk(pkg: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for dir in ["Media", "Media/.incoming"] {
        let Ok(list) = std::fs::read_dir(pkg.join(dir)) else {
            continue;
        };
        let files = list.flatten().filter(|e| e.path().is_file());
        all.extend(files.map(|e| format!("{dir}/{}", e.file_name().to_string_lossy())));
    }
    all.sort();
    all
}

/// "Vox" with a second of audio at bar 1, and "Pad" with a note.
pub fn two() -> (Disk, LaneId, LaneId) {
    let mut s = Song::played();
    let pad = s.pad;
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    (s.saved(&[("vox", &[0.5; 48_000])]), pad, vox)
}

/// What is told of a bounce of "Pad" in [`Song::used_with_a_fader`].
pub const OWN_FADER: &str =
    "All has automation of its own for Pad's channel. Pad (bounced) does not follow.";

impl Song {
    /// "All" uses the song, and moves the fader of "Pad" itself.
    pub fn used_with_a_fader(mut self) -> Song {
        let name = "All".into();
        self.run(Command::Sequence(SequenceCmd::New { name }));
        let all = self.b.doc().sequences().values().next_back().unwrap();
        let (seq, lane) = (all.id, all.lanes[0].id);
        let body = EventBody::Reference {
            seq: self.seq,
            length: None,
            loop_count: LoopCount::Count(1),
            transpose: 0,
        };
        let fader = EventBody::automation(AutomationTarget::StripFader(self.strip), 0.5);
        let events = vec![
            EventSpec::new(Tick::ZERO, body),
            EventSpec::new(Tick::ZERO, fader),
        ];
        self.run(Command::Event(EventCmd::Insert { seq, lane, events }));
        self
    }
}
