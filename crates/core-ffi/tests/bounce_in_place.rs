//! Bounce in Place through a session: what the check says. The renders that
//! are planned are tested in `src/bounce_in_place/tests.rs`.
//!
//! One test at a time: the engine host is process-wide.

mod common;

use core_engine::fixtures::{Builder, Q};
use core_engine::offline::FakeInput;
use core_media::caf::{CafWriter, WriteMode};
use core_model::command::{
    Command, EventCmd, LaneCmd, LooperCmd, MixerCmd, NewLoop, NewMedia, RegionCmd,
};
use core_model::document::{Document, DocumentRepr};
use core_model::event::{EventBody, EventSpec, Fade};
use core_model::ids::{DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId};
use core_model::input_fx::{Arp, InputFx, InputFxKind};
use core_model::lane::{FxActsOn, InputChannels, LaneInput};
use core_model::looper::LoopUnit;
use core_model::mixer::{Output, PluginFormat, PluginRef, StripKind};
use core_model::time::Tick;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::{
    BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSourceRow, ContainerRow, InPlaceCheckRow,
    InPlaceRequestRow, JobStateRow, RecordSpecRow, Session, SlotStatus, VizError,
};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(None);
    reset_host();
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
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
