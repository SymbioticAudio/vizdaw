//! Bounce in Place through a session: what the check says, and the files that
//! the job makes. The renders that are planned are tested in
//! `src/bounce_in_place/tests.rs`.
//!
//! One test at a time: the engine host is process-wide.

mod common;

use core_engine::fixtures::{Builder, Q};
use core_engine::offline::FakeInput;
use core_media::caf::{CafReader, CafWriter, WriteMode};
use core_model::automation::AutomationTarget;
use core_model::command::{
    Command, EventCmd, LaneCmd, LooperCmd, MixerCmd, NewLoop, NewMedia, RegionCmd, SettingsCmd,
};
use core_model::document::{Document, DocumentRepr};
use core_model::event::{EventBody, EventSpec, Fade};
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId};
use core_model::input_fx::{Arp, InputFx, InputFxKind};
use core_model::lane::{FxActsOn, InputChannels, LaneInput};
use core_model::looper::LoopUnit;
use core_model::mixer::{Output, ParamId, PluginFormat, PluginRef, StripKind};
use core_model::time::Tick;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::automation::{AutomationModeRow, GesturePhaseRow};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::recovery::set_autosave_interval_ms;
use vizdaw_ffi::{
    AutomationTargetRow, BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSettingsRow,
    BounceSourceRow, ContainerRow, InPlaceCheckRow, InPlaceRequestRow, JobRow, JobStateRow,
    ProjectFormatRow, RecordSpecRow, Session, SlotStatus, VizError, set_bounce_settings,
};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(None);
    reset_host();
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    tail_limit(10_000);
    set_autosave_interval_ms(120_000);
    g
}

fn plugin(id: &str, name: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Clap,
        id: id.into(),
        name: name.into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    }
}

fn note(beat: i64, beats: i64) -> EventSpec {
    EventSpec::new(Tick(beat * Q), EventBody::note(60, 100, Tick(beats * Q)))
}

/// A song whose first track, "Pad", plays an instrument "Synth".
struct Song {
    b: Builder,
    seq: SeqId,
    pad: LaneId,
    synth: DestId,
    strip: StripId,
}

impl Song {
    fn new() -> Song {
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
    fn played() -> Song {
        let mut s = Song::new();
        s.notes(s.pad, vec![note(0, 1)]);
        s
    }

    fn run(&mut self, c: Command) {
        self.b.run(c).unwrap();
    }

    fn notes(&mut self, lane: LaneId, events: Vec<EventSpec>) {
        let seq = self.seq;
        self.run(Command::Event(EventCmd::Insert { seq, lane, events }));
    }

    fn region(&mut self, lane: LaneId, beat: i64, beats: i64) -> EventId {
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
    fn loose(&mut self, lane: LaneId, note: EventSpec) {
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
    fn audio(&mut self, lane: LaneId, name: &str, beat: i64) -> EventId {
        let path = format!("Media/{name}.caf");
        let m = self.b.media(&path, 48_000, 2).unwrap();
        let none = Fade::default();
        self.b
            .region(self.seq, lane, beat * Q, m, 0, 48_000, 0.0, none, none)
            .unwrap()
    }

    fn effect(&mut self, lane: LaneId, latch: bool) {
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

    fn looper(&mut self, strip: StripId) {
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

    fn key(&mut self, on: StripId, from: StripId, p: PluginRef) -> PluginInstanceId {
        let slot = self.b.insert(on, p).unwrap();
        self.run(Command::Mixer(MixerCmd::SetSidechain {
            slot,
            source: Some(from),
        }));
        slot
    }

    fn mute(&mut self, region: EventId) {
        let (events, mute) = (vec![region], true);
        self.run(Command::Event(EventCmd::SetMute { events, mute }));
    }

    /// Open from a folder that has `files`.
    fn open_with(self, files: &[&str]) -> (Open, tempfile::TempDir) {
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

    fn open(self) -> Open {
        let s = Session::from_document(self.b.finish()).unwrap();
        Open { s, seq: self.seq }
    }
}

struct Open {
    s: Arc<Session>,
    seq: SeqId,
}

impl Open {
    #[track_caller]
    fn tracks(&self, lanes: &[LaneId]) -> InPlaceCheckRow {
        self.ask(lanes, &[]).unwrap()
    }

    #[track_caller]
    fn regions(&self, regions: &[EventId]) -> InPlaceCheckRow {
        self.ask(&[], regions).unwrap()
    }

    fn ask(&self, lanes: &[LaneId], regions: &[EventId]) -> Result<InPlaceCheckRow, VizError> {
        self.s.bounce_in_place_check(InPlaceRequestRow {
            seq: self.seq.0,
            lanes: lanes.iter().map(|l| l.0).collect(),
            regions: regions.iter().map(|r| r.0).collect(),
        })
    }

    #[track_caller]
    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let until = Instant::now() + common::wait_limit();
        while !done() {
            assert!(Instant::now() < until, "waited for {what}");
            self.s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until no plug-in loads any more.
    #[track_caller]
    fn loaded(&self) {
        self.until("the plug-ins", || {
            let slots = self.s.plugin_slots().unwrap();
            slots.iter().all(|r| r.status != SlotStatus::Loading)
        });
    }
}

#[track_caller]
fn refusal(row: InPlaceCheckRow, why: &str) {
    let only = InPlaceCheckRow {
        refusal: Some(why.into()),
        question: None,
        will: vec![],
        notes: vec![],
    };
    assert_eq!(row, only);
}

#[track_caller]
fn done(x: Open) {
    x.s.close().unwrap();
}

#[test]
fn what_it_will_do() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let (a, b) = (s.region(pad, 4, 2), s.region(pad, 8, 2));
    let x = s.open();
    let row = x.tracks(&[vox, pad]);
    assert_eq!(row.refusal, None);
    assert_eq!(
        row.will,
        [
            "Pad becomes Pad (bounced), and is muted.",
            "Vox becomes Vox (bounced), and is muted.",
        ]
    );
    assert_eq!(row.notes, Vec::<String>::new());
    let will = |regions: &[EventId]| x.regions(regions).will;
    assert_eq!(
        will(&[a]),
        ["Pad: 1 region becomes Pad (bounced), and is muted."]
    );
    assert_eq!(
        will(&[a, b]),
        ["Pad: 2 regions become Pad (bounced), and are muted."]
    );
    done(x);
}

#[test]
fn several_outputs_become_several_tracks() {
    let _g = serial();
    let mut s = Song::played();
    let dest = s.synth;
    s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 1,
        name: "Synth 2".into(),
    }));
    let pad = s.pad;
    let x = s.open();
    assert_eq!(
        x.tracks(&[pad]).will,
        ["Pad becomes a new track for each of its 2 channels that sounds, and is muted."]
    );
    done(x);
}

#[test]
fn an_external_instrument_is_refused() {
    let _g = serial();
    let mut s = Song::played();
    let hardware = s.b.dest("Hardware", "port:1", 0).unwrap();
    let ext = s.b.lane(s.seq, "Strings", Some(hardware)).unwrap();
    s.notes(ext, vec![note(0, 1)]);
    let pad = s.pad;
    let x = s.open();
    refusal(
        x.tracks(&[pad, ext]),
        "Strings plays an external instrument. Use Track Synth… to record it.",
    );
    done(x);
}

#[test]
fn nothing_chosen_and_nothing_to_play_are_refused() {
    let _g = serial();
    let mut s = Song::played();
    let empty = s.b.lane(s.seq, "Empty", None).unwrap();
    let bare = s.b.lane(s.seq, "Bare", Some(s.synth)).unwrap();
    let pad = s.pad;
    let x = s.open();
    refusal(x.tracks(&[]), "Choose a track or some regions to bounce.");
    refusal(x.tracks(&[empty]), "Empty has nothing to play.");
    refusal(
        x.tracks(&[bare, empty]),
        "Empty and Bare have nothing to play.",
    );
    // Beside one that plays it is only left out.
    let row = x.tracks(&[pad, empty]);
    assert_eq!(row.will, ["Pad becomes Pad (bounced), and is muted."]);
    assert_eq!(row.notes, ["Empty has nothing to play and is left out."]);
    done(x);
}

#[test]
fn what_is_not_there_is_an_error() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    s.region(pad, 0, 4);
    let take = s.b.doc().lane(seq, pad).unwrap().active().unwrap();
    let inside = take.events.values().find(|e| e.region.is_some());
    let inside = inside.unwrap().id;
    let x = s.open();
    assert!(x.ask(&[LaneId(99)], &[]).is_err());
    assert!(x.ask(&[], &[EventId(9_999)]).is_err());
    let e = x.ask(&[], &[inside]).unwrap_err();
    assert!(e.to_string().contains("is no region"), "{e}");
    done(x);
}

#[test]
fn an_open_edit_is_refused() {
    let _g = serial();
    let s = Song::played();
    let pad = s.pad;
    let x = s.open();
    x.s.begin_edit("Drag".into()).unwrap();
    refusal(x.tracks(&[pad]), "Finish the open edit first.");
    x.s.end_edit().unwrap();
    assert_eq!(x.tracks(&[pad]).refusal, None);
    done(x);
}

#[test]
fn a_running_bounce_is_refused() {
    let _g = serial();
    let s = Song::played();
    let pad = s.pad;
    let dir = tempfile::tempdir().unwrap();
    let x = s.open();
    x.s.debug_hold_jobs(true).unwrap();
    let job =
        x.s.bounce(BounceRequestRow {
            seq: x.seq.0,
            source: BounceSourceRow::Mix,
            range: BounceRangeRow::Song,
            container: ContainerRow::Wav,
            depth: BitDepthRow::Int24,
            rate: 48_000,
            dither: false,
            path: Some(dir.path().join("mix.wav").display().to_string()),
            add_to_project: false,
            replace: false,
            loudness: None,
        })
        .unwrap();
    refusal(x.tracks(&[pad]), "A bounce is running.");
    x.s.cancel_job(job).unwrap();
    x.s.debug_hold_jobs(false).unwrap();
    x.until("the bounce", || {
        x.s.job(job).unwrap().state != JobStateRow::Running
    });
    assert_eq!(x.tracks(&[pad]).refusal, None);
    done(x);
}

#[test]
fn a_recording_is_refused() {
    let _g = serial();
    set_fake_input(Some(FakeInput::Signals));
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let lane = s.b.lane(seq, "In", None).unwrap();
    let input = Some(LaneInput::Audio {
        channels: InputChannels::Mono(0),
        return_of: None,
    });
    s.run(Command::Lane(LaneCmd::SetInput { seq, lane, input }));
    s.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane,
        mute: None,
        solo: None,
        arm: Some(true),
    }));
    let x = s.open();
    let spec = RecordSpecRow {
        replace: true,
        punch: None,
        looped: false,
        count_in_bars: 0,
        pre_roll_bars: 0,
        passes_as_takes: true,
    };
    x.s.record(seq.0, spec).unwrap();
    refusal(x.tracks(&[pad]), "Stop recording first.");
    x.s.stop().unwrap();
    x.until("the take", || x.tracks(&[pad]).refusal.is_none());
    done(x);
}

#[test]
fn regions_whose_effects_play_on_are_refused() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let a = s.region(pad, 0, 2);
    s.effect(pad, true);
    let x = s.open();
    refusal(
        x.regions(&[a]),
        "Pad's MIDI effects play on between regions. Bounce the whole track.",
    );
    assert_eq!(x.tracks(&[pad]).refusal, None);
    done(x);
}

#[test]
fn regions_with_loose_notes_in_the_chord_are_refused() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let a = s.region(pad, 4, 2);
    let b = s.region(pad, 8, 2);
    s.loose(pad, note(3, 2));
    s.effect(pad, false);
    let x = s.open();
    refusal(
        x.regions(&[a]),
        "Pad's MIDI effects also hear notes outside the regions. Bounce the whole track.",
    );
    assert_eq!(x.regions(&[b]).refusal, None);
    assert_eq!(x.tracks(&[pad]).refusal, None);
    done(x);
}

#[test]
fn regions_that_overlap_go_along() {
    let _g = serial();
    let mut s = Song::played();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    let ids: Vec<EventId> = [0, 1, 2, 8]
        .iter()
        .map(|beat| s.audio(vox, &format!("vox {beat}"), *beat))
        .collect();
    let (x, _dir) = s.open_with(&["vox 0", "vox 1", "vox 2", "vox 8"]);
    let row = x.regions(&[ids[0]]);
    // The third only touches the first, and overlaps the second.
    let along = "2 regions that overlap the chosen ones are bounced with them.";
    assert_eq!(row.notes, [along]);
    assert_eq!(
        row.will,
        ["Vox: 3 regions become Vox (bounced), and are muted."]
    );
    let along = "1 region that overlaps the chosen ones is bounced with them.";
    assert_eq!(x.regions(&[ids[0], ids[1]]).notes, [along]);
    assert_eq!(x.regions(&[ids[3]]).notes, Vec::<String>::new());
    done(x);
}

#[test]
fn loops_that_are_left_out_are_told() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    s.looper(strip);
    let x = s.open();
    assert_eq!(
        x.tracks(&[pad]).notes,
        ["The loops on Synth are left out. Use To Track in the looper."]
    );
    done(x);
}

#[test]
fn a_key_from_the_same_instrument_is_told() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, dest, strip) = (s.pad, s.synth, s.strip);
    s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 1,
        name: "Synth 2".into(),
    }));
    let two = s.b.strip_of(StripKind::InstrumentOutput(dest, 1)).unwrap();
    s.key(strip, two, plugin("vizdaw.test.ducker", "Test Ducker"));
    let alone = s.b.doc().clone();
    let lead = s.b.lane(s.seq, "Lead", Some(dest)).unwrap();
    s.notes(lead, vec![note(4, 1)]);
    let x = s.open();
    assert_eq!(
        x.tracks(&[pad]).notes,
        [
            "Synth: Test Ducker listens to Synth 2, which has the same instrument. \
             It hears only what is bounced."
        ]
    );
    let seq = x.seq;
    done(x);
    // Where nothing else plays there, it hears it all.
    let s = Session::from_document(alone).unwrap();
    let x = Open { s, seq };
    assert_eq!(x.tracks(&[pad]).notes, Vec::<String>::new());
    done(x);
}

#[test]
fn a_missing_plugin_or_file_is_asked_about() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    let first = s.audio(vox, "take 1", 0);
    s.audio(vox, "take 2", 8);
    let path = s.b.doc().lane(seq, vox).unwrap().audio_out.unwrap();
    let path = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
    // Nothing it needs is missing.
    let gain = plugin("vizdaw.test.gain", "Test Gain");
    s.b.insert(strip, gain).unwrap();
    let whole = s.b.doc().clone();
    let reverb = s.b.insert(strip, plugin("no.such.reverb", "Reverb X"));
    let reverb = reverb.unwrap();
    let x = Open {
        s: Session::from_document(whole).unwrap(),
        seq,
    };
    x.loaded();
    assert_eq!(x.tracks(&[pad]).question, None);
    done(x);

    let ducker = plugin("vizdaw.test.ducker", "Test Ducker");
    let duck = s.key(strip, path, ducker);
    let (x, _dir) = s.open_with(&["take 2"]);
    x.loaded();
    let question = |lanes: &[LaneId]| x.tracks(lanes).question;
    // The file is on the key.
    assert_eq!(
        question(&[pad]).as_deref(),
        Some("Reverb X and take 1 are missing. Bounce Pad without them?")
    );
    assert_eq!(
        question(&[vox]).as_deref(),
        Some("take 1 is missing. Bounce Vox without it?")
    );
    assert_eq!(
        question(&[vox, pad]).as_deref(),
        Some("Reverb X and take 1 are missing. Bounce Pad and Vox without them?")
    );
    // Nothing else plays there.
    refusal(
        x.regions(&[first]),
        "Vox cannot be bounced: take 1 is missing.",
    );
    x.s.set_bypass(duck.0, true).unwrap();
    assert_eq!(
        question(&[pad]).as_deref(),
        Some("Reverb X is missing. Bounce Pad without it?")
    );
    // What is bypassed is not heard in the song either.
    x.s.set_bypass(reverb.0, true).unwrap();
    assert_eq!(question(&[pad]), None);
    done(x);
}

#[test]
fn a_check_changes_nothing() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    let a = s.region(pad, 4, 2);
    s.looper(strip);
    let x = s.open();
    x.loaded();
    x.s.set_gain(strip.0, -3.0).unwrap();
    x.s.set_gain(strip.0, -6.0).unwrap();
    x.s.undo().unwrap();
    let before = (x.s.debug_document_json(), x.s.snapshot().unwrap());
    assert!(before.1.undo_label.is_some() && before.1.redo_label.is_some());
    assert_eq!(x.tracks(&[pad]).refusal, None);
    assert_eq!(x.regions(&[a]).refusal, None);
    let after = (x.s.debug_document_json(), x.s.snapshot().unwrap());
    assert_eq!(after, before);
    done(x);
}

#[test]
fn what_would_be_silent_without_what_is_missing_is_refused() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let gone = s.b.plugin_dest("Keys", plugin("no.such.synth", "Synth X"));
    let keys = s.b.lane(seq, "Keys", Some(gone.unwrap().0)).unwrap();
    s.notes(keys, vec![note(0, 1)]);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "take 1", 0);
    // What only shapes the sound is not why.
    let path = s.b.doc().lane(seq, vox).unwrap().audio_out.unwrap();
    let path = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
    s.b.insert(path, plugin("no.such.reverb", "Reverb X"))
        .unwrap();
    let x = s.open();
    x.loaded();
    refusal(
        x.tracks(&[keys]),
        "Keys cannot be bounced: Synth X is missing.",
    );
    refusal(
        x.tracks(&[keys, vox]),
        "Keys and Vox cannot be bounced: Synth X and take 1 are missing.",
    );
    // Another track plays.
    let row = x.tracks(&[pad, keys]);
    assert_eq!(row.refusal, None);
    assert_eq!(
        row.question.as_deref(),
        Some("Synth X is missing. Bounce Keys without it?")
    );
    done(x);
}

#[test]
fn regions_that_are_silent_are_told_apart_from_their_track() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let two = s.b.lane(s.seq, "Two", Some(s.synth)).unwrap();
    let ids = [0, 4, 8, 12].map(|beat| s.region(pad, beat, 2));
    let other = s.region(two, 0, 2);
    for id in [ids[1], ids[2], other] {
        s.mute(id);
    }
    let x = s.open();
    refusal(
        x.regions(&[ids[1]]),
        "The chosen region of Pad has nothing to play.",
    );
    refusal(
        x.regions(&[ids[1], ids[2]]),
        "The chosen regions of Pad have nothing to play.",
    );
    refusal(
        x.regions(&[ids[1], other]),
        "The chosen regions of Pad and Two have nothing to play.",
    );
    // Only what sounds is counted.
    let row = x.regions(&[ids[0], ids[1], other]);
    assert_eq!(
        row.will,
        ["Pad: 1 region becomes Pad (bounced), and is muted."]
    );
    assert_eq!(
        row.notes,
        ["The chosen region of Two has nothing to play and is left out."]
    );
    assert_eq!(
        x.regions(&ids).will,
        ["Pad: 2 regions become Pad (bounced), and are muted."]
    );
    done(x);
}

#[test]
fn a_bus_with_the_same_instrument_is_told() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, dest, strip) = (s.pad, s.synth, s.strip);
    s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 1,
        name: "Synth 2".into(),
    }));
    let two = s.b.strip_of(StripKind::InstrumentOutput(dest, 1)).unwrap();
    let room = s.b.bus("Room").unwrap();
    let output = Output::Bus(room);
    s.run(Command::Mixer(MixerCmd::SetOutput { strip: two, output }));
    s.key(strip, room, plugin("vizdaw.test.ducker", "Test Ducker"));
    let lead = s.b.lane(s.seq, "Lead", Some(dest)).unwrap();
    s.notes(lead, vec![note(4, 1)]);
    let x = s.open();
    assert_eq!(
        x.tracks(&[pad]).notes,
        [
            "Synth: Test Ducker listens to Room, which carries the same instrument. \
             It hears only what is bounced."
        ]
    );
    done(x);
}

// The files.

const RATE: u32 = 48_000;
/// A beat at 120 BPM.
const BEAT: u64 = 24_000;
/// The ramp of a region's edge, which the new region must have outside the
/// sound.
const EDGE: u64 = 72;
/// Test Gain's Gain, up to 2.
const GAIN: u64 = 0;
/// And its latency, in frames.
const LATENCY: u64 = 1;

fn tail_limit(tail_cap_ms: u32) {
    set_bounce_settings(BounceSettingsRow { tail_cap_ms });
}

fn mix(seq: SeqId, dir: &Path) -> BounceRequestRow {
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
    fn gain(&mut self, strip: StripId, value: f64) -> PluginInstanceId {
        let slot = self
            .b
            .insert(strip, plugin("vizdaw.test.gain", "Test Gain"))
            .unwrap();
        let params = vec![(ParamId(GAIN), value)];
        self.run(Command::Mixer(MixerCmd::SetPluginParams { slot, params }));
        slot
    }

    /// The song in a folder of its own, and open. `audio` are its files.
    fn saved(self, audio: &[(&str, &[f32])]) -> Disk {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("P.vizdaw");
        let doc = self.b.finish();
        let depth = doc.settings().format.depth;
        core_model::file::save(&doc, &pkg).unwrap();
        std::fs::create_dir_all(pkg.join("Media")).unwrap();
        for (name, samples) in audio {
            let path = pkg.join(format!("Media/{name}.caf"));
            let mut w = CafWriter::create(&path, RATE, 2, depth, WriteMode::Normal).unwrap();
            let both: Vec<f32> = samples.iter().flat_map(|x| [*x, *x]).collect();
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
struct Disk {
    x: Open,
    pkg: PathBuf,
    dir: tempfile::TempDir,
}

/// A file that was made.
struct File {
    part: usize,
    from: StripId,
    tick: i64,
    name: String,
    tail_cut: bool,
    depth: BitDepth,
    /// The left side.
    left: Vec<f32>,
}

impl File {
    /// The first and last frames of the file that are heard.
    fn heard(&self) -> (u64, u64) {
        let loud = |x: &f32| x.abs() >= core_engine::bounce::TAIL_THRESHOLD;
        let first = self.left.iter().position(loud).unwrap();
        let last = self.left.iter().rposition(loud).unwrap();
        (first as u64, last as u64)
    }

    fn peak(&self) -> f32 {
        self.left.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    fn frames(&self) -> u64 {
        self.left.len() as u64
    }
}

impl Disk {
    fn start(&self, lanes: &[LaneId]) -> Result<u64, VizError> {
        self.ask(lanes, &[], false)
    }

    fn ask(&self, lanes: &[LaneId], regions: &[EventId], anyway: bool) -> Result<u64, VizError> {
        let r = InPlaceRequestRow {
            seq: self.x.seq.0,
            lanes: lanes.iter().map(|l| l.0).collect(),
            regions: regions.iter().map(|r| r.0).collect(),
        };
        self.x.s.bounce_in_place(r, anyway)
    }

    #[track_caller]
    fn wait(&self, job: u64) -> JobRow {
        self.x.until("the job", || {
            self.x.s.job(job).unwrap().state != JobStateRow::Running
        });
        self.x.s.job(job).unwrap()
    }

    /// Until the jobs are finished, without `idle`, which would land them. Not
    /// for one with plug-ins, which needs it.
    fn settled(&self) {
        let until = Instant::now() + common::wait_limit();
        while !self.x.s.debug_jobs_settled() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The files of a job that is done.
    #[track_caller]
    fn made(&self, job: u64) -> Vec<File> {
        let row = self.wait(job);
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
        self.files(job)
    }

    #[track_caller]
    fn files(&self, job: u64) -> Vec<File> {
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
    fn on_disk(&self) -> Vec<String> {
        on_disk(&self.pkg)
    }

    #[track_caller]
    fn busy(&self, r: Result<u64, VizError>) {
        assert!(matches!(r, Err(VizError::Busy { .. })), "{r:?}");
    }
}

fn on_disk(pkg: &Path) -> Vec<String> {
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
fn two() -> (Disk, LaneId, LaneId) {
    let mut s = Song::played();
    let pad = s.pad;
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    (s.saved(&[("vox", &[0.5; 48_000])]), pad, vox)
}

#[test]
fn the_file_is_float_and_does_not_clip() {
    let _g = serial();
    let mut s = Song::played();
    s.run(Command::Settings(SettingsCmd::SetFormat {
        format: AudioFormat {
            sample_rate: RATE,
            depth: BitDepth::Int16,
        },
        swaps: Vec::new(),
    }));
    let (pad, strip) = (s.pad, s.strip);
    // The synth plays at a quarter of full scale.
    for _ in 0..3 {
        s.gain(strip, 2.0);
    }
    // The fader is after what is taken.
    s.run(Command::Mixer(MixerCmd::SetGain {
        strip,
        gain_db: -6.0,
    }));
    let d = s.saved(&[]);
    let before = d.x.s.debug_document_json();
    let files = d.made(d.start(&[pad]).unwrap());
    let [f] = files.as_slice() else {
        panic!("{} files", files.len());
    };
    assert_eq!(f.depth, BitDepth::Float32);
    assert!((1.95..=2.0).contains(&f.peak()), "{}", f.peak());
    assert_eq!((f.part, f.from, f.tail_cut), (0, strip, false));
    assert_eq!(f.name, "Media/Pad (bounced).caf");
    // The song waits for the landing.
    assert_eq!(d.x.s.debug_document_json(), before);
    done(d.x);
}

#[test]
fn the_file_starts_at_the_first_region() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 64);
    s.region(pad, 64, 2);
    let first = s.b.lane(seq, "First", None).unwrap();
    s.audio(first, "vox 2", 0);
    let mut soft = vec![0.5; 48_000];
    soft[..100].fill(0.0);
    let d = s.saved(&[("vox", &soft), ("vox 2", &soft)]);
    let files = d.made(d.start(&[pad, vox, first]).unwrap());
    assert_eq!(files.len(), 3);
    let (pad, vox, first) = (&files[0], &files[1], &files[2]);
    // With silence before the sound it is the region's own start.
    assert_eq!((vox.part, vox.tick), (1, 64 * Q));
    assert_eq!(vox.heard(), (100, 47_999));
    assert_eq!(vox.frames(), 48_000 + EDGE);
    // This one is loud at once: it begins earlier, by the ramp and less than
    // a tick more.
    assert!(pad.tick < 64 * Q);
    let (from, _) = pad.heard();
    assert!((EDGE..=EDGE + 2).contains(&from), "{from}");
    // The song has no room before its first frame.
    assert_eq!((first.tick, first.heard().0), (0, 100));
    done(d.x);
}

/// The file is where it was in the song, the pickup included.
#[test]
fn a_pickup_is_in_the_file() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    s.run(Command::Sequence(
        core_model::command::SequenceCmd::SetStartOffset {
            seq,
            offset: Tick(2 * Q),
        },
    ));
    s.notes(pad, vec![note(-1, 1)]);
    let d = s.saved(&[]);
    let files = d.made(d.start(&[pad]).unwrap());
    assert!(files[0].tick < -Q && files[0].tick > -Q - Q / 100);
    assert!(files[0].heard().0 >= EDGE);
    done(d.x);
}

/// "Pad" with a click of one frame at its start, near a full one, into an echo
/// that repeats it every `time` half seconds. With `later`, the song goes on
/// for long after it.
fn click(time: f64, later: bool) -> (Disk, LaneId) {
    let mut s = Song::new();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    // A tick is one frame, and so is the click.
    s.b.tempo(seq, &[(0, 160, false)]).unwrap();
    let click = EventSpec::new(Tick(0), EventBody::note(60, 100, Tick(1)));
    s.notes(pad, vec![click]);
    s.gain(strip, 2.0);
    s.gain(strip, 2.0);
    let echo = plugin("vizdaw.test.echo", "Test Echo");
    let slot = s.b.insert(strip, echo).unwrap();
    let params = vec![(ParamId(GAIN), time)];
    s.run(Command::Mixer(MixerCmd::SetPluginParams { slot, params }));
    if later {
        let vox = s.b.lane(seq, "Vox", None).unwrap();
        s.audio(vox, "vox", 200);
    }
    (s.saved(&[("vox", &[0.5; 48_000])]), pad)
}

#[test]
fn a_tail_is_kept_whole() {
    let _g = serial();
    let (d, pad) = click(1.0, false);
    let whole = d.made(d.start(&[pad]).unwrap()).remove(0);
    assert_eq!((whole.tick, whole.heard()), (0, (0, 15 * BEAT)));
    // With room for the region's ramp after the last repeat.
    assert_eq!((whole.frames(), whole.tail_cut), (360_001 + EDGE, false));
    for (k, x) in whole.left.iter().step_by(BEAT as usize).enumerate() {
        assert_eq!(*x, whole.left[0] / (1u32 << k) as f32, "repeat {k}");
    }
    tail_limit(5_000);
    let cut = d.made(d.start(&[pad]).unwrap()).remove(0);
    assert_eq!((cut.frames(), cut.tail_cut), (240_001, true));
    // The limit falls in the silence after the last repeat.
    tail_limit(7_600);
    let near = d.made(d.start(&[pad]).unwrap()).remove(0);
    assert_eq!((near.heard().1, near.tail_cut), (15 * BEAT, false));
    done(d.x);
}

/// Repeats a second apart: silence between them is not the end, also when
/// the song has ended.
#[test]
fn a_slow_echo_is_kept_whole() {
    let _g = serial();
    for later in [false, true] {
        let (d, pad) = click(2.0, later);
        tail_limit(20_000);
        let whole = d.made(d.start(&[pad]).unwrap()).remove(0);
        assert_eq!(whole.heard(), (0, 30 * BEAT), "later: {later}");
        assert_eq!((whole.frames(), whole.tail_cut), (720_001 + EDGE, false));
        // The next repeat is almost a second after the limit.
        tail_limit(5_010);
        let cut = d.made(d.start(&[pad]).unwrap()).remove(0);
        assert_eq!(cut.heard(), (0, 10 * BEAT), "later: {later}");
        assert!(cut.tail_cut, "later: {later}");
        done(d.x);
    }
}

/// An output that no note goes to gets no file.
#[test]
fn a_silent_channel_makes_no_file() {
    let _g = serial();
    let mut s = Song::played();
    let (dest, pad, strip) = (s.synth, s.pad, s.strip);
    s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 1,
        name: "Synth 2".into(),
    }));
    let d = s.saved(&[]);
    let files = d.made(d.start(&[pad]).unwrap());
    let from: Vec<_> = files.iter().map(|f| (f.from, f.name.as_str())).collect();
    assert_eq!(from, [(strip, "Media/Pad (bounced).caf")]);
    done(d.x);
}

/// Two tracks on one instrument take two renders. Each has plug-ins of its
/// own: what automation did in the first is not in the second.
#[test]
fn every_render_begins_afresh() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, synth, strip) = (s.seq, s.pad, s.synth, s.strip);
    let lead = s.b.lane(seq, "Lead", Some(synth)).unwrap();
    s.notes(lead, vec![note(0, 1)]);
    let gain = s.gain(strip, 1.0);
    s.b.insert(strip, plugin("vizdaw.test.echo", "Test Echo"))
        .unwrap();
    let auto = s.b.lane(seq, "Auto", None).unwrap();
    let target = AutomationTarget::PluginParam(gain, ParamId(GAIN));
    for (beat, value) in [(0, 1.0), (2, 0.25)] {
        s.b.event(seq, auto, beat * Q, EventBody::automation(target, value))
            .unwrap();
    }
    let d = s.saved(&[]);
    let files = d.made(d.start(&[pad, lead]).unwrap());
    let names: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        ["Media/Pad (bounced).caf", "Media/Lead (bounced).caf"]
    );
    assert!(files[0].peak() > 0.2);
    assert!(files[0].left == files[1].left, "the same notes");
    assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
    done(d.x);
}

/// The answer to the question is asked for.
#[test]
fn what_is_missing_needs_a_yes() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    s.b.insert(strip, plugin("no.such.reverb", "Reverb X"))
        .unwrap();
    let d = s.saved(&[]);
    let Err(VizError::Model { message }) = d.start(&[pad]) else {
        panic!("it started");
    };
    assert_eq!(message, "Reverb X is missing. Bounce Pad without it?");
    let job = d.ask(&[pad], &[], true).unwrap();
    assert_eq!(d.made(job).len(), 1);
    let problems = d.x.s.job(job).unwrap().problems;
    assert_eq!(
        problems,
        ["Reverb X could not load for the bounce and was bypassed"]
    );
    // A refusal has no way round it.
    let r = d.ask(&[], &[], true);
    assert!(matches!(r, Err(VizError::Model { .. })), "{r:?}");
    done(d.x);
}

/// A file that the song has and the render cannot read: a bounce without it
/// is not what the song plays.
#[test]
fn what_cannot_be_read_fails_the_bounce() {
    let _g = serial();
    let mut s = Song::played();
    let pad = s.pad;
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "here", 0);
    s.audio(vox, "away", 8);
    let d = s.saved(&[("here", &[0.5; 48_000]), ("away", &[0.5; 48_000])]);
    std::fs::remove_file(d.pkg.join("Media/away.caf")).unwrap();
    let before = d.on_disk();
    let row = d.wait(d.start(&[pad, vox]).unwrap());
    assert_eq!(row.state, JobStateRow::Failed, "{row:?}");
    let why = "away could not be read, so nothing was added.";
    assert_eq!(row.message.as_deref(), Some(why));
    assert!(
        row.problems.iter().any(|p| p.starts_with("away: ")),
        "{row:?}"
    );
    assert_eq!(d.on_disk(), before);
    // What the pad is not heard through does not matter.
    assert_eq!(d.made(d.start(&[pad]).unwrap()).len(), 1);
    done(d.x);
}

/// Nor is one without a plug-in that works in the song and did not load for
/// the render.
#[test]
fn a_plugin_that_does_not_load_fails_the_bounce() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    s.gain(strip, 1.0);
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    // The song has its plug-ins; the next to ask for one gets none.
    let bundle = core_host::catalog::Source::clap_bundle(&test_plugins::bundle());
    vizdaw_ffi::catalog::with(|c| c.record(&bundle, Vec::new()));
    let before = d.on_disk();
    let row = d.wait(d.start(&[vox, pad]).unwrap());
    assert_eq!(row.state, JobStateRow::Failed, "{row:?}");
    let why = "Test Synth 4-Out and Test Gain could not load for the bounce, so nothing was added.";
    assert_eq!(row.message.as_deref(), Some(why));
    assert_eq!(d.on_disk(), before);
    assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
    assert_eq!(d.made(d.start(&[vox]).unwrap()).len(), 1);
    done(d.x);
}

/// Nor one that the engine had to bypass while it rendered.
#[test]
fn a_plugin_that_goes_wrong_fails_the_bounce() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    s.b.insert(strip, plugin("vizdaw.test.nan", "Test NaN"))
        .unwrap();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let before = d.on_disk();
    let row = d.wait(d.start(&[vox, pad]).unwrap());
    assert_eq!(row.state, JobStateRow::Failed, "{row:?}");
    let why = "Test NaN stopped working during the bounce, so nothing was added.";
    assert_eq!(row.message.as_deref(), Some(why));
    assert_eq!(d.on_disk(), before);
    assert_eq!(d.made(d.start(&[vox]).unwrap()).len(), 1);
    done(d.x);
}

#[test]
fn cancel_leaves_no_file() {
    let _g = serial();
    let (d, pad, vox) = two();
    let before = (d.on_disk(), d.x.s.debug_document_json());
    // In the render, in the first import and in the second.
    for at in [0.4, 0.82, 0.95] {
        d.x.s.debug_bounce_cancel_at(Some(at)).unwrap();
        let job = d.start(&[pad, vox]).unwrap();
        assert_eq!(d.wait(job).state, JobStateRow::Cancelled, "{at}");
        let after = (d.on_disk(), d.x.s.debug_document_json());
        assert_eq!(after, before, "{at}");
    }
    assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
    done(d.x);
}

#[test]
fn a_failed_write_leaves_no_file() {
    let _g = serial();
    let (d, pad, vox) = two();
    let before = (d.on_disk(), d.x.s.debug_document_json());
    for at in [0, 1] {
        d.x.s.debug_bounce_fail_import(Some(at)).unwrap();
        let row = d.wait(d.start(&[pad, vox]).unwrap());
        assert_eq!(row.state, JobStateRow::Failed, "{at}");
        let name = ["Pad (bounced)", "Vox (bounced)"][at as usize];
        assert!(row.message.unwrap().starts_with(name), "{at}");
        let after = (d.on_disk(), d.x.s.debug_document_json());
        assert_eq!(after, before, "{at}");
    }
    done(d.x);
}

/// A name that a file or the song's history has is not taken.
#[test]
fn a_file_is_never_replaced() {
    let _g = serial();
    let (d, pad, _) = two();
    let there = d.pkg.join("Media/Pad (bounced).caf");
    std::fs::write(&there, b"mine").unwrap();
    let files = d.made(d.start(&[pad]).unwrap());
    assert_ne!(files[0].name, "Media/Pad (bounced).caf");
    assert_eq!(std::fs::read(&there).unwrap(), b"mine");
    done(d.x);
}

#[test]
fn a_second_bounce_is_refused() {
    let _g = serial();
    let (d, pad, vox) = two();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[pad]).unwrap();
    d.busy(d.start(&[vox]));
    refusal(d.x.tracks(&[vox]), "A bounce is running.");
    // To files too, though it changes nothing in the song.
    d.busy(d.x.s.bounce(mix(d.x.seq, d.dir.path())));
    d.x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.made(job).len(), 1);
    assert_eq!(d.on_disk().len(), 2, "{:?}", d.on_disk());
    done(d.x);
}

#[test]
fn while_a_file_bounce_runs() {
    let _g = serial();
    let (d, pad, _) = two();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.x.s.bounce(mix(d.x.seq, d.dir.path())).unwrap();
    d.busy(d.start(&[pad]));
    d.x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Done);
    assert!(d.dir.path().join("mix.wav").exists());
    done(d.x);
}

/// What reads the song's files or changes them all waits.
#[test]
fn exports_and_conversions_wait() {
    let _g = serial();
    let (d, pad, _) = two();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[pad]).unwrap();
    let path = d.dir.path().join("Q.dawproject");
    d.busy(
        d.x.s
            .export_dawproject(vizdaw_ffi::dawproject::DawprojectExportRequestRow {
                seq: d.x.seq.0,
                path: path.display().to_string(),
                replace: false,
                region_gain: vizdaw_ffi::dawproject::RegionGainRow::Apply,
                blocks: vizdaw_ffi::blocks::BlockRule::FixedBars { bars: 4 },
            }),
    );
    d.busy(d.x.s.set_project_format(ProjectFormatRow {
        sample_rate: 44_100,
        depth: BitDepthRow::Int24,
    }));
    d.x.s.cancel_job(job).unwrap();
    d.x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Cancelled);
    done(d.x);
}

/// A minute of audio on "Long", with a plug-in.
fn long() -> (Disk, LaneId, PluginInstanceId) {
    let mut s = Song::new();
    let lane = s.b.lane(s.seq, "Long", None).unwrap();
    let frames = 60 * RATE as usize;
    let m = s.b.media("Media/long.caf", frames as u64, 2).unwrap();
    let none = Fade::default();
    s.b.region(s.seq, lane, 0, m, 0, frames as u64, 0.0, none, none)
        .unwrap();
    let path = s.b.doc().lane(s.seq, lane).unwrap().audio_out.unwrap();
    let strip = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
    let slot = s.gain(strip, 1.0);
    (s.saved(&[("long", &vec![0.5; frames])]), lane, slot)
}

impl Disk {
    /// Waits until the job renders.
    fn renders(&self, job: u64) {
        self.x.until("the render", || {
            self.x.s.job(job).unwrap().progress > 0.0
                || self.x.s.job(job).unwrap().state != JobStateRow::Running
        });
    }
}

#[test]
fn closing_during_a_render_removes_its_files() {
    let _g = serial();
    let (d, lane, _) = long();
    let before = d.on_disk();
    let job = d.start(&[lane]).unwrap();
    d.renders(job);
    d.x.s.close().unwrap();
    assert_eq!(d.on_disk(), before);
    assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
}

/// Finished, and not landed yet.
#[test]
fn closing_before_it_lands_removes_its_files() {
    let _g = serial();
    let (d, pad, vox) = two();
    let before = d.on_disk();
    d.start(&[pad, vox]).unwrap();
    // Nothing lands in an open edit.
    d.x.s.begin_edit("Fader".into()).unwrap();
    d.x.until("the files", || d.x.s.debug_jobs_settled());
    assert_eq!(d.on_disk().len(), before.len() + 2);
    drop(d.x);
    assert_eq!(on_disk(&d.pkg), before);
}

#[test]
fn dropping_the_session_too() {
    let _g = serial();
    for with_plugin in [true, false] {
        let (d, lane, slot) = long();
        if !with_plugin {
            d.x.s.remove_insert(slot.0).unwrap();
        }
        let before = d.on_disk();
        let job = d.start(&[lane]).unwrap();
        d.renders(job);
        let Disk { x, pkg, dir } = d;
        drop(x);
        assert_eq!(on_disk(&pkg), before);
        assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
        drop(dir);
    }
}

/// Also one that is finished and did not land yet. (Until it lands on a track
/// nothing in the song names its file, so a Save after that would clear it
/// away.)
#[test]
fn save_during_a_render_keeps_the_new_file() {
    let _g = serial();
    let mut s = Song::new();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[vox]).unwrap();
    d.x.s.save().unwrap();
    d.x.s.debug_hold_jobs(false).unwrap();
    d.settled();
    d.x.s.save().unwrap();
    assert!(d.x.s.debug_in_place_made(job).is_empty(), "it landed");
    assert_eq!(d.made(job).len(), 1);
    done(d.x);
}

#[test]
fn save_as_during_a_render_is_refused() {
    let _g = serial();
    let (d, pad, _) = two();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[pad]).unwrap();
    let to = d.dir.path().join("Q.vizdaw");
    let Err(VizError::Busy { message }) = d.x.s.save_as(to.display().to_string()) else {
        panic!("it was saved");
    };
    assert_eq!(
        message,
        "Wait for the import or conversion to finish, then save."
    );
    assert!(!to.exists());
    d.x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.made(job).len(), 1);
    done(d.x);
}

#[test]
fn playback_keeps_running_during_a_render() {
    let _g = serial();
    let (d, lane, _) = long();
    d.x.s.play(d.x.seq.0).unwrap();
    d.x.until("the song", || d.x.s.transport().unwrap().tick > 0);
    let job = d.start(&[lane]).unwrap();
    d.renders(job);
    let from = d.x.s.transport().unwrap().tick;
    assert_eq!(d.made(job).len(), 1);
    let t = d.x.s.transport().unwrap();
    assert!(t.playing && t.tick > from, "{t:?}");
    assert_eq!(t.faults, Vec::<String>::new());
    d.x.s.stop().unwrap();
    done(d.x);
}

/// A file that is ready while the song records waits for the take.
#[test]
fn it_does_not_land_in_a_recording() {
    let _g = serial();
    set_fake_input(Some(FakeInput::Signals));
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let lane = s.b.lane(seq, "In", None).unwrap();
    let input = Some(LaneInput::Audio {
        channels: InputChannels::Mono(0),
        return_of: None,
    });
    s.run(Command::Lane(LaneCmd::SetInput { seq, lane, input }));
    s.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane,
        mute: None,
        solo: None,
        arm: Some(true),
    }));
    let d = s.saved(&[]);
    let job = d.start(&[pad]).unwrap();
    let spec = RecordSpecRow {
        replace: true,
        punch: None,
        looped: false,
        count_in_bars: 0,
        pre_roll_bars: 0,
        passes_as_takes: true,
    };
    d.x.s.record(seq.0, spec).unwrap();
    d.busy(d.start(&[pad]));
    d.x.until("the file", || d.x.s.debug_jobs_settled());
    d.x.until("a take", || d.x.s.record_state().unwrap().frames > 4_800);
    assert_eq!(d.x.s.job(job).unwrap().state, JobStateRow::Running);
    d.x.s.stop().unwrap();
    assert_eq!(d.made(job).len(), 1);
    done(d.x);
}

// What happens to the song meanwhile.

const CHANGED: &str = "Pad changed while it was being bounced, so nothing was added.";

/// "Pad" through a gain whose knob the song moves.
fn ridden() -> (Disk, LaneId, PluginInstanceId) {
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let auto = s.b.lane(seq, "Auto", None).unwrap();
    let target = AutomationTarget::PluginParam(gain, ParamId(GAIN));
    for (beat, value) in [(0, 1.0), (1, 0.5), (2, 0.25)] {
        s.b.event(seq, auto, beat * Q, EventBody::automation(target, value))
            .unwrap();
    }
    (s.saved(&[]), pad, gain)
}

/// Starts a bounce, does `meanwhile`, and lets it end.
#[track_caller]
fn meanwhile(d: &Disk, lane: LaneId, meanwhile: impl FnOnce(&Session)) -> JobRow {
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[lane]).unwrap();
    meanwhile(&d.x.s);
    d.x.s.debug_hold_jobs(false).unwrap();
    d.wait(job)
}

/// The song moves a knob, so that Save has new bytes for the plug-in. The
/// user changed nothing.
#[test]
fn a_save_that_stores_a_plugins_state_lands() {
    let _g = serial();
    let (d, pad, gain) = ridden();
    let mut states = Vec::new();
    let row = meanwhile(&d, pad, |s| {
        states.push(s.debug_slot_state(gain.0).unwrap());
        s.play(d.x.seq.0).unwrap();
        for eighth in [3, 5] {
            let there = Q * eighth / 2;
            d.x.until("the song", || s.transport().unwrap().tick > there);
            s.save().unwrap();
            states.push(s.debug_slot_state(gain.0).unwrap());
        }
        s.stop().unwrap();
    });
    assert!(
        states[0] != states[1] && states[1] != states[2],
        "new bytes"
    );
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// An autosave stores them too, and a knob that the user moved before it
/// still counts.
#[test]
fn an_autosave_during_a_render() {
    let _g = serial();
    for moved in [false, true] {
        let (d, pad, gain) = ridden();
        let mut wait = Vec::new();
        let row = meanwhile(&d, pad, |s| {
            wait.push(s.debug_slot_state(gain.0).unwrap());
            s.play(d.x.seq.0).unwrap();
            d.x.until("the song", || s.transport().unwrap().tick > 3 * Q / 2);
            // Something to save.
            s.set_gain(d.x.s.mixer().unwrap().strips[0].id, -3.0)
                .unwrap();
            if moved {
                s.set_param(gain.0, LATENCY, 64.0).unwrap();
            }
            set_autosave_interval_ms(10);
            d.x.until("the autosave", || {
                s.debug_slot_state(gain.0).unwrap() != wait[0]
            });
            set_autosave_interval_ms(120_000);
            s.stop().unwrap();
        });
        let want = if moved {
            JobStateRow::Failed
        } else {
            JobStateRow::Done
        };
        assert_eq!(row.state, want, "{moved}: {row:?}");
        done(d.x);
    }
}

/// Steps that change nothing in the render, and one that is taken back.
#[test]
fn other_edits_do_not_matter() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let d = s.saved(&[]);
    let row = meanwhile(&d, pad, |s| {
        s.set_gain(strip.0, -6.0).unwrap();
        s.debug_set_slot_param(gain.0, GAIN, 0.5).unwrap();
        s.undo().unwrap();
        s.save().unwrap();
    });
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// A knob that the user moves, whether it is a step yet, saved, or neither.
#[test]
fn a_knob_that_is_moved_makes_it_stale() {
    let _g = serial();
    type Move = fn(&Session, u64);
    let moves: [(&str, Move); 4] = [
        ("a step", |s, g| {
            s.debug_set_slot_param(g, GAIN, 0.5).unwrap();
        }),
        ("a step, saved", |s, g| {
            s.debug_set_slot_param(g, GAIN, 0.5).unwrap();
            s.save().unwrap();
        }),
        ("no step", |s, g| s.set_param(g, GAIN, 0.5).unwrap()),
        ("no step, saved", |s, g| {
            s.set_param(g, GAIN, 0.5).unwrap();
            s.save().unwrap();
        }),
    ];
    for (what, turn) in moves {
        let mut s = Song::played();
        let (pad, strip) = (s.pad, s.strip);
        let gain = s.gain(strip, 1.0);
        let d = s.saved(&[]);
        let before = d.on_disk();
        let row = meanwhile(&d, pad, |s| turn(s, gain.0));
        assert_eq!(row.state, JobStateRow::Failed, "{what}: {row:?}");
        assert_eq!(row.message.as_deref(), Some(CHANGED), "{what}");
        assert_eq!(d.on_disk(), before, "{what}");
        done(d.x);
    }
}

/// A hand on the knob while the song plays writes automation, which is not in
/// the song before the hand lets go or the song stops.
#[test]
fn a_knob_that_is_being_written_makes_it_stale() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    s.audio(vox, "vox", 200);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let before = d.on_disk();
    let s = &d.x.s;
    s.set_automation_mode(vec![strip.0], AutomationModeRow::Touch)
        .unwrap();
    let knob = AutomationTargetRow::PluginParam {
        slot: gain.0,
        param: GAIN,
    };
    for (lane, want) in [(pad, JobStateRow::Failed), (vox, JobStateRow::Done)] {
        s.debug_hold_jobs(true).unwrap();
        let job = d.start(&[lane]).unwrap();
        s.play(seq.0).unwrap();
        d.x.until("the song", || s.transport().unwrap().tick > Q / 2);
        s.gesture(knob, GesturePhaseRow::Touch { value: None })
            .unwrap();
        s.gesture(knob, GesturePhaseRow::Value { value: 0.2 })
            .unwrap();
        d.x.until("the plug-in", || {
            (s.debug_plugin_param(gain.0, GAIN).unwrap() - 0.4).abs() < 1e-6
        });
        s.debug_hold_jobs(false).unwrap();
        let row = d.wait(job);
        assert_eq!(row.state, want, "{row:?}");
        if lane == pad {
            assert_eq!(row.message.as_deref(), Some(CHANGED));
            assert_eq!(d.on_disk(), before);
        }
        s.gesture(knob, GesturePhaseRow::Release).unwrap();
        s.stop().unwrap();
    }
    done(d.x);
}

/// So does an edit of the part.
#[test]
fn a_changed_part_makes_it_stale() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let take = s.b.doc().lane(seq, pad).unwrap().active().unwrap();
    let note = take
        .events
        .values()
        .find(|e| matches!(e.body, EventBody::Note { .. }));
    let note = note.unwrap().id.0;
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let before = d.on_disk();
    let higher = |s: &Session, pitch: u8| {
        let edit = vizdaw_ffi::edit::EventEdit::SetPitch {
            events: vec![note],
            pitch,
        };
        s.edit(vizdaw_ffi::edit::EditCommand::Event { edit }, None)
            .unwrap();
    };
    let row = meanwhile(&d, pad, |s| higher(s, 61));
    assert_eq!(row.message.as_deref(), Some(CHANGED));
    assert_eq!(d.on_disk(), before);
    // Another track's edit does not.
    let row = meanwhile(&d, vox, |s| higher(s, 62));
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// A file that comes back or goes missing meanwhile is heard, or is not.
#[test]
fn what_comes_back_or_goes_missing_makes_it_stale() {
    let _g = serial();
    let mut s = Song::played();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "here", 0);
    s.audio(vox, "away", 8);
    let d = s.saved(&[("here", &[0.5; 48_000]), ("away", &[0.5; 48_000])]);
    let (file, aside) = (d.pkg.join("Media/away.caf"), d.dir.path().join("away.caf"));
    let changed = "Vox changed while it was being bounced, so nothing was added.";
    for back in [false, true] {
        let (from, to) = if back {
            (&aside, &file)
        } else {
            (&file, &aside)
        };
        let s = &d.x.s;
        let job = d.ask(&[vox], &[], back).unwrap();
        d.settled();
        std::fs::rename(from, to).unwrap();
        assert!(s.recheck_media().unwrap());
        let row = d.wait(job);
        assert_eq!(row.message.as_deref(), Some(changed), "back: {back}");
    }
    assert_eq!(d.on_disk().len(), 2, "{:?}", d.on_disk());
    done(d.x);
}
