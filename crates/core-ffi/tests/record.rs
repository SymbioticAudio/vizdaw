//! Recording through a session (plan 5c Task 9; sub-project 5 spec
//! §6.2–§6.5, §12.3): audio from the fake input lands as one undo step
//! "Record" in the project format; the loopback device lands a click
//! within two frames of where it played; loop passes become takes with
//! keep and discard; MIDI recorded in a punch replaces only that range;
//! edits made while recording join the step; a full disk, a lost device
//! and Stop end a pass cleanly and keep what was recorded; a save while
//! recording never takes the file being written. Offline only: no audio
//! device is opened and no microphone permission asked.

#![recursion_limit = "256"]

mod common;

use core_engine::fixtures::{Builder, Q};
use core_engine::offline::FakeInput;
use core_media::caf::{CafReader, CafWriter, WriteMode};
use core_model::command::{Command, EventCmd, LaneCmd, RoutingCmd, SequenceCmd};
use core_model::document::Document;
use core_model::event::Fade;
use core_model::format::BitDepth;
use core_model::ids::{AnyId, LaneId, SeqId};
use core_model::lane::{InputChannels, LaneInput, MonitorMode};
use core_model::sequence::SeqLength;
use core_model::time::Tick;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::durable::{DiskFault, set_disk_faults};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input, set_fake_microphone_denied};
use vizdaw_ffi::media::{CLOSED, OWNER_PREFIX, this_machine};
use vizdaw_ffi::record::{set_free_bytes, set_hold_finish, set_ring_frames};
use vizdaw_ffi::rescue::rescue_untitled;
use vizdaw_ffi::{
    EventKindRow, EventRow, MediaOriginRow, RecordSpecRow, Session, TickRange, VizError,
};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time, with its own folder standing for the Trash.
struct Serial {
    _g: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
}

fn serial(input: Option<FakeInput>) -> Serial {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(input);
    set_free_bytes(None);
    set_ring_frames(None);
    set_hold_finish(false);
    set_disk_faults(&[]);
    set_fake_microphone_denied(false);
    vizdaw_ffi::host::inject_stop_recording_fault(false);
    vizdaw_ffi::host::debug_fail_next_host_create(false);
    reset_host();
    Serial {
        _g: g,
        dir: tempfile::tempdir().unwrap(),
    }
}

/// An untitled session whose Trash is the test's folder: closing it moves
/// its recordings there (pre-flight I2 keeps them in the scratch package
/// when the Trash refuses, which would leave them in `$TMPDIR`).
fn untitled(g: &Serial, doc: Document) -> Arc<Session> {
    let s = Session::from_document(doc).unwrap();
    s.debug_set_trash_dir(Some(g.dir.path().join("Trash").display().to_string()));
    s
}

/// A scratch folder of the test's own until it ends: the override is
/// process-wide, and [`Serial`] lets one test at a time run.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(g: &Serial) -> Scratch {
        let p = g.dir.path().join("scratch");
        vizdaw_ffi::media::set_scratch_dir(Some(p.clone()));
        Scratch(p)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        vizdaw_ffi::media::set_scratch_dir(None);
    }
}

/// 120 BPM at 48 kHz: one beat (Q ticks) is 24 000 frames.
const BEAT: i64 = 24_000;

struct Doc {
    doc: Document,
    seq: SeqId,
    keys: LaneId,
    mic: LaneId,
    src: LaneId,
}

/// Sequence "S" (`bars` bars locked): lane "Keys" on the built-in synth
/// with notes at beats 1 and 5, MIDI input from "Keys", armed; lane "Mic"
/// recording fake input 1, armed, monitor Off; lane "Src" (an output
/// path, for regions); one output "Audio 1".
fn doc(bars: i64, arm_keys: bool, arm_mic: bool) -> Doc {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("S", "Keys", Some(synth)).unwrap();
    b.notes(
        seq,
        keys,
        &[(Q, 40, 0x8000, Q / 2), (5 * Q, 41, 0x8000, Q / 2)],
    )
    .unwrap();
    let mic = b.lane(seq, "Mic", None).unwrap();
    let src = b.lane(seq, "Src", None).unwrap();
    let r = b
        .run(Command::Routing(RoutingCmd::AddOutput {
            name: "Audio 1".into(),
            reference: "audio:1-2".into(),
        }))
        .unwrap();
    let out = r
        .created
        .iter()
        .find_map(|id| match id {
            AnyId::Output(o) => Some(*o),
            _ => None,
        })
        .unwrap();
    for lane in [mic, src] {
        b.run(Command::Lane(LaneCmd::SetOutput {
            seq,
            lane,
            output: Some(out),
        }))
        .unwrap();
    }
    b.run(Command::Lane(LaneCmd::SetInput {
        seq,
        lane: keys,
        input: Some(LaneInput::Midi {
            port: Some("Keys".into()),
            channel: None,
        }),
    }))
    .unwrap();
    b.run(Command::Lane(LaneCmd::SetInput {
        seq,
        lane: mic,
        input: Some(LaneInput::Audio {
            channels: InputChannels::Mono(0),
            return_of: None,
        }),
    }))
    .unwrap();
    b.run(Command::Lane(LaneCmd::SetMonitor {
        seq,
        lane: mic,
        monitor: MonitorMode::Off,
    }))
    .unwrap();
    for (lane, on) in [(keys, arm_keys), (mic, arm_mic)] {
        b.run(Command::Lane(LaneCmd::SetFlags {
            seq,
            lane,
            mute: None,
            solo: None,
            arm: Some(on),
        }))
        .unwrap();
    }
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(bars * 4 * Q)),
    }))
    .unwrap();
    Doc {
        doc: b.finish(),
        seq,
        keys,
        mic,
        src,
    }
}

fn spec() -> RecordSpecRow {
    RecordSpecRow {
        replace: true,
        punch: None,
        looped: false,
        count_in_bars: 0,
        pre_roll_bars: 0,
        passes_as_takes: true,
    }
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + common::wait_limit();
    while !ok() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn frames(s: &Session) -> u64 {
    s.record_state().unwrap().frames
}

fn regions(s: &Session, seq: u64, lane: u64) -> Vec<EventRow> {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.media.is_some())
        .collect()
}

fn read(path: &str) -> (core_media::caf::CafInfo, Vec<f32>) {
    let r = CafReader::open(Path::new(path)).unwrap();
    let info = r.info().clone();
    let mut out = vec![0.0; info.frames as usize * usize::from(info.channels)];
    r.read(0, &mut out, &mut Vec::new()).unwrap();
    (info, out)
}

#[test]
fn recording_the_fake_input_is_one_undo_step_in_the_project_format() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.locate(4 * Q).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    let st = s.record_state().unwrap();
    assert!(st.recording);
    assert_eq!(st.lanes.len(), 1);
    assert!(st.lanes[0].audio);
    assert!(
        st.lanes[0]
            .path
            .as_deref()
            .unwrap()
            .starts_with("Media/Recorded/Mic ")
    );
    wait_until("a second of audio", || frames(&s) >= 48_000);
    s.stop().unwrap();
    assert!(!s.record_state().unwrap().recording);
    let snap = s.snapshot().unwrap();
    assert_eq!(snap.undo_label.as_deref(), Some("Record"));
    let media = s.media().unwrap();
    assert_eq!(media.len(), 1);
    let m = &media[0];
    assert_eq!(m.origin, MediaOriginRow::Recorded);
    assert_eq!((m.sample_rate, m.channels, m.offline), (48_000, 1, None));
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1);
    // Where recording started, from the file's first frame (no latency).
    assert_eq!((r[0].tick, r[0].source_offset), (4 * Q, 0));
    assert_eq!(r[0].frames, m.frames);
    // The sine at −12 dBFS, 24-bit as the project is.
    let (info, data) = read(&s.media_file(m.id).unwrap());
    assert_eq!(info.depth, BitDepth::Int24);
    let peak = data.iter().fold(0.0f32, |a, x| a.max(x.abs()));
    assert!((peak - 0.2512).abs() < 0.01, "{peak}");
    s.undo().unwrap();
    assert!(s.media().unwrap().is_empty());
    assert!(regions(&s, d.seq.0, d.mic.0).is_empty());
    s.redo().unwrap();
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1);
    s.close().unwrap();
}

#[test]
fn files_follow_the_project_format() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let mut doc = d.doc.clone();
    doc = core_model::command::apply(
        &doc,
        &Command::Settings(core_model::command::SettingsCmd::SetFormat {
            format: core_model::format::AudioFormat {
                sample_rate: 44_100,
                depth: BitDepth::Int16,
            },
            swaps: Vec::new(),
        }),
    )
    .unwrap()
    .doc;
    let s = untitled(&g, doc);
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4410);
    s.stop().unwrap();
    let m = &s.media().unwrap()[0];
    let (info, _) = read(&s.media_file(m.id).unwrap());
    assert_eq!((info.sample_rate, info.depth), (44_100, BitDepth::Int16));
    assert_eq!(m.sample_rate, 44_100);
    s.close().unwrap();
}

/// A mono CAF of `frames` frames, silent but for 8 frames of 0.9 at `at`.
fn click(path: &Path, frames: usize, at: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut v = vec![0.0f32; frames];
    for x in v.iter_mut().skip(at).take(8) {
        *x = 0.9;
    }
    let mut w = CafWriter::create(path, 48_000, 1, BitDepth::Int24, WriteMode::Normal).unwrap();
    w.write(&v).unwrap();
    w.finish().unwrap();
}

#[test]
fn a_looped_back_click_lands_within_two_frames_of_where_it_played() {
    let g = serial(Some(FakeInput::Loopback(1000)));
    let d = doc(8, false, true);
    // A region on "Src" from beat 1 whose click is 12 000 frames in: it
    // plays at timeline frame 36 000.
    let mut b = Builder::from_doc(d.doc.clone());
    let media = b.media("Media/click.caf", 48_000, 1).unwrap();
    b.region(
        d.seq,
        d.src,
        Q,
        media,
        0,
        48_000,
        0.0,
        Fade::default(),
        Fade::default(),
    )
    .unwrap();
    let s = untitled(&g, b.finish());
    // The file goes where the document names it, in the package.
    s.debug_make_scratch().unwrap();
    click(Path::new(&s.media_file(media.0).unwrap()), 48_000, 12_000);
    s.recheck_media().unwrap();
    assert_eq!(s.media().unwrap()[0].offline, None);
    s.record(d.seq.0, spec()).unwrap();
    wait_until("the click to come back", || frames(&s) >= 48_000 + 1000);
    s.stop().unwrap();
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1, "{r:?}");
    // The device reported 1000 frames of round trip: they come off.
    assert_eq!(r[0].source_offset, 1000);
    let (_, data) = read(&s.media_file(r[0].media.unwrap()).unwrap());
    let k = data.iter().position(|x| x.abs() > 0.2).unwrap() as i64;
    let at = r[0].tick * BEAT / Q + (k - r[0].source_offset as i64);
    assert!((at - 36_000).abs() <= 2, "the click landed at {at}");
    s.close().unwrap();
}

/// Final review I1: a graph latency change mid-pass (a latent plugin's
/// latency switched on) leaves what was recorded after it aligned. A
/// looped-back click before and after the change each land within two
/// frames of where they played, and MIDI played after the change lands
/// where the transport was heard then, not the latency later.
#[test]
fn a_latency_change_mid_pass_keeps_what_follows_aligned() {
    const LATENCY: i64 = 12_000;
    let g = serial(Some(FakeInput::Loopback(1000)));
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    let d = doc(8, true, true);
    // A region on "Src" from beat 1 with clicks 12 000 and 144 000 frames
    // in: they play at timeline frames 36 000 and 168 000.
    let mut b = Builder::from_doc(d.doc.clone());
    let media = b.media("Media/clicks.caf", 192_000, 1).unwrap();
    b.region(
        d.seq,
        d.src,
        Q,
        media,
        0,
        192_000,
        0.0,
        Fade::default(),
        Fade::default(),
    )
    .unwrap();
    let s = untitled(&g, b.finish());
    {
        // The file goes where the document names it, in the package.
        s.debug_make_scratch().unwrap();
        let path = s.media_file(media.0).unwrap();
        let path = Path::new(&path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut v = vec![0.0f32; 192_000];
        for at in [12_000, 144_000] {
            for x in v.iter_mut().skip(at).take(8) {
                *x = 0.9;
            }
        }
        let mut w = CafWriter::create(path, 48_000, 1, BitDepth::Int24, WriteMode::Normal).unwrap();
        w.write(&v).unwrap();
        w.finish().unwrap();
    }
    s.recheck_media().unwrap();
    // A Test Gain on the master, with no latency yet.
    let master = s.mixer().unwrap().strips.last().unwrap().id;
    s.add_insert(
        master,
        None,
        vizdaw_ffi::PluginRefRow {
            format: vizdaw_ffi::PluginFormatTag::Clap,
            id: "vizdaw.test.gain".into(),
            name: "Test Gain".into(),
            vendor: "VizDAW".into(),
            version: "1.0.0".into(),
        },
    )
    .unwrap();
    let slot = s.plugin_slots().unwrap()[0].id;
    wait_until("the gain to load", || {
        s.idle().unwrap();
        s.plugin_slots().unwrap()[0].status == vizdaw_ffi::SlotStatus::Live
    });
    s.record(d.seq.0, spec()).unwrap();
    let tick = |s: &Session| s.transport().unwrap().tick;
    // Plays a quiet note now: `(tick before, tick after)` as heard.
    let play = |s: &Session, pitch: u8| {
        let before = tick(s);
        assert!(s.inject_midi("Keys".into(), vec![0x90, pitch, 10]).unwrap());
        let after = tick(s);
        (before, after)
    };
    wait_until("the first click to come back", || {
        s.idle().unwrap();
        frames(&s) >= 48_000
    });
    let early = play(&s, 60);
    wait_until("a beat on", || frames(&s) >= 72_000);
    assert!(s.inject_midi("Keys".into(), vec![0x80, 60, 0]).unwrap());
    // The latency switches on.
    s.set_param(slot, 1, LATENCY as f64).unwrap();
    wait_until("the latency to apply", || {
        s.idle().unwrap();
        s.levels().unwrap().latency_frames == LATENCY as u64
    });
    let changed_at = frames(&s);
    // Before the second click plays (rendered at run 168 000).
    assert!(
        changed_at < 140_000,
        "the latency changed late: {changed_at}"
    );
    wait_until("the new graph to be heard", || {
        s.idle().unwrap();
        frames(&s) >= changed_at + 2 * LATENCY as u64
    });
    let late = play(&s, 62);
    wait_until("a beat on", || {
        frames(&s) >= changed_at + 2 * LATENCY as u64 + 24_000
    });
    assert!(s.inject_midi("Keys".into(), vec![0x80, 62, 0]).unwrap());
    wait_until("the second click to come back", || {
        s.idle().unwrap();
        frames(&s) >= 168_000 + LATENCY as u64 + 1000 + 4800
    });
    s.stop().unwrap();
    // Audio: each click lands where it played.
    let r = regions(&s, d.seq.0, d.mic.0);
    assert!(!r.is_empty());
    let (_, data) = read(&s.media_file(r[0].media.unwrap()).unwrap());
    let mut clicks = Vec::new();
    for (k, x) in data.iter().enumerate() {
        if *x > 0.5 && clicks.last().is_none_or(|c: &usize| k > c + 100) {
            clicks.push(k);
        }
    }
    assert_eq!(clicks.len(), 2, "{clicks:?}");
    let mut landed = Vec::new();
    for k in clicks {
        let k = k as i64;
        let region = r
            .iter()
            .find(|e| {
                let from = e.source_offset as i64;
                from <= k && k < from + e.frames as i64
            })
            .unwrap_or_else(|| panic!("no region holds file frame {k}: {r:?}"));
        landed.push(region.tick * BEAT / Q + (k - region.source_offset as i64));
    }
    for (at, want) in landed.iter().zip([36_000i64, 168_000]) {
        assert!(
            (at - want).abs() <= 2,
            "a click landed at {at}, not {want}: {r:?}"
        );
    }
    // MIDI: each note where the transport was heard as it was played
    // (within a block or two either way; the latency is 480 ticks).
    let got = notes(&s, d.seq.0, d.keys.0);
    let slack = 2048 * Q / BEAT;
    for (pitch, (before, after)) in [(60u8, early), (62, late)] {
        let (t, _) = *got
            .iter()
            .find(|(_, p)| *p == pitch)
            .unwrap_or_else(|| panic!("note {pitch} not recorded: {got:?}"));
        assert!(
            before - slack <= t && t <= after + slack,
            "note {pitch} landed at tick {t}, played between {before} and {after}"
        );
    }
    s.close().unwrap();
}

/// Takes of `lane` as `(name, region source offsets)`.
fn takes(s: &Session, seq: u64, lane: u64) -> (u32, String) {
    let row = s
        .lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.id == lane)
        .unwrap();
    (row.take_count, row.active_take)
}

#[test]
fn loop_passes_with_keep_and_discard_become_takes() {
    let g = serial(Some(FakeInput::Signals));
    // One bar at 120 BPM: a pass every two seconds (pre-flight M14: wide
    // enough that a keep or discard lands in the pass it was meant for).
    let d = doc(1, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(
        d.seq.0,
        RecordSpecRow {
            looped: true,
            ..spec()
        },
    )
    .unwrap();
    assert!(s.keep_pass().is_ok(), "nothing completed yet: no effect");
    wait_until("pass 2", || s.record_state().unwrap().pass >= 2);
    s.keep_pass().unwrap();
    wait_until("pass 3", || s.record_state().unwrap().pass >= 3);
    s.discard_pass().unwrap();
    let st = s.record_state().unwrap();
    assert_eq!((st.kept, st.discarded), (1, 1));
    // More than a beat into pass 3: a shorter last pass is no take (plan
    // 5c Task 7, pre-flight M3).
    // Counted in run frames (the transport's tick can still read the end
    // of pass 2 right after the wrap): two passes of 4 beats, then 2.
    wait_until("two beats into pass 3", || frames(&s) as i64 >= 10 * BEAT);
    s.stop().unwrap();
    // Pass 1 (kept) and pass 3 (playing at Stop) became takes; pass 2 went.
    assert_eq!(takes(&s, d.seq.0, d.mic.0), (3, "Take 3".into()));
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.undo().unwrap();
    assert_eq!(takes(&s, d.seq.0, d.mic.0), (1, "Take 1".into()));
    s.close().unwrap();
}

fn notes(s: &Session, seq: u64, lane: u64) -> Vec<(i64, u8)> {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .iter()
        .filter(|e| e.kind == EventKindRow::Note)
        .map(|e| (e.tick, e.pitch))
        .collect()
}

#[test]
fn midi_recorded_in_a_punch_replaces_only_that_range() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, true, false);
    let s = untitled(&g, d.doc.clone());
    // Punch beats 4–8: the old note at beat 5 goes, the one at beat 1 stays.
    s.record(
        d.seq.0,
        RecordSpecRow {
            punch: Some(TickRange {
                start: 4 * Q,
                end: 8 * Q,
            }),
            ..spec()
        },
    )
    .unwrap();
    // Before the punch: not recorded.
    wait_until("beat 1", || s.transport().unwrap().tick >= Q);
    assert!(s.inject_midi("Keys".into(), vec![0x90, 60, 100]).unwrap());
    assert!(s.inject_midi("Keys".into(), vec![0x80, 60, 0]).unwrap());
    wait_until("the punch", || s.transport().unwrap().tick >= 5 * Q);
    assert!(s.inject_midi("Keys".into(), vec![0x90, 64, 100]).unwrap());
    wait_until("a beat on", || s.transport().unwrap().tick >= 6 * Q);
    assert!(s.inject_midi("Keys".into(), vec![0x80, 64, 0]).unwrap());
    // Another source: not this lane's.
    assert!(s.inject_midi("Pads".into(), vec![0x90, 65, 100]).unwrap());
    wait_until("the punch out", || {
        s.transport().unwrap().tick >= 8 * Q + Q / 2
    });
    s.stop().unwrap();
    let got = notes(&s, d.seq.0, d.keys.0);
    let pitches: Vec<u8> = got.iter().map(|(_, p)| *p).collect();
    assert_eq!(pitches, vec![40, 64], "{got:?}");
    // Played after beat 5, within a block or two.
    let t = got[1].0;
    assert!((5 * Q..6 * Q).contains(&t), "{t}");
    s.close().unwrap();
}

#[test]
fn edits_made_while_recording_join_the_record_step() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let before = s.lanes(d.seq.0).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    s.rename_sequence(d.seq.0, "Renamed".into()).unwrap();
    // Undoable on its own while recording…
    s.undo().unwrap();
    s.redo().unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    // …and then one step with the recording.
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.undo().unwrap();
    assert_eq!(s.snapshot().unwrap().sequences[0].name, "S");
    assert_eq!(s.lanes(d.seq.0).unwrap(), before);
    assert!(s.snapshot().unwrap().undo_label.is_none());
    s.close().unwrap();
}

#[test]
fn bad_requests_are_refused_and_recording_holds_the_transport() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, false);
    let s = untitled(&g, d.doc.clone());
    let model = |r: Result<(), VizError>| matches!(r, Err(VizError::Model { .. }));
    assert!(model(s.record(d.seq.0, spec())), "nothing armed");
    assert!(model(s.record(999, spec())), "no such sequence");
    s.close().unwrap();
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    for bad in [
        RecordSpecRow {
            count_in_bars: 5,
            ..spec()
        },
        RecordSpecRow {
            pre_roll_bars: 9,
            ..spec()
        },
        RecordSpecRow {
            punch: Some(TickRange { start: Q, end: Q }),
            ..spec()
        },
        RecordSpecRow {
            punch: Some(TickRange {
                start: 0,
                end: i64::MAX,
            }),
            ..spec()
        },
    ] {
        assert!(model(s.record(d.seq.0, bad.clone())), "{bad:?}");
    }
    assert!(model(s.keep_pass()), "nothing is recording");
    s.record(d.seq.0, spec()).unwrap();
    for r in [
        s.record(d.seq.0, spec()),
        s.locate(0),
        s.play(d.seq.0),
        s.set_loop(true),
        s.save_as("/tmp/never.vizdaw".into()),
    ] {
        assert!(matches!(r, Err(VizError::Busy { .. })), "{r:?}");
    }
    // The transport bar's steps and winds (plan 7d review M2).
    for r in [
        s.transport_step_bar(true),
        s.transport_key_step(false),
        s.transport_wind(1.0),
    ] {
        match r {
            Err(VizError::Busy { message }) => assert_eq!(message, "Stop recording first."),
            other => panic!("{other:?}"),
        }
    }
    assert!(s.transport_hold_end().is_ok(), "no hold is owed");
    assert!(model(s.keep_pass()), "not loop recording");
    s.stop().unwrap();
    s.close().unwrap();
    // An input channel the device does not have.
    let mut doc = d.doc.clone();
    doc = core_model::command::apply(
        &doc,
        &Command::Lane(LaneCmd::SetInput {
            seq: d.seq,
            lane: d.mic,
            input: Some(LaneInput::Audio {
                channels: InputChannels::Stereo(2),
                return_of: None,
            }),
        }),
    )
    .unwrap()
    .doc;
    let s = untitled(&g, doc);
    assert!(model(s.record(d.seq.0, spec())));
    assert!(!s.record_state().unwrap().recording);
    assert!(s.media().unwrap().is_empty());
    s.close().unwrap();
}

/// Pre-flight M6 (plan 5c Task 11): with the microphone refused (a fake
/// state: the real permission is never read), Record refuses with why, not
/// with a channel count, every time: the reason outlives the faults Play
/// clears.
// The fake denial goes through the platform's permission, which exists
// where live audio does (macOS asks; Linux never refuses; Windows reads
// its microphone privacy setting).
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[test]
fn a_refused_microphone_is_why_record_refuses() {
    let g = serial(None);
    set_fake_microphone_denied(true);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    for _ in 0..2 {
        match s.record(d.seq.0, spec()) {
            Err(VizError::Model { message }) => assert!(
                message.starts_with("VizDAW may not use audio input"),
                "{message}"
            ),
            r => panic!("{r:?}"),
        }
        assert!(!s.record_state().unwrap().recording);
    }
    assert!(s.media().unwrap().is_empty());
    s.close().unwrap();
    // Allowed (and no input): the channel count is the reason.
    set_fake_microphone_denied(false);
    let s = untitled(&g, d.doc.clone());
    match s.record(d.seq.0, spec()) {
        Err(VizError::Model { message }) => {
            assert!(message.contains("0 channel(s)"), "{message}")
        }
        r => panic!("{r:?}"),
    }
    s.close().unwrap();
}

/// B-024: Record refused for want of input channels leaves the transport
/// stopped, so the refusal is never followed by a plain playback in place
/// of the recording; the reason names the missing channels.
#[test]
fn a_refused_record_leaves_the_transport_stopped() {
    let g = serial(None);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    match s.record(d.seq.0, spec()) {
        Err(VizError::Model { message }) => {
            assert!(message.contains("0 channel(s)"), "{message}")
        }
        r => panic!("{r:?}"),
    }
    assert!(!s.record_state().unwrap().recording);
    assert!(!s.transport().unwrap().playing, "nothing plays");
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!s.transport().unwrap().playing, "nor starts later");
    assert!(s.media().unwrap().is_empty());
    s.close().unwrap();
}

/// Task 11 review I1: an edit during a pass that no longer wants audio
/// input neither closes nor restarts the input under the pass, and the
/// change applies once the pass ends, with no further edit. Since plan
/// 5d-1 Ruling 18 a disarm is refused (`Busy`); removing the recording
/// lane (still allowed, pre-flight I3) is the edit that drops the want.
#[test]
fn input_stays_open_until_the_pass_ends() {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    let rel = s.record_state().unwrap().lanes[0].path.clone().unwrap();
    assert_eq!(s.debug_input_open(), Some(true));
    let changes = s.debug_input_changes().unwrap();
    wait_until("half a second of audio", || frames(&s) >= 24_000);
    let disarm = EditCommand::Lane {
        edit: LaneEdit::SetFlags {
            seq: d.seq.0,
            lane: d.mic.0,
            mute: None,
            solo: None,
            arm: Some(false),
        },
    };
    assert!(matches!(s.edit(disarm, None), Err(VizError::Busy { .. })));
    // The only lane wanting audio input goes.
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::Remove {
                seq: d.seq.0,
                lane: d.mic.0,
            },
        },
        None,
    )
    .unwrap();
    assert_eq!(s.debug_input_open(), Some(true), "closed under the pass");
    assert_eq!(s.debug_input_changes(), Some(changes), "restarted mid-pass");
    wait_until("a second of audio", || frames(&s) >= 48_000);
    assert!(s.record_state().unwrap().recording);
    s.stop().unwrap();
    assert!(!s.record_state().unwrap().recording);
    assert_eq!(
        s.debug_input_open(),
        Some(false),
        "the change applies after, with no further edit"
    );
    // The take (kept, its lane gone) is whole: the fake sine runs to its
    // last frame.
    let (_, data) = read(&pkg.join(&rel).display().to_string());
    assert!(data.len() >= 48_000);
    let tail = &data[data.len() - 4_800..];
    let peak = tail.iter().fold(0.0f32, |a, x| a.max(x.abs()));
    assert!(peak > 0.2, "silent tail: {peak}");
    s.close().unwrap();
}

/// Task 11 re-review m1: a pass whose engine stop fails still lets go of
/// the input, so the next lane edit reaches it at once.
#[test]
fn a_failed_stop_releases_the_input() {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    use vizdaw_ffi::host::inject_stop_recording_fault;
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    assert_eq!(s.debug_input_open(), Some(true));
    inject_stop_recording_fault(true);
    s.stop().unwrap();
    inject_stop_recording_fault(false);
    assert!(!s.record_state().unwrap().recording);
    let arm = |on: bool| {
        s.edit(
            EditCommand::Lane {
                edit: LaneEdit::SetFlags {
                    seq: d.seq.0,
                    lane: d.mic.0,
                    mute: None,
                    solo: None,
                    arm: Some(on),
                },
            },
            None,
        )
        .unwrap();
    };
    // Not held back: each change reaches the input (on its own thread,
    // plan 5d-1 Ruling 13).
    arm(false);
    wait_until("the disarm to close the input", || {
        s.debug_input_open() == Some(false)
    });
    arm(true);
    wait_until("the arm to open the input", || {
        s.debug_input_open() == Some(true)
    });
    s.close().unwrap();
}

#[test]
fn a_full_disk_ends_the_pass_and_keeps_what_was_recorded() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    set_free_bytes(Some(50 << 20));
    assert!(matches!(
        s.record(d.seq.0, spec()),
        Err(VizError::Busy { .. })
    ));
    set_free_bytes(Some(500 << 20));
    s.record(d.seq.0, spec()).unwrap();
    assert!(
        s.idle()
            .unwrap()
            .problems
            .iter()
            .any(|p| p.contains("less than 1 GB")),
        "a warning first"
    );
    wait_until("audio", || frames(&s) >= 4800);
    set_free_bytes(Some(50 << 20));
    let mut problems = Vec::new();
    wait_until("the pass to end", || {
        problems.extend(s.idle().unwrap().problems);
        !s.record_state().unwrap().recording
    });
    assert!(
        problems
            .iter()
            .any(|p| p == "Recording stopped: the disk is almost full."),
        "{problems:?}"
    );
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1, "kept");
    set_free_bytes(None);
    s.close().unwrap();
}

#[test]
fn a_device_that_goes_away_ends_the_pass_cleanly() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    // The output (and its renderer, with the tap) goes.
    reset_host();
    let mut problems = Vec::new();
    wait_until("the pass to end", || {
        problems.extend(s.idle().unwrap().problems);
        !s.record_state().unwrap().recording
    });
    assert!(
        problems
            .iter()
            .any(|p| p.contains("audio device went away")),
        "{problems:?}"
    );
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1);
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    // Pre-flight M11: the transport says the input was lost.
    let faults = s.transport().unwrap().faults;
    assert!(faults.iter().any(|f| f == "input-lost"), "{faults:?}");
    s.close().unwrap();
}

/// Plays `pitch` on source "Keys" from beat `beat` (from 0) for half a
/// beat, waiting for the transport to get there.
fn note_at(s: &Session, pitch: u8, beat: i64) {
    wait_until("the note's beat", || {
        s.transport().unwrap().tick >= beat * Q
    });
    assert!(
        s.inject_midi("Keys".into(), vec![0x90, pitch, 100])
            .unwrap()
    );
    wait_until("the note's end", || {
        s.transport().unwrap().tick >= beat * Q + Q / 2
    });
    assert!(s.inject_midi("Keys".into(), vec![0x80, pitch, 0]).unwrap());
}

/// Reports a new default output device and polls the transport, which
/// rebuilds the engine on it.
fn rebuild_device(s: &Session) {
    use core_engine::backend::BackendEvent;
    use vizdaw_ffi::host::{hosts_created, simulate_event};
    let created = hosts_created();
    simulate_event(BackendEvent::DefaultDeviceChanged);
    s.transport().unwrap();
    assert_eq!(hosts_created(), created + 1, "no rebuild");
}

/// A few `idle`s, which must not end the pass; their problems.
fn idle_on(s: &Session) -> Vec<String> {
    let mut problems = Vec::new();
    for _ in 0..5 {
        problems.extend(s.idle().unwrap().problems);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        s.record_state().unwrap().recording,
        "the pass ended: {problems:?}"
    );
    problems
}

/// The recorded note of `pitch`, which must be one and lie in beat `beat`.
fn note_in_beat(got: &[(i64, u8)], pitch: u8, beat: i64) {
    let ticks: Vec<i64> = got
        .iter()
        .filter(|(_, p)| *p == pitch)
        .map(|(t, _)| *t)
        .collect();
    assert_eq!(ticks.len(), 1, "{pitch}: {got:?}");
    assert!(
        (beat * Q..(beat + 1) * Q).contains(&ticks[0]),
        "{pitch} at {}: {got:?}",
        ticks[0]
    );
}

/// Backlog "Count-in survives a device rebuild" (plan backlog-a R3): a
/// MIDI-only pass records on through a device rebuild; what was played
/// before it and after it are both in the take, where they were played.
#[test]
fn a_midi_only_pass_survives_a_rebuild() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, true, false);
    let s = untitled(&g, d.doc.clone());
    s.record(
        d.seq.0,
        RecordSpecRow {
            replace: false,
            ..spec()
        },
    )
    .unwrap();
    note_at(&s, 60, 1);
    rebuild_device(&s);
    let problems = idle_on(&s);
    assert!(
        !problems.iter().any(|p| p.contains("went away")),
        "{problems:?}"
    );
    note_at(&s, 64, 3);
    idle_on(&s);
    s.stop().unwrap();
    let got = notes(&s, d.seq.0, d.keys.0);
    note_in_beat(&got, 60, 1);
    note_in_beat(&got, 64, 3);
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.close().unwrap();
}

/// Review focus: two rebuilds in a row during one MIDI-only pass.
#[test]
fn a_midi_only_pass_survives_two_rebuilds() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, true, false);
    let s = untitled(&g, d.doc.clone());
    s.record(
        d.seq.0,
        RecordSpecRow {
            replace: false,
            ..spec()
        },
    )
    .unwrap();
    note_at(&s, 60, 1);
    rebuild_device(&s);
    idle_on(&s);
    note_at(&s, 62, 3);
    // The second rebuild replaces the tap the first one installed.
    rebuild_device(&s);
    idle_on(&s);
    note_at(&s, 64, 5);
    idle_on(&s);
    s.stop().unwrap();
    let got = notes(&s, d.seq.0, d.keys.0);
    note_in_beat(&got, 60, 1);
    note_in_beat(&got, 62, 3);
    note_in_beat(&got, 64, 5);
    s.close().unwrap();
}

/// Review focus: a MIDI-only pass whose rebuild finds no device ends as an
/// audio pass does, with what was recorded kept.
#[test]
fn a_midi_only_pass_ends_cleanly_when_the_rebuild_finds_no_device() {
    use core_engine::backend::BackendEvent;
    use vizdaw_ffi::host::{debug_fail_next_host_create, simulate_event};
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, true, false);
    let s = untitled(&g, d.doc.clone());
    s.record(
        d.seq.0,
        RecordSpecRow {
            replace: false,
            ..spec()
        },
    )
    .unwrap();
    note_at(&s, 60, 1);
    debug_fail_next_host_create(true);
    simulate_event(BackendEvent::DeviceLost);
    assert!(s.transport().is_err(), "the rebuild found a device");
    debug_fail_next_host_create(false);
    let mut problems = Vec::new();
    wait_until("the pass to end", || {
        problems.extend(s.idle().unwrap().problems);
        !s.record_state().unwrap().recording
    });
    assert!(
        problems
            .iter()
            .any(|p| p.contains("audio device went away")),
        "{problems:?}"
    );
    note_in_beat(&notes(&s, d.seq.0, d.keys.0), 60, 1);
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.close().unwrap();
}

#[test]
fn saving_while_recording_never_trashes_the_file_being_written() {
    let g = serial(Some(FakeInput::Signals));
    let dir = tempfile::tempdir().unwrap();
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
    let pkg = dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    let rel = s.record_state().unwrap().lanes[0].path.clone().unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.save().unwrap();
    assert!(pkg.join(&rel).is_file(), "the file being written stays");
    s.stop().unwrap();
    s.save().unwrap();
    assert!(pkg.join(&rel).is_file());
    // Undone and saved: the history still names it.
    s.undo().unwrap();
    s.save().unwrap();
    assert!(pkg.join(&rel).is_file());
    s.close().unwrap();
    // Closed: still there, or in the Trash; never deleted.
    let name = Path::new(&rel).file_name().unwrap().to_owned();
    let trashed = std::fs::read_dir(dir.path().join("Trash"))
        .map(|rd| rd.flatten().any(|e| e.file_name() == name))
        .unwrap_or(false);
    assert!(pkg.join(&rel).is_file() || trashed);
}

#[test]
fn closing_an_untitled_recording_moves_it_to_the_trash() {
    let g = serial(Some(FakeInput::Signals));
    let dir = tempfile::tempdir().unwrap();
    let d = doc(8, false, true);
    let s: Arc<Session> = untitled(&g, d.doc.clone());
    s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    // Closing while recording finishes the pass first.
    s.close().unwrap();
    let names: Vec<String> = std::fs::read_dir(dir.path().join("Trash"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().any(|n| n.starts_with("Mic ")), "{names:?}");
}

/// The scratch package holding `rel` (a take of an untitled session).
fn scratch_of(rel: &str) -> std::path::PathBuf {
    let dir = vizdaw_ffi::media::scratch_parent();
    std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join(rel).is_file())
        .unwrap_or_else(|| panic!("no scratch package in {} holds {rel}", dir.display()))
}

/// One take of lane "Mic" in untitled `s`: its package-relative path.
fn one_take(s: &Session, d: &Doc) -> String {
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(s) >= 4800);
    s.stop().unwrap();
    let take = regions(s, d.seq.0, d.mic.0)[0].media.unwrap();
    s.media()
        .unwrap()
        .into_iter()
        .find(|m| m.id == take)
        .unwrap()
        .path
}

/// A file whose name starts with a dot in `Media/Recorded` (placed there
/// directly: `file_safe` no longer makes one, final review M5) still goes
/// to the Trash when an untitled project closes, never unlinked (spec
/// §6.5; plan 5f-3 fix round 1, ruling T3-1).
#[test]
fn closing_an_untitled_project_trashes_a_dot_named_recording() {
    let g = serial(Some(FakeInput::Signals));
    let dir = tempfile::tempdir().unwrap();
    let d = doc(8, false, true);
    let s: Arc<Session> = untitled(&g, d.doc.clone());
    s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
    let rel = one_take(&s, &d);
    let scratch = scratch_of(&rel);
    let dotted = scratch.join("Media/Recorded/.Vox 1971-01-01 000000.caf");
    std::fs::copy(scratch.join(&rel), &dotted).unwrap();
    s.close().unwrap();
    let trash = dir.path().join("Trash");
    assert!(
        trash.join(".Vox 1971-01-01 000000.caf").is_file(),
        "the dot-named take is in the Trash"
    );
    assert!(trash.join(Path::new(&rel).file_name().unwrap()).is_file());
    assert!(!scratch.exists());
}

/// Ruling F-1 (final review; spec §6.5, owner answer 2026-11-03): an
/// untitled project's Save As sends the scratch package's recordings the
/// project does not use to the Trash, never unlinked; the take it uses
/// goes with the project, so its scratch original is not trashed.
#[test]
fn save_as_of_an_untitled_project_trashes_its_unused_recordings() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s: Arc<Session> = untitled(&g, d.doc.clone());
    let rel = one_take(&s, &d);
    let scratch = scratch_of(&rel);
    // A discarded take no undo step holds, and a dot-named one.
    for name in ["Mic 1971-01-01 000000.caf", ".Vox 1971-01-01 000000.caf"] {
        std::fs::copy(
            scratch.join(&rel),
            scratch.join("Media/Recorded").join(name),
        )
        .unwrap();
    }
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    let trash = g.dir.path().join("Trash");
    for name in ["Mic 1971-01-01 000000.caf", ".Vox 1971-01-01 000000.caf"] {
        assert!(trash.join(name).is_file(), "{name} is in the Trash");
    }
    assert!(
        pkg.join(&rel).is_file(),
        "the take the project uses is saved"
    );
    assert!(
        !trash.join(Path::new(&rel).file_name().unwrap()).exists(),
        "and not trashed"
    );
    assert!(!scratch.exists(), "the scratch package is removed");
    s.close().unwrap();
}

/// Stop during a drag: the pass waits for the drag to end, then lands as
/// the one "Record" step.
#[test]
fn a_pass_finished_during_a_drag_lands_when_it_ends() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.begin_edit("Drag".into()).unwrap();
    s.stop().unwrap();
    assert!(!s.record_state().unwrap().recording);
    assert!(
        regions(&s, d.seq.0, d.mic.0).is_empty(),
        "not inside the drag"
    );
    s.end_edit().unwrap();
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1);
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.close().unwrap();
}

/// A device that runs at another rate than the project refuses recording
/// (no resampling: it would play back at the wrong speed).
#[test]
fn a_device_at_another_rate_refuses_recording() {
    let g = serial(Some(FakeInput::Signals));
    vizdaw_ffi::host::set_offline_rate(44_100.0);
    reset_host();
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let r = s.record(d.seq.0, spec());
    vizdaw_ffi::host::set_offline_rate(0.0);
    match r {
        Err(VizError::Model { message }) => assert!(message.contains("44100"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert!(!s.record_state().unwrap().recording);
    assert!(s.snapshot().unwrap().undo_label.is_none());
    s.close().unwrap();
    reset_host();
}

// Pre-flight items (plan 5c pre-flight I1–I4, M5, M11).

fn trash_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Pre-flight I1: a save while Stop finishes the pass (its files closing
/// without the session lock) never sends the take to the Trash, and Save
/// As waits for it.
#[test]
fn a_save_while_the_pass_finishes_keeps_its_file() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    let rel = s.record_state().unwrap().lanes[0].path.clone().unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    set_hold_finish(true);
    let stopper = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || s.stop())
    };
    wait_until("the pass to be finishing", || {
        !s.record_state().unwrap().recording
    });
    s.save().unwrap();
    assert!(pkg.join(&rel).is_file(), "the file being finished stays");
    let other = g.dir.path().join("Q.vizdaw");
    assert!(matches!(
        s.save_as(other.display().to_string()),
        Err(VizError::Busy { .. })
    ));
    set_hold_finish(false);
    stopper.join().unwrap().unwrap();
    assert!(pkg.join(&rel).is_file());
    let m = &s.media().unwrap()[0];
    assert_eq!(m.offline, None, "online after the pass landed");
    s.save().unwrap();
    assert!(pkg.join(&rel).is_file());
    assert!(trash_names(&g.dir.path().join("Trash")).is_empty());
    s.close().unwrap();
}

/// Pre-flight I1: Save As is refused while a finished pass waits for an
/// open edit to end (it would land on paths the new package never got).
#[test]
fn save_as_waits_for_a_pending_pass() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.begin_edit("Drag".into()).unwrap();
    s.stop().unwrap();
    let pkg = g.dir.path().join("P.vizdaw");
    assert!(matches!(
        s.save_as(pkg.display().to_string()),
        Err(VizError::Busy { .. })
    ));
    s.end_edit().unwrap();
    s.save_as(pkg.display().to_string()).unwrap();
    let m = &s.media().unwrap()[0];
    assert_eq!(m.offline, None);
    assert!(Path::new(&s.media_file(m.id).unwrap()).starts_with(&pkg));
    s.close().unwrap();
}

/// Pre-flight I2: closing an untitled project whose recordings cannot go
/// to the Trash (none in test builds) leaves its scratch package.
#[test]
fn an_untitled_close_that_cannot_trash_keeps_the_recordings() {
    let _g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = Session::from_document(d.doc.clone()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    let file = std::path::PathBuf::from(s.media_file(s.media().unwrap()[0].id).unwrap());
    assert!(file.is_file());
    s.close().unwrap();
    let kept = file.is_file();
    // Media/Recorded/<file> in the scratch package.
    let package = file.ancestors().nth(3).unwrap().to_path_buf();
    assert!(
        package
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("Untitled Song "),
        "{package:?}"
    );
    // What the session left was discarded: no launch offers it again.
    let marked = package.join(CLOSED).is_file();
    // A closed session that records after all has takes to lose again:
    // into a package of its own (Task 11 review C1).
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    let rel = s.record_state().unwrap().lanes[0].path.clone().unwrap();
    let second = std::fs::read_dir(package.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| *p != package && p.join(&rel).is_file())
        .expect("a package of its own");
    let open = !second.join(CLOSED).exists();
    s.stop().unwrap();
    s.close().unwrap();
    let again = second.join(CLOSED).is_file() && package.join(CLOSED).is_file();
    let _ = std::fs::remove_dir_all(&package);
    let _ = std::fs::remove_dir_all(&second);
    assert!(kept, "never unlinked");
    assert!(marked, "marked closed");
    assert!(open, "not closed while it records");
    assert!(again, "marked closed again");
}

/// The owner files in `package`.
fn owners(package: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(package)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(OWNER_PREFIX))
        .collect();
    v.sort();
    v
}

/// Makes `package` look as the next launch sees it, with this VizDAW
/// dead: its owner file names a pid that has exited.
fn as_dead(package: &Path) {
    let mut c = common::quick_exit().spawn().unwrap();
    c.wait().unwrap();
    let mine = owners(package);
    assert_eq!(mine.len(), 1, "{mine:?}");
    std::fs::rename(
        package.join(&mine[0]),
        package.join(format!("{OWNER_PREFIX}{}-1@{}", c.id(), this_machine())),
    )
    .unwrap();
}

/// Runs the rescue on `package` as the next launch would, with this VizDAW
/// dead.
fn rescue_as_dead(package: &Path, parent: &Path, into: &Path) {
    as_dead(package);
    assert!(rescue_untitled(parent, into).is_some());
}

/// A take the session kept and told the user so (its track was removed
/// while it recorded) is no discarded one: a close that cannot trash it
/// leaves the package unmarked, and the next launch moves it to safety
/// (preflight F7). The same package marked is left alone.
#[test]
fn an_untitled_close_that_kept_a_take_leaves_it_to_the_next_launch() {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let g = serial(Some(FakeInput::Signals));
    let scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    let s = Session::from_document(d.doc.clone()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    let rel = s.record_state().unwrap().lanes[0].path.clone().unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::Remove {
                seq: d.seq.0,
                lane: d.mic.0,
            },
        },
        None,
    )
    .unwrap();
    s.stop().unwrap();
    let package = scratch_of(&rel);
    s.close().unwrap();
    assert!(package.join(&rel).is_file(), "never unlinked");
    assert!(!package.join(CLOSED).exists(), "kept, so not closed");
    // The next launch, with this VizDAW dead.
    as_dead(&package);
    let dead = package;
    let into = g.dir.path().join("into");
    std::fs::write(dead.join(CLOSED), b"").unwrap();
    assert_eq!(rescue_untitled(&scratch.0, &into), None);
    std::fs::remove_file(dead.join(CLOSED)).unwrap();
    assert!(rescue_untitled(&scratch.0, &into).is_some());
    let name = Path::new(&rel).file_name().unwrap();
    assert!(into.join("Untitled").join(name).is_file());
}

/// An untitled project's Save As that cannot trash a take the project did
/// not carry says so and leaves the scratch package unmarked: the take is
/// nowhere else, so the next launch moves it to safety.
#[test]
fn a_take_save_as_left_behind_is_not_hidden() {
    let g = serial(Some(FakeInput::Signals));
    let scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    let s = Session::from_document(d.doc.clone()).unwrap();
    let rel = one_take(&s, &d);
    let package = scratch_of(&rel);
    let name = "Mic 1971-01-01 000000.caf";
    let unused = package.join("Media/Recorded").join(name);
    std::fs::copy(package.join(&rel), &unused).unwrap();
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    let problems = s.idle().unwrap().problems;
    assert!(
        problems
            .iter()
            .any(|p| p.contains(&package.display().to_string())),
        "{problems:?}"
    );
    assert!(pkg.join(&rel).is_file());
    assert!(unused.is_file(), "never unlinked");
    assert!(!package.join(CLOSED).exists(), "not hidden");
    s.close().unwrap();
    let into = g.dir.path().join("into");
    rescue_as_dead(&package, &scratch.0, &into);
    assert!(into.join("Untitled").join(name).is_file());
}

/// Only an edit copy was left: every take is in the saved project, so the
/// next launch must not offer their scratch originals as lost.
#[test]
fn a_save_as_that_left_only_an_edit_copy_marks_the_package() {
    let g = serial(Some(FakeInput::Signals));
    let _scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    let s = Session::from_document(d.doc.clone()).unwrap();
    let rel = one_take(&s, &d);
    let package = scratch_of(&rel);
    let edit = package.join("Media/Edits/x.caf");
    std::fs::create_dir_all(edit.parent().unwrap()).unwrap();
    std::fs::write(&edit, b"edit").unwrap();
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    assert!(edit.is_file());
    assert!(pkg.join(&rel).is_file());
    assert!(package.join(CLOSED).is_file());
    assert!(!pkg.join(CLOSED).exists(), "not the project's own package");
    s.close().unwrap();
}

/// Task 1 review, Minor 3: everything was saved, but the scratch package
/// could not be removed.
#[cfg(unix)]
#[test]
fn a_scratch_package_that_stays_after_a_clean_save_as_is_marked() {
    use std::os::unix::fs::PermissionsExt;
    let g = serial(Some(FakeInput::Signals));
    let _scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let rel = one_take(&s, &d);
    let package = scratch_of(&rel);
    let shut = package.join("Other");
    std::fs::create_dir(&shut).unwrap();
    std::fs::write(shut.join("x"), b"x").unwrap();
    let mode = |m| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    if std::fs::write(shut.join("probe"), b"").is_ok() {
        eprintln!("skipped: permissions do not bind this user");
        return;
    }
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    mode(0o755);
    assert!(pkg.join(&rel).is_file());
    assert!(shut.join("x").is_file(), "the removal was refused");
    assert!(package.join(CLOSED).is_file());
    s.close().unwrap();
}

/// A take the project names that Save As could not carry (here its name is
/// a broken link) keeps the scratch package, unmarked, and is told.
#[cfg(unix)]
#[test]
fn a_take_save_as_could_not_read_keeps_the_scratch_package() {
    let g = serial(Some(FakeInput::Signals));
    let _scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let rel = one_take(&s, &d);
    let package = scratch_of(&rel);
    let away = package.join("away.caf");
    std::fs::rename(package.join(&rel), &away).unwrap();
    std::os::unix::fs::symlink("nowhere", package.join(&rel)).unwrap();
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    assert!(!pkg.join(&rel).exists());
    assert!(away.is_file(), "the scratch package stays");
    assert!(!package.join(CLOSED).exists());
    let problems = s.idle().unwrap().problems;
    assert!(
        problems
            .iter()
            .any(|p| p.contains(&package.display().to_string())),
        "{problems:?}"
    );
    s.close().unwrap();
}

/// Save As to another disk: while the copy, its length or a sync reports an
/// error the save fails and the scratch package is whole; the same Save As
/// works once the disk does. Also where the takes are hard links.
#[test]
fn a_save_as_removes_nothing_before_the_takes_are_on_disk() {
    use DiskFault::{Copy, FileSync, FolderSync, Link, OuterSync, Short};
    let g = serial(Some(FakeInput::Signals));
    let _scratch = Scratch::new(&g);
    for (n, (faults, then)) in [
        (vec![Link, Copy], vec![Link]),
        (vec![Link, Short], vec![Link]),
        (vec![Link, FileSync], vec![Link]),
        (vec![Link, FolderSync], vec![Link]),
        (vec![Link, OuterSync], vec![Link]),
        (vec![FileSync], vec![]),
        (vec![FolderSync], vec![]),
    ]
    .into_iter()
    .enumerate()
    {
        set_disk_faults(&[]);
        let d = doc(8, false, true);
        let s = untitled(&g, d.doc.clone());
        let rel = one_take(&s, &d);
        let package = scratch_of(&rel);
        let bytes = std::fs::read(package.join(&rel)).unwrap();
        // In a folder Save As makes.
        let pkg = g.dir.path().join(format!("new {n}/P.vizdaw"));
        set_disk_faults(&faults);
        // Again: what a try left must not pass for saved. With no folder
        // synced, each try gets one step further: the package, its media
        // folder, the take, and the take found there.
        for _ in 0..4 {
            let r = s.save_as(pkg.display().to_string());
            assert!(matches!(r, Err(VizError::Io { .. })), "{faults:?}: {r:?}");
            assert_eq!(std::fs::read(package.join(&rel)).unwrap(), bytes);
            assert!(!package.join(CLOSED).exists());
            assert!(!pkg.join("project.json").exists(), "{faults:?}");
            assert_eq!(s.path().unwrap(), None);
        }
        if faults.contains(&FolderSync) {
            // The take is there by now: it is synced all the same.
            assert!(pkg.join(&rel).is_file());
            set_disk_faults(&[FileSync]);
            assert!(s.save_as(pkg.display().to_string()).is_err());
            assert!(package.join(&rel).is_file());
        }
        set_disk_faults(&then);
        s.save_as(pkg.display().to_string()).unwrap();
        assert_eq!(std::fs::read(pkg.join(&rel)).unwrap(), bytes);
        assert_eq!(trash_names(&pkg.join("Media/Recorded")).len(), 1);
        assert!(!package.exists());
        s.close().unwrap();
    }
    set_disk_faults(&[]);
    assert!(trash_names(&g.dir.path().join("Trash")).is_empty());
}

/// A mode a test gave a file or folder, 0o755 again at the end.
#[cfg(unix)]
struct Mode(std::path::PathBuf);

#[cfg(unix)]
impl Mode {
    /// `None`, with a message, when modes do not bind this user.
    fn set(path: &Path, mode: u32) -> Option<Mode> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        let m = Mode(path.to_path_buf());
        if std::fs::File::open(path).is_ok() {
            eprintln!("skipped: file modes do not bind this user (root)");
            return None;
        }
        Some(m)
    }
}

#[cfg(unix)]
impl Drop for Mode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// An older package at `pkg` whose `rel` holds other audio: its files.
fn older_package(pkg: &Path, rel: &str) -> Vec<(std::path::PathBuf, &'static [u8])> {
    let files: Vec<(_, &[u8])> = vec![
        (pkg.join("project.json"), b"old project"),
        (pkg.join(rel), b"old audio"),
    ];
    for (f, bytes) in &files {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, bytes).unwrap();
    }
    files
}

/// Fix round 2: a folder that takes files but cannot be read (a drop box)
/// cannot be synced either, which is no reason to refuse a Save As: a new
/// package, one in a folder made for it, and one over an older package.
#[cfg(unix)]
#[test]
fn a_save_as_into_a_folder_it_cannot_read_works() {
    let g = serial(Some(FakeInput::Signals));
    let _scratch = Scratch::new(&g);
    for (name, older) in [
        ("P.vizdaw", false),
        ("made/P.vizdaw", false),
        ("P.vizdaw", true),
    ] {
        let d = doc(8, false, true);
        let s = untitled(&g, d.doc.clone());
        let rel = one_take(&s, &d);
        let bytes = std::fs::read(scratch_of(&rel).join(&rel)).unwrap();
        let dir = g.dir.path().join("box");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let pkg = dir.join(name);
        if older {
            older_package(&pkg, &rel);
        }
        let Some(shut) = Mode::set(&dir, 0o333) else {
            return;
        };
        let r = s.save_as(pkg.display().to_string());
        drop(shut);
        r.unwrap_or_else(|e| panic!("{name}, older {older}: {e:?}"));
        assert_eq!(std::fs::read(pkg.join(&rel)).unwrap(), bytes);
        assert!(std::fs::read(pkg.join("project.json")).unwrap().len() > 100);
        s.close().unwrap();
    }
}

/// A Save As over an older package that is going to fail, on the sync of
/// the folder the package is in or on a folder of the package that cannot
/// be read, fails before it replaces anything, and says where.
#[test]
fn a_save_as_that_cannot_sync_leaves_the_older_package_as_it_was() {
    let g = serial(Some(FakeInput::Signals));
    let _scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let rel = one_take(&s, &d);
    let pkg = g.dir.path().join("P.vizdaw");
    let old = older_package(&pkg, &rel);
    let refused = |folder: &Path| {
        let r = s.save_as(pkg.display().to_string());
        let Err(VizError::Io { message }) = r else {
            panic!("{folder:?}: {r:?}");
        };
        assert!(
            message.contains(&format!("sync the folder {} (", folder.display())),
            "{message}"
        );
    };
    let whole = || {
        for (f, bytes) in &old {
            assert_eq!(&std::fs::read(f).unwrap(), bytes, "{f:?}");
        }
        assert_eq!(trash_names(&pkg).len(), 2);
        assert_eq!(trash_names(&pkg.join("Media/Recorded")).len(), 1);
        assert!(scratch_of(&rel).join(&rel).is_file());
    };
    set_disk_faults(&[DiskFault::OuterSync]);
    refused(g.dir.path());
    set_disk_faults(&[]);
    whole();
    #[cfg(unix)]
    for folder in [pkg.clone(), pkg.join("Media"), pkg.join("Media/Recorded")] {
        let Some(shut) = Mode::set(&folder, 0o333) else {
            return;
        };
        refused(&folder);
        drop(shut);
        whole();
    }
    s.save_as(pkg.display().to_string()).unwrap();
    s.close().unwrap();
}

/// A media file that cannot be read is linked as before: the link is the
/// original's own data. A copy of it stays an error, which names it.
#[cfg(unix)]
#[test]
fn a_take_that_cannot_be_read_is_linked_and_not_copied() {
    let g = serial(Some(FakeInput::Signals));
    let _scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let rel = one_take(&s, &d);
    let take = scratch_of(&rel).join(&rel);
    let bytes = std::fs::read(&take).unwrap();
    let pkg = g.dir.path().join("P.vizdaw");
    let Some(shut) = Mode::set(&take, 0o000) else {
        return;
    };
    set_disk_faults(&[DiskFault::Link]);
    match s.save_as(pkg.display().to_string()) {
        Err(VizError::Io { message }) => {
            assert!(message.contains(&take.display().to_string()), "{message}");
        }
        r => panic!("{r:?}"),
    }
    assert!(take.is_file());
    assert!(!pkg.join("project.json").exists());
    set_disk_faults(&[]);
    s.save_as(pkg.display().to_string()).unwrap();
    drop(shut);
    // The scratch name is gone: the mode is given back by the new one.
    drop(Mode(pkg.join(&rel)));
    assert_eq!(std::fs::read(pkg.join(&rel)).unwrap(), bytes);
    s.close().unwrap();
}

/// Preflight F1: a VizDAW that got a dead VizDAW's pid never uses its
/// packages, nor the marks in them, whatever its session numbers are: a
/// session's package is always one it made itself.
#[test]
fn a_reused_pid_never_meets_an_old_package() {
    let g = serial(Some(FakeInput::Signals));
    let scratch = Scratch::new(&g);
    let pid = std::process::id();
    // This pid's, with another process's start value, and closed.
    let old: Vec<_> = (1..=40u32)
        .map(|n| scratch.0.join(format!("Untitled Song {n}")))
        .collect();
    for (n, p) in old.iter().enumerate() {
        std::fs::create_dir_all(p.join("Media/Recorded")).unwrap();
        std::fs::write(p.join("Media/Recorded/lost.caf"), b"lost").unwrap();
        std::fs::write(
            p.join(format!(
                "{OWNER_PREFIX}{pid}-18c0ffee{n}@{}",
                this_machine()
            )),
            b"",
        )
        .unwrap();
        std::fs::write(p.join(CLOSED), b"").unwrap();
    }
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let rel = one_take(&s, &d);
    let package = scratch_of(&rel);
    assert_eq!(package, scratch.0.join("Untitled Song 41"));
    let mine = owners(&package);
    assert_eq!(mine.len(), 1);
    assert!(
        mine[0].starts_with(&format!("{OWNER_PREFIX}{pid}-")),
        "the rescue reads the pid: {mine:?}"
    );
    assert!(!package.join(CLOSED).exists());
    s.close().unwrap();
    assert!(!package.exists(), "its own package goes");
    for p in &old {
        assert!(p.join("Media/Recorded/lost.caf").is_file(), "{p:?}");
        assert!(p.join(CLOSED).is_file());
    }
}

/// The owner's answer (2026-12-04): an untitled song records into
/// "Untitled Song <n>" of the scratch folder (the music folder's `VizDAW`
/// in the app), the lowest free number, made when a take needs it and
/// never one that is there already, whatever is in it.
#[test]
fn untitled_songs_record_into_numbered_folders_of_their_own() {
    let g = serial(Some(FakeInput::Signals));
    let scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    // Opened and closed with nothing written: no folder.
    let s = untitled(&g, d.doc.clone());
    s.close().unwrap();
    assert!(!scratch.0.exists() || names(&scratch.0).is_empty());
    let a = untitled(&g, d.doc.clone());
    let first = take_package(&a, &d);
    assert_eq!(first, scratch.0.join("Untitled Song 1"));
    // The user's, empty.
    std::fs::create_dir(scratch.0.join("Untitled Song 2")).unwrap();
    let b = untitled(&g, d.doc.clone());
    let second = take_package(&b, &d);
    assert_eq!(second, scratch.0.join("Untitled Song 3"));
    assert!(names(&scratch.0.join("Untitled Song 2")).is_empty());
    // A second take goes into the same folder.
    assert_eq!(take_package(&b, &d), second);
    a.close().unwrap();
    b.close().unwrap();
    assert_eq!(names(&scratch.0), ["Untitled Song 2"]);
}

/// Don't Save and Save As leave no empty "Untitled Song <n>" behind; a
/// folder holding a file of the user's stays, with that file, marked
/// closed.
#[test]
fn a_closed_untitled_song_leaves_no_empty_folder() {
    let g = serial(Some(FakeInput::Signals));
    let scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    for (save_as, extra) in [(false, false), (true, false), (false, true), (true, true)] {
        let s = untitled(&g, d.doc.clone());
        let rel = one_take(&s, &d);
        let package = scratch_of(&rel);
        if extra {
            std::fs::write(package.join("notes.txt"), b"mine").unwrap();
        }
        let saved = g.dir.path().join(format!("P {save_as} {extra}.vizdaw"));
        if save_as {
            s.save_as(saved.display().to_string()).unwrap();
            assert!(saved.join(&rel).is_file());
        }
        s.close().unwrap();
        let case = format!("save as {save_as}, extra {extra}");
        if extra {
            assert_eq!(std::fs::read(package.join("notes.txt")).unwrap(), b"mine");
            assert!(package.join(CLOSED).is_file(), "{case}");
            // Untouched: the take is in the Trash, or a copy of the saved
            // project's.
            assert_eq!(package.join(&rel).exists(), save_as, "{case}");
            std::fs::remove_dir_all(&package).unwrap();
        } else {
            assert!(!package.exists(), "{case}");
        }
        assert_eq!(names(&scratch.0), Vec::<String>::new(), "{case}");
    }
}

/// Task 11 review C1: a song done with its "Untitled Song <n>" (Save As,
/// or a close without saving) forgets it. The number may go to another
/// song meanwhile; a later Save As, close or recording of the first song
/// never touches that song's folder, takes or owner file.
#[test]
fn a_song_done_with_its_folder_never_touches_the_next_one_of_that_number() {
    let g = serial(Some(FakeInput::Signals));
    let scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    for save_as in [true, false] {
        let first = scratch.0.join("Untitled Song 1");
        let a = untitled(&g, d.doc.clone());
        assert_eq!(take_package(&a, &d), first);
        if save_as {
            a.save_as(g.dir.path().join("A1.vizdaw").display().to_string())
                .unwrap();
        } else {
            a.close().unwrap();
        }
        assert!(!first.exists());
        // Another song gets the number.
        let b = untitled(&g, d.doc.clone());
        assert_eq!(take_package(&b, &d), first);
        let before = tree(&first);
        let owner = owners(&first);
        if save_as {
            a.save_as(g.dir.path().join("A2.vizdaw").display().to_string())
                .unwrap();
        } else {
            // A closed song records again: into a folder of its own.
            assert_eq!(take_package(&a, &d), scratch.0.join("Untitled Song 2"));
            a.close().unwrap();
        }
        let case = format!("save as {save_as}");
        assert_eq!(tree(&first), before, "{case}");
        assert_eq!(owners(&first), owner, "{case}");
        assert!(!first.join(CLOSED).exists(), "{case}");
        b.close().unwrap();
        a.close().unwrap();
        assert!(!first.exists(), "{case}");
    }
}

/// Task 11 review C1, defence in depth: a close or a Save As cleans up its
/// untitled folder only while that folder's one owner file is this
/// VizDAW's. Here another VizDAW's owner file stands in it: nothing in it
/// is trashed, removed or marked.
#[test]
fn a_cleanup_leaves_a_folder_another_vizdaw_owns() {
    let g = serial(Some(FakeInput::Signals));
    let _scratch = Scratch::new(&g);
    let d = doc(8, false, true);
    let mut other = common::sleeper(30).spawn().unwrap();
    for save_as in [false, true] {
        let a = untitled(&g, d.doc.clone());
        let package = take_package(&a, &d);
        let mine = owners(&package);
        std::fs::rename(
            package.join(&mine[0]),
            package.join(format!("{OWNER_PREFIX}{}-1", other.id())),
        )
        .unwrap();
        let before = tree(&package);
        if save_as {
            a.save_as(g.dir.path().join("A.vizdaw").display().to_string())
                .unwrap();
        }
        a.close().unwrap();
        assert_eq!(tree(&package), before, "save as {save_as}");
        assert!(!package.join(CLOSED).exists());
        std::fs::remove_dir_all(&package).unwrap();
    }
    other.kill().unwrap();
    other.wait().unwrap();
}

/// Final review C2: the user deletes a live untitled folder, and another
/// song makes the same number again (same name, same owner file: one
/// VizDAW). The first song's next recording, its close without saving and
/// its Save As never touch the other song's folder: a song uses and cleans
/// up only the very folder it made.
#[test]
fn a_deleted_folder_whose_number_another_song_took_is_left_alone() {
    let g = serial(Some(FakeInput::Signals));
    let scratch = Scratch::new(&g);
    deleted_folder_reused(&g, &scratch);
}

/// The same where the new folder gets the deleted one's device and inode
/// back, as on ext4 (final re-review): the folders are told apart by the
/// owner file each song made, not by the inode.
#[test]
fn a_reused_number_is_told_apart_where_the_inode_comes_back() {
    struct Reused;
    impl Drop for Reused {
        fn drop(&mut self) {
            vizdaw_ffi::media::set_inode_reused(false);
        }
    }
    let g = serial(Some(FakeInput::Signals));
    let scratch = Scratch::new(&g);
    vizdaw_ffi::media::set_inode_reused(true);
    let _reused = Reused;
    deleted_folder_reused(&g, &scratch);
}

/// Song A's "Untitled Song 1" is deleted and song B makes it again; A's
/// recording, close without saving and Save As leave B's folder alone.
fn deleted_folder_reused(g: &Serial, scratch: &Scratch) {
    let d = doc(8, false, true);
    for step in ["record", "close", "save as"] {
        let first = scratch.0.join("Untitled Song 1");
        let a = untitled(g, d.doc.clone());
        assert_eq!(take_package(&a, &d), first);
        // `remove_dir_all` fails while a writer adds files to the folder:
        // the user's delete comes once the overview is written.
        overviews_settle(&a);
        std::fs::remove_dir_all(&first).unwrap();
        let b = untitled(g, d.doc.clone());
        assert_eq!(take_package(&b, &d), first);
        let (before, owner) = (tree(&first), owners(&first));
        match step {
            "record" => assert_eq!(take_package(&a, &d), scratch.0.join("Untitled Song 2")),
            "close" => a.close().unwrap(),
            _ => {
                let saved = g.dir.path().join(format!("{step}.vizdaw"));
                a.save_as(saved.display().to_string()).unwrap();
            }
        }
        assert_eq!(tree(&first), before, "{step}");
        assert_eq!(owners(&first), owner, "{step}");
        assert!(!first.join(CLOSED).exists(), "{step}");
        a.close().unwrap();
        assert_eq!(tree(&first), before, "{step}");
        b.close().unwrap();
        assert_eq!(names(&scratch.0), Vec::<String>::new(), "{step}");
    }
}

/// Runs `idle` until the overview worker has been idle across two ticks.
fn overviews_settle(s: &Session) {
    let until = Instant::now() + common::wait_limit();
    loop {
        s.idle().unwrap();
        if s.debug_overviews_idle() {
            s.idle().unwrap();
            if s.debug_overviews_idle() {
                return;
            }
        }
        assert!(Instant::now() < until, "the overview worker never settled");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Every file under `dir` with its bytes, but the overview cache, which
/// the song's own overview worker fills when it gets to it.
fn tree(dir: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name() == ".overviews" {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            out.extend(tree(&e.path()));
        } else {
            out.insert(e.path(), std::fs::read(e.path()).unwrap());
        }
    }
    out
}

/// The package of a new take of lane "Mic" in untitled `s` (two sessions'
/// takes may have the same name).
fn take_package(s: &Session, d: &Doc) -> std::path::PathBuf {
    let rel = one_take(s, d);
    let m = s
        .media()
        .unwrap()
        .into_iter()
        .find(|m| m.path == rel)
        .unwrap();
    let file = std::path::PathBuf::from(s.media_file(m.id).unwrap());
    file.ancestors().nth(3).unwrap().to_path_buf()
}

/// The names directly in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn a_take_whose_lane_was_removed_is_kept_and_reported() {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    let rel = s.record_state().unwrap().lanes[0].path.clone().unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::Remove {
                seq: d.seq.0,
                lane: d.mic.0,
            },
        },
        None,
    )
    .unwrap();
    s.stop().unwrap();
    let problems = s.idle().unwrap().problems;
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("Mic: ") && p.contains("its track was removed")),
        "{problems:?}"
    );
    s.save().unwrap();
    assert!(pkg.join(&rel).is_file(), "kept for the recovery offer");
    s.close().unwrap();
    assert!(pkg.join(&rel).is_file());
    assert!(trash_names(&g.dir.path().join("Trash")).is_empty());
}

/// Pre-flight I4: input the ring could not hold is silence, the step says
/// "Record (with gaps)" and the user is told.
#[test]
fn lost_input_is_silence_and_the_step_says_with_gaps() {
    let g = serial(Some(FakeInput::Signals));
    // A one-frame ring (room for 61 frames with its headers): the offline
    // driver renders at least 2 ms (96 frames) a block, so blocks are
    // lost.
    set_ring_frames(Some(1));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("a second", || frames(&s) >= 48_000);
    let st = s.record_state().unwrap();
    assert!(st.overflows > 0, "{st:?}");
    // Pre-flight M11: the transport says so while it records.
    wait_until("the record-overflow fault", || {
        s.idle().unwrap();
        s.transport()
            .unwrap()
            .faults
            .iter()
            .any(|f| f == "record-overflow")
    });
    let run = frames(&s);
    s.stop().unwrap();
    set_ring_frames(None);
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Record (with gaps)")
    );
    let m = &s.media().unwrap()[0];
    // Padded to the run: as long as what played.
    assert!(m.frames >= run, "{} < {run}", m.frames);
    let (_, data) = read(&s.media_file(m.id).unwrap());
    // Lost blocks are silence (the writer pads them at the end).
    let zeros = data.iter().filter(|x| **x == 0.0).count();
    assert!(zeros * 100 >= data.len() * 99, "{zeros} of {}", data.len());
    let problems = s.idle().unwrap().problems;
    assert!(
        problems.iter().any(|p| p.starts_with("Recording: ")
            && p.ends_with("s of input could not be written in time and is silence.")),
        "{problems:?}"
    );
    s.close().unwrap();
}

/// Pre-flight M5: another window playing ends the pass, and says so.
#[test]
fn another_window_playing_ends_the_pass_and_says_so() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let other = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    other.play(d.seq.0).unwrap();
    let mut problems = Vec::new();
    wait_until("the pass to end", || {
        problems.extend(s.idle().unwrap().problems);
        !s.record_state().unwrap().recording
    });
    assert!(
        problems
            .iter()
            .any(|p| p.contains("another window started playing")),
        "{problems:?}"
    );
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1, "kept");
    other.stop().unwrap();
    other.close().unwrap();
    s.close().unwrap();
}

/// Pre-flight M11: the streamer's underruns and late starts while
/// recording are in the record state.
#[test]
fn stream_misses_while_recording_are_counted() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let mut b = Builder::from_doc(d.doc.clone());
    let media = b.media("Media/click.caf", 480_000, 1).unwrap();
    b.region(
        d.seq,
        d.src,
        0,
        media,
        0,
        480_000,
        0.0,
        Fade::default(),
        Fade::default(),
    )
    .unwrap();
    let s = untitled(&g, b.finish());
    // The file goes where the document names it, in the package.
    s.debug_make_scratch().unwrap();
    click(Path::new(&s.media_file(media.0).unwrap()), 480_000, 12_000);
    s.recheck_media().unwrap();
    let st = s.record_state().unwrap();
    assert_eq!((st.underruns, st.late_starts), (0, 0));
    vizdaw_ffi::host::stall_disk(true);
    let r = s.record(d.seq.0, spec());
    let mut st = s.record_state().unwrap();
    if r.is_ok() {
        wait_until("a stream miss", || {
            st = s.record_state().unwrap();
            st.underruns + st.late_starts > 0
        });
    }
    vizdaw_ffi::host::stall_disk(false);
    r.unwrap();
    assert!(st.underruns + st.late_starts > 0, "{st:?}");
    s.stop().unwrap();
    s.close().unwrap();
    reset_host();
}

/// Pre-flight I3: a kept take (its lane was removed) of an untitled
/// project goes with it into the package Save As makes.
#[test]
fn a_kept_take_follows_save_as() {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    let rel = s.record_state().unwrap().lanes[0].path.clone().unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::Remove {
                seq: d.seq.0,
                lane: d.mic.0,
            },
        },
        None,
    )
    .unwrap();
    s.stop().unwrap();
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    assert!(pkg.join(&rel).is_file(), "copied with the project");
    s.close().unwrap();
    assert!(pkg.join(&rel).is_file());
}

// Task 9 review fix round 1.

fn format_44k() -> vizdaw_ffi::ProjectFormatRow {
    vizdaw_ffi::ProjectFormatRow {
        sample_rate: 44_100,
        depth: vizdaw_ffi::BitDepthRow::Int24,
    }
}

/// Review I-1: the project format does not change under a recording (the
/// take would be planned at the new rate), while it finishes, or while
/// its pass waits for an edit to end.
#[test]
fn the_format_does_not_change_while_recording() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let busy = |r: Result<u64, VizError>| matches!(r, Err(VizError::Busy { .. }));
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    assert!(busy(s.set_project_format(format_44k())), "recording");
    // Finishing (held, on another thread).
    set_hold_finish(true);
    let stopper = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || s.stop())
    };
    wait_until("the pass to be finishing", || {
        !s.record_state().unwrap().recording
    });
    assert!(busy(s.set_project_format(format_44k())), "finishing");
    set_hold_finish(false);
    stopper.join().unwrap().unwrap();
    // Pending behind a drag.
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.begin_edit("Drag".into()).unwrap();
    s.stop().unwrap();
    assert!(busy(s.set_project_format(format_44k())), "pending");
    s.end_edit().unwrap();
    assert_eq!(s.project_info().unwrap().format.sample_rate, 48_000);
    s.close().unwrap();
}

/// Review I-1, the other way: no recording starts while a Format job has
/// not been applied.
#[test]
fn no_recording_starts_while_the_format_changes() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.debug_hold_jobs(true).unwrap();
    let job = s.set_project_format(format_44k()).unwrap();
    let r = s.record(d.seq.0, spec());
    s.debug_hold_jobs(false).unwrap();
    match r {
        Err(VizError::Busy { message }) => assert!(message.contains("format"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert!(!s.record_state().unwrap().recording);
    wait_until("the format job", || {
        s.idle().unwrap();
        s.job(job).unwrap().state == vizdaw_ffi::JobStateRow::Done
    });
    s.close().unwrap();
}

// ---- A job that ends while the song records ----

/// Longer than any wait here: on a slow disk a job can take longer than the
/// 16 s of eight bars, and the recording ends with the song.
const BARS: i64 = 200;

/// Bounces the first bar into the song.
fn bounce_request(seq: u64) -> vizdaw_ffi::bounce::BounceRequestRow {
    use vizdaw_ffi::bounce::{BounceRangeRow, BounceRequestRow, BounceSourceRow, ContainerRow};
    BounceRequestRow {
        seq,
        source: BounceSourceRow::Mix,
        range: BounceRangeRow::Ticks {
            start: 0,
            end: 4 * Q,
        },
        container: ContainerRow::Wav,
        depth: vizdaw_ffi::BitDepthRow::Int24,
        rate: 48_000,
        dither: false,
        path: None,
        add_to_project: true,
        replace: false,
        loudness: None,
    }
}

/// A bounce into the song that ends while the song records: its job and its
/// state then. The song still records.
fn bounce_meanwhile(s: &Session, seq: u64) -> (u64, vizdaw_ffi::JobStateRow) {
    s.debug_hold_jobs(true).unwrap();
    let job = s.bounce(bounce_request(seq)).unwrap();
    s.record(seq, spec()).unwrap();
    s.debug_hold_jobs(false).unwrap();
    wait_until("the files", || s.debug_jobs_settled());
    idle_on(s);
    (job, s.job(job).unwrap().state)
}

fn lands(s: &Session, job: u64) {
    wait_until("the bounce to land", || {
        s.idle().unwrap();
        s.job(job).unwrap().state != vizdaw_ffi::JobStateRow::Running
    });
    let row = s.job(job).unwrap();
    assert_eq!(row.state, vizdaw_ffi::JobStateRow::Done, "{row:?}");
}

fn lane_names(s: &Session, seq: u64) -> Vec<String> {
    let lanes = s.lanes(seq).unwrap();
    lanes.into_iter().map(|l| l.name).collect()
}

/// The bounce is a step of its own, after the take: no Undo takes both.
#[test]
fn undoing_a_take_leaves_a_bounce_that_ended_meanwhile() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(BARS, false, true);
    let s = untitled(&g, d.doc.clone());
    let takes = || regions(&s, d.seq.0, d.mic.0).len();
    let label = || s.snapshot().unwrap().undo_label;
    let old = lane_names(&s, d.seq.0);
    let with: Vec<String> = old.iter().cloned().chain(["Mix".into()]).collect();
    // Undo right after Stop.
    let (job, then) = bounce_meanwhile(&s, d.seq.0);
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    assert_eq!((label().as_deref(), takes()), (Some("Record"), 1));
    s.undo().unwrap();
    assert_eq!(takes(), 0);
    lands(&s, job);
    assert_eq!(lane_names(&s, d.seq.0), with, "the bounce is there");
    assert_eq!(then, vizdaw_ffi::JobStateRow::Running, "while it recorded");
    s.undo().unwrap();
    assert_eq!(lane_names(&s, d.seq.0), old);
    // Undo once it has landed.
    let (job, _) = bounce_meanwhile(&s, d.seq.0);
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    lands(&s, job);
    assert_eq!(label().as_deref(), Some("Bounce"));
    s.undo().unwrap();
    assert_eq!((lane_names(&s, d.seq.0), takes()), (old, 1));
    assert_eq!(label().as_deref(), Some("Record"));
    s.undo().unwrap();
    assert_eq!(takes(), 0);
    s.close().unwrap();
}

/// However the recording ends, the bounce lands.
#[test]
fn a_bounce_lands_when_the_recording_fails_or_finds_nothing() {
    for how in [
        "nothing",
        "the engine's stop fails",
        "full",
        "gone",
        "an edit",
    ] {
        let g = serial(Some(FakeInput::Signals));
        let d = doc(BARS, how == "nothing", how != "nothing");
        let s = untitled(&g, d.doc.clone());
        let (job, then) = bounce_meanwhile(&s, d.seq.0);
        assert_eq!(then, vizdaw_ffi::JobStateRow::Running, "{how}");
        if how != "nothing" {
            wait_until("audio", || frames(&s) >= 4800);
        }
        match how {
            "nothing" => s.stop().unwrap(),
            "the engine's stop fails" => {
                vizdaw_ffi::host::inject_stop_recording_fault(true);
                s.stop().unwrap();
                vizdaw_ffi::host::inject_stop_recording_fault(false);
            }
            "full" => set_free_bytes(Some(50 << 20)),
            "gone" => reset_host(),
            // The take waits for the drag, and the bounce for both.
            _ => {
                s.begin_edit("Drag".into()).unwrap();
                s.stop().unwrap();
                s.idle().unwrap();
                assert_eq!(s.job(job).unwrap().state, vizdaw_ffi::JobStateRow::Running);
                s.end_edit().unwrap();
            }
        }
        lands(&s, job);
        assert!(!s.record_state().unwrap().recording, "{how}");
        assert_eq!(lane_names(&s, d.seq.0).last().unwrap(), "Mix", "{how}");
        set_free_bytes(None);
        s.close().unwrap();
    }
}

/// Until it lands it is a job that still runs: Save As waits for it, a
/// cancel or closing leaves nothing of it.
#[test]
fn a_bounce_that_waits_for_the_recording_is_a_running_job() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(BARS, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    let mixes = || {
        let Ok(list) = std::fs::read_dir(pkg.join("Media")) else {
            return 0;
        };
        list.flatten().filter(|e| e.path().is_file()).count()
    };
    let (job, _) = bounce_meanwhile(&s, d.seq.0);
    assert_eq!(mixes(), 1);
    s.cancel_job(job).unwrap();
    s.idle().unwrap();
    let row = s.job(job).unwrap();
    assert_eq!(row.state, vizdaw_ffi::JobStateRow::Cancelled);
    assert_eq!(mixes(), 0);
    assert!(s.record_state().unwrap().recording);
    s.stop().unwrap();
    s.idle().unwrap();
    assert_eq!(lane_names(&s, d.seq.0).last().unwrap(), "Src");
    // Save As, right after Stop and before anything else ran.
    let (job, _) = bounce_meanwhile(&s, d.seq.0);
    let other = g.dir.path().join("Q.vizdaw").display().to_string();
    let busy = |r: Result<(), VizError>| assert!(matches!(r, Err(VizError::Busy { .. })), "{r:?}");
    busy(s.save_as(other.clone()));
    s.stop().unwrap();
    s.save_as(other).unwrap();
    assert_eq!(s.job(job).unwrap().state, vizdaw_ffi::JobStateRow::Done);
    assert_eq!(lane_names(&s, d.seq.0).last().unwrap(), "Mix");
    s.close().unwrap();
    // Closing.
    let s = Session::open(pkg.display().to_string()).unwrap();
    s.debug_set_trash_dir(Some(g.dir.path().join("Trash").display().to_string()));
    let saved = std::fs::read(pkg.join("project.json")).unwrap();
    // The bounce before is here too: it landed before the song moved.
    let old = mixes();
    bounce_meanwhile(&s, d.seq.0);
    assert_eq!(mixes(), old + 1);
    s.close().unwrap();
    assert!(mixes() <= old);
    assert_eq!(std::fs::read(pkg.join("project.json")).unwrap(), saved);
}

/// Imports and a relink wait as a bounce does, and land after the take in the
/// order they were started, each as its own step.
#[test]
fn imports_and_a_relink_that_end_while_the_song_records_land_after_the_take() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(BARS, false, true);
    let s = untitled(&g, d.doc.clone());
    let file = |name: &str, frames: usize| {
        let p = g.dir.path().join(name);
        let mut w = CafWriter::create(&p, 48_000, 1, BitDepth::Int24, WriteMode::Normal).unwrap();
        w.write(&vec![0.25; frames]).unwrap();
        w.finish().unwrap();
        p.display().to_string()
    };
    let old = s.import_audio(vec![file("old.caf", 4800)], None).unwrap();
    lands(&s, old);
    let item = s.job(old).unwrap().created[0];
    // One track with one quarter note.
    let mid = g.dir.path().join("a.mid");
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk\0\0\0\x0D".to_vec();
    bytes.extend(b"\0\x90\x3C\x64\x83\x60\x80\x3C\0\0\xFF\x2F\0");
    std::fs::write(&mid, bytes).unwrap();
    s.debug_hold_jobs(true).unwrap();
    let jobs = [
        s.relink_media(item, file("other.caf", 9600)).unwrap(),
        s.import_audio(vec![file("new.caf", 4800)], None).unwrap(),
        s.import_midi(vizdaw_ffi::MidiImportRequestRow {
            path: mid.display().to_string(),
            new_project: false,
            seq: d.seq.0,
            lane: None,
            tick: 0,
            channel_map: vec![],
            split_channels: None,
            mpe: false,
            use_tempo: false,
        })
        .unwrap(),
    ];
    s.record(d.seq.0, spec()).unwrap();
    s.debug_hold_jobs(false).unwrap();
    wait_until("the files", || s.debug_jobs_settled());
    idle_on(&s);
    for job in jobs {
        let state = s.job(job).unwrap().state;
        assert_eq!(state, vizdaw_ffi::JobStateRow::Running, "job {job}");
    }
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    for job in jobs {
        lands(&s, job);
    }
    for step in ["Import MIDI File", "Import Audio", "Relink Media", "Record"] {
        assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some(step));
        assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1, "{step}");
        s.undo().unwrap();
    }
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 0);
    s.close().unwrap();
}

/// A 0.1 s file outside the song.
fn audio_file(g: &Serial, name: &str) -> String {
    let p = g.dir.path().join(name);
    let mut w = CafWriter::create(&p, 48_000, 1, BitDepth::Int24, WriteMode::Normal).unwrap();
    w.write(&[0.25; 4800]).unwrap();
    w.finish().unwrap();
    p.display().to_string()
}

/// The saved song's tracks, its takes on `mic`, and how many of its media
/// files are there.
fn saved_song(pkg: &Path, d: &Doc) -> (Vec<String>, usize, usize) {
    let doc = core_model::file::load(pkg).unwrap();
    let lanes = &doc.sequence(d.seq).unwrap().lanes;
    let takes = lanes.iter().find(|l| l.id == d.mic).unwrap();
    let media = doc.media().values();
    (
        lanes.iter().map(|l| l.name.clone()).collect(),
        takes.takes.iter().map(|t| t.events.len()).sum(),
        media.filter(|m| pkg.join(&m.path).is_file()).count(),
    )
}

/// A bounce or an import that finishes while the song records, a save, then
/// the song is closed or stopped: the save the take is owed holds the work
/// too, and nothing is left to save.
fn save_with_finished_work(what: &str, close: bool) {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(BARS, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.debug_hold_jobs(true).unwrap();
    let (job, track) = if what == "bounce" {
        (s.bounce(bounce_request(d.seq.0)).unwrap(), "Mix")
    } else {
        let target = vizdaw_ffi::ImportTargetRow {
            seq: d.seq.0,
            lane: None,
            tick: 0,
        };
        let file = audio_file(&g, "Loop.caf");
        (s.import_audio(vec![file], Some(target)).unwrap(), "Audio 4")
    };
    s.record(d.seq.0, spec()).unwrap();
    s.debug_hold_jobs(false).unwrap();
    wait_until("the files", || s.debug_jobs_settled());
    idle_on(&s);
    wait_until("audio", || frames(&s) >= 4800);
    s.save().unwrap();
    if close {
        s.close().unwrap();
    } else {
        s.stop().unwrap();
        assert!(!s.snapshot().unwrap().dirty, "{what}: saved at Stop");
        s.idle().unwrap();
        assert!(!s.snapshot().unwrap().dirty, "{what}: still saved");
        lands(&s, job);
    }
    let (lanes, takes, media) = saved_song(&pkg, &d);
    assert_eq!(lanes, ["Keys", "Mic", "Src", track], "{what}, {close}");
    assert_eq!((takes, media), (1, 2), "{what}, {close}");
    if !close {
        // Still a step of its own.
        s.undo().unwrap();
        assert_eq!(lane_names(&s, d.seq.0), ["Keys", "Mic", "Src"]);
        assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1);
        s.close().unwrap();
    }
}

#[test]
fn save_and_close_while_recording_keep_a_finished_bounce() {
    save_with_finished_work("bounce", true);
}

#[test]
fn save_and_close_while_recording_keep_a_finished_import() {
    save_with_finished_work("import", true);
}

#[test]
fn save_while_recording_then_stop_saves_the_finished_work() {
    save_with_finished_work("bounce", false);
    save_with_finished_work("import", false);
}

/// Work still being made at Stop is not waited for: the take is saved, and
/// the work lands when it is ready, as a change to save.
#[test]
fn a_save_while_recording_does_not_wait_for_work_still_being_made() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(BARS, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.debug_hold_jobs(true).unwrap();
    let job = s.bounce(bounce_request(d.seq.0)).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.save().unwrap();
    s.stop().unwrap();
    assert_eq!(s.job(job).unwrap().state, vizdaw_ffi::JobStateRow::Running);
    assert!(!s.snapshot().unwrap().dirty);
    let (lanes, takes, media) = saved_song(&pkg, &d);
    assert_eq!(lanes, ["Keys", "Mic", "Src"]);
    assert_eq!((takes, media), (1, 1));
    s.debug_hold_jobs(false).unwrap();
    lands(&s, job);
    assert_eq!(lane_names(&s, d.seq.0).last().unwrap(), "Mix");
    assert!(s.snapshot().unwrap().dirty);
    s.close().unwrap();
}

/// Work that cannot land (its track went while the song recorded) does not
/// keep the take from being saved.
#[test]
fn work_that_cannot_land_does_not_stop_the_save_at_stop() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(BARS, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    let src = s.lanes(d.seq.0).unwrap().last().unwrap().id;
    s.debug_hold_jobs(true).unwrap();
    let target = vizdaw_ffi::ImportTargetRow {
        seq: d.seq.0,
        lane: Some(src),
        tick: 0,
    };
    let file = audio_file(&g, "Loop.caf");
    let job = s.import_audio(vec![file], Some(target)).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    s.debug_hold_jobs(false).unwrap();
    wait_until("the files", || s.debug_jobs_settled());
    idle_on(&s);
    let edit = vizdaw_ffi::edit::LaneEdit::Remove {
        seq: d.seq.0,
        lane: src,
    };
    s.edit(vizdaw_ffi::edit::EditCommand::Lane { edit }, None)
        .unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.save().unwrap();
    s.stop().unwrap();
    let row = s.job(job).unwrap();
    assert_eq!(row.state, vizdaw_ffi::JobStateRow::Failed, "{row:?}");
    assert!(!s.saves_after_pass().unwrap() && !s.snapshot().unwrap().dirty);
    let (lanes, takes, media) = saved_song(&pkg, &d);
    assert_eq!(lanes, ["Keys", "Mic"]);
    assert_eq!((takes, media), (1, 1));
    s.close().unwrap();
}

/// What changes no song is told at once.
#[test]
fn a_bounce_to_a_file_ends_while_the_song_records() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(BARS, false, true);
    let s = untitled(&g, d.doc.clone());
    s.debug_hold_jobs(true).unwrap();
    let dest = g.dir.path().join("mix.wav");
    let req = vizdaw_ffi::bounce::BounceRequestRow {
        path: Some(dest.display().to_string()),
        add_to_project: false,
        ..bounce_request(d.seq.0)
    };
    let job = s.bounce(req).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    s.debug_hold_jobs(false).unwrap();
    lands(&s, job);
    assert!(s.record_state().unwrap().recording && dest.exists());
    s.close().unwrap();
}

/// Review I-2: one package is open in one session at a time (a second
/// session's save would trash the first one's recording).
#[test]
fn a_package_opens_in_one_session_at_a_time() {
    let g = serial(None);
    let d = doc(8, false, true);
    let a = untitled(&g, d.doc.clone());
    let p = g.dir.path().join("P.vizdaw");
    a.save_as(p.display().to_string()).unwrap();
    let already = |r: Result<Arc<Session>, VizError>| match r {
        Err(VizError::Busy { message }) => message.contains("already open"),
        _ => false,
    };
    assert!(already(Session::open(p.display().to_string())));
    // Any spelling of the same package.
    let other_case = g.dir.path().join("p.VIZDAW");
    if other_case.exists() {
        assert!(already(Session::open(other_case.display().to_string())));
    }
    // Save As onto it from another session.
    let b = untitled(&g, d.doc.clone());
    assert!(matches!(
        b.save_as(p.display().to_string()),
        Err(VizError::Busy { .. })
    ));
    let q = g.dir.path().join("Q.vizdaw");
    b.save_as(q.display().to_string()).unwrap();
    assert!(already(Session::open(q.display().to_string())));
    a.close().unwrap();
    // Closed: it opens again; Save As moved b off its untitled state.
    let a2 = Session::open(p.display().to_string()).unwrap();
    b.close().unwrap();
    drop(b);
    let b2 = Session::open(q.display().to_string()).unwrap();
    // Dropped without close: released too.
    drop(a2);
    let a3 = Session::open(p.display().to_string()).unwrap();
    // Save As away from P releases it.
    a3.save_as(g.dir.path().join("R.vizdaw").display().to_string())
        .unwrap();
    Session::open(p.display().to_string())
        .unwrap()
        .close()
        .unwrap();
    a3.close().unwrap();
    b2.close().unwrap();
}

/// Review minor (b): an unreadable `Media/Recorded` at an untitled close
/// may hold recordings: the scratch package stays.
#[test]
#[cfg_attr(
    windows,
    ignore = "makes an unreadable folder with Unix permission bits"
)]
fn an_unreadable_recorded_folder_is_never_removed() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    let file = std::path::PathBuf::from(s.media_file(s.media().unwrap()[0].id).unwrap());
    let folder = file.parent().unwrap().to_path_buf();
    let package = file.ancestors().nth(3).unwrap().to_path_buf();
    common::set_mode(&folder, 0o000).unwrap();
    s.close().unwrap();
    let _ = common::set_mode(&folder, 0o755);
    let kept = file.is_file();
    let pkg_left = package.exists();
    let _ = std::fs::remove_dir_all(&package);
    assert!(kept, "the recording stays");
    assert!(pkg_left, "the scratch package stays");
}

// Task 9 re-review fix round 2: the package claim is airtight.

/// Two opens of one package at the same moment: exactly one gets it.
#[test]
fn concurrent_opens_of_one_package_give_it_to_one() {
    let g = serial(None);
    let d = doc(8, false, true);
    let p = g.dir.path().join("P.vizdaw");
    let first = untitled(&g, d.doc.clone());
    first.save_as(p.display().to_string()).unwrap();
    first.close().unwrap();
    drop(first);
    for round in 0..20 {
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let opens: Vec<_> = (0..2)
            .map(|_| {
                let (b, path) = (Arc::clone(&barrier), p.display().to_string());
                std::thread::spawn(move || {
                    b.wait();
                    Session::open(path)
                })
            })
            .collect();
        let got: Vec<_> = opens.into_iter().map(|t| t.join().unwrap()).collect();
        let ok: Vec<&Arc<Session>> = got.iter().filter_map(|r| r.as_ref().ok()).collect();
        assert_eq!(ok.len(), 1, "round {round}: {got:?}");
        assert!(
            got.iter().any(
                |r| matches!(r, Err(VizError::Busy { message }) if message.contains("already open"))
            ),
            "round {round}"
        );
        ok[0].close().unwrap();
    }
}

/// Final review M1: the package stays claimed until `close` has finished
/// writing it (the keep file, the tidy): an open meanwhile is refused.
#[test]
fn close_holds_the_package_until_it_is_tidied() {
    let g = serial(None);
    let d = doc(8, false, true);
    let p = g.dir.path().join("P.vizdaw");
    let a = untitled(&g, d.doc.clone());
    a.save_as(p.display().to_string()).unwrap();
    type Opened = Option<Result<Arc<Session>, VizError>>;
    let during: Arc<Mutex<Opened>> = Arc::default();
    {
        let during = during.clone();
        let at = p.display().to_string();
        vizdaw_ffi::session::set_before_close_tidy_hook(Some(Box::new(move || {
            *during.lock().unwrap() = Some(Session::open(at));
        })));
    }
    a.close().unwrap();
    vizdaw_ffi::session::set_before_close_tidy_hook(None);
    let got = during.lock().unwrap().take().expect("the hook ran");
    let refused =
        matches!(&got, Err(VizError::Busy { message }) if message.contains("already open"));
    if let Ok(b) = &got {
        b.close().unwrap();
    }
    assert!(refused, "an open during close's tidy: {got:?}");
    // Closed: it opens again.
    Session::open(p.display().to_string())
        .unwrap()
        .close()
        .unwrap();
}

/// Final review M2: an open refused because the package is open elsewhere
/// leaves that session's import temp files alone.
#[test]
fn a_refused_open_leaves_the_temp_files() {
    let g = serial(None);
    let d = doc(8, false, true);
    let p = g.dir.path().join("P.vizdaw");
    let a = untitled(&g, d.doc.clone());
    a.save_as(p.display().to_string()).unwrap();
    let media = p.join("Media");
    std::fs::create_dir_all(&media).unwrap();
    let tmp = media.join(".take.wav.1.vizdaw-tmp");
    std::fs::write(&tmp, b"in flight").unwrap();
    assert!(matches!(
        Session::open(p.display().to_string()),
        Err(VizError::Busy { .. })
    ));
    assert!(
        tmp.is_file(),
        "the refused open swept the other session's temp file"
    );
    a.close().unwrap();
    // The open that claims it sweeps it.
    let b = Session::open(p.display().to_string()).unwrap();
    assert!(!tmp.exists());
    b.close().unwrap();
}

/// A panic while opening (after the package was claimed, before the
/// session exists) does not leave the package claimed.
#[test]
fn a_panic_while_opening_releases_the_package() {
    let g = serial(None);
    let d = doc(8, false, true);
    let p = g.dir.path().join("P.vizdaw");
    let first = untitled(&g, d.doc.clone());
    first.save_as(p.display().to_string()).unwrap();
    first.close().unwrap();
    drop(first);
    fn boom() {
        panic!("injected panic before the open's sync");
    }
    vizdaw_ffi::recovery::set_before_sync_hook(Some(boom));
    let r = Session::open(p.display().to_string());
    vizdaw_ffi::recovery::set_before_sync_hook(None);
    assert!(matches!(r, Err(VizError::Internal { .. })), "{r:?}");
    let s = Session::open(p.display().to_string()).expect("not left claimed");
    s.close().unwrap();
}

/// Save As claims its target before writing anything: onto an open
/// package nothing is written; a closed session cannot Save As.
#[test]
fn save_as_claims_before_it_writes() {
    let g = serial(None);
    let d = doc(8, false, true);
    let p = g.dir.path().join("P.vizdaw");
    let a = untitled(&g, d.doc.clone());
    a.save_as(p.display().to_string()).unwrap();
    // A package that is open but not on disk yet stands for "claimed":
    // the target exists only as a claim here, so check nothing is
    // written into an open package.
    let marker = p.join("project.json");
    let before = std::fs::metadata(&marker).unwrap().modified().unwrap();
    let b = untitled(&g, d.doc.clone());
    b.rename_sequence(d.seq.0, "B".into()).unwrap();
    assert!(matches!(
        b.save_as(p.display().to_string()),
        Err(VizError::Busy { .. })
    ));
    assert_eq!(
        std::fs::metadata(&marker).unwrap().modified().unwrap(),
        before
    );
    let text = std::fs::read_to_string(&marker).unwrap();
    assert!(!text.contains("\"B\""), "nothing written");
    // Closed: no Save As (it would claim a package for a closed window).
    b.close().unwrap();
    let q = g.dir.path().join("Q.vizdaw");
    assert!(b.save_as(q.display().to_string()).is_err());
    assert!(!q.exists());
    a.close().unwrap();
}

/// Task 12 review M3 (pre-flight M7): an offline host never connects the
/// machine's CoreMIDI sources, at Play or at a Record with an armed MIDI
/// lane. The counter counts every connect attempt, whatever the build
/// (the hook below proves it moves), so the gate pinned is the host's
/// own live check, not the test build's compiled-out listener.
#[test]
fn an_offline_host_never_connects_midi_sources() {
    use vizdaw_ffi::host::{debug_connect_midi_sources, midi_source_connects};
    let g = serial(None);
    let d = doc(2, true, false);
    let s = untitled(&g, d.doc);
    let before = midi_source_connects();
    s.play(d.seq.0).unwrap();
    s.stop().unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("recording", || s.record_state().unwrap().recording);
    s.stop().unwrap();
    assert_eq!(midi_source_connects(), before, "an offline host connected");
    debug_connect_midi_sources();
    assert_eq!(midi_source_connects(), before + 1);
    s.close().unwrap();
}

/// Plan 5d-1 Ruling 7 (spec §6.4): a count-in plays before the transport
/// rolls, the timeline standing still: nothing is captured while it
/// counts, and the take starts where the recording was asked to.
#[test]
fn a_count_in_plays_before_the_pass_and_does_not_move_the_take() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.locate(4 * Q).unwrap();
    s.record(
        d.seq.0,
        RecordSpecRow {
            count_in_bars: 1,
            ..spec()
        },
    )
    .unwrap();
    // One 4/4 bar at 120 BPM: two seconds of clicks.
    wait_until("the count-in", || s.transport().unwrap().counting_in);
    assert_eq!(frames(&s), 0, "nothing is captured while it counts");
    assert!(!s.transport().unwrap().playing);
    assert!(s.record_state().unwrap().recording);
    wait_until("the roll", || {
        !s.transport().unwrap().counting_in && frames(&s) > 0
    });
    wait_until("a second of audio", || frames(&s) >= 48_000);
    s.stop().unwrap();
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1);
    assert_eq!((r[0].tick, r[0].source_offset), (4 * Q, 0));
    s.close().unwrap();
}

/// [`doc`] with the length its events give it: two bars while Keys holds
/// its two notes, one bar with `empty`.
fn derived(empty: bool, arm_keys: bool, arm_mic: bool) -> Doc {
    let d = doc(8, arm_keys, arm_mic);
    let mut b = Builder::from_doc(d.doc.clone());
    if empty {
        b.run(Command::Event(EventCmd::Delete {
            events: d
                .doc
                .lane(d.seq, d.keys)
                .unwrap()
                .active()
                .unwrap()
                .events
                .keys()
                .map(|(_, id)| *id)
                .collect(),
        }))
        .unwrap();
    }
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq: d.seq,
        length: SeqLength::Derived,
    }))
    .unwrap();
    Doc {
        doc: b.finish(),
        ..d
    }
}

fn length(s: &Session) -> i64 {
    s.snapshot().unwrap().sequences[0].length_ticks
}

/// Waits for `to` recorded frames (with the app's `idle` polls); fails
/// when the pass ends by itself first.
fn record_to(s: &Session, to: u64) {
    wait_until("the pass to go on, or to end", || {
        s.idle().unwrap();
        !s.record_state().unwrap().recording || frames(s) >= to
    });
    assert!(
        s.record_state().unwrap().recording,
        "the pass ended by itself before frame {to}"
    );
}

/// Plays pitch 60 in for about half a beat, the pass at frame `at` or
/// later.
fn play_in(s: &Session, at: u64) {
    record_to(s, at);
    assert!(s.inject_midi("Keys".into(), vec![0x90, 60, 100]).unwrap());
    let at = frames(s);
    record_to(s, at + BEAT as u64 / 2);
    assert!(s.inject_midi("Keys".into(), vec![0x80, 60, 0]).unwrap());
    let at = frames(s);
    record_to(s, at + 4_800);
}

/// A plain Play from `from` stops at the song's end, `length` ticks.
fn plays_to_the_end(s: &Session, d: &Doc, from: i64) {
    let end = length(s);
    s.play_from(d.seq.0, from, None).unwrap();
    wait_until("playing", || s.transport().unwrap().playing);
    wait_until("the song's end", || !s.transport().unwrap().playing);
    assert_eq!(s.transport().unwrap().tick, end);
}

/// Owner report 2026-12-02: in a new song (nothing in it yet, so one bar
/// long) Record counted in, played one bar and stopped. A pass without a
/// loop goes on until Stop while the length is derived, what it recorded
/// is one step "Record", and the song then covers it. A plain Play after
/// it stops at the song's end.
#[test]
fn recording_into_an_empty_song_goes_on_until_stop() {
    let g = serial(None);
    let d = derived(true, true, false);
    let s = untitled(&g, d.doc.clone());
    assert_eq!(length(&s), 4 * Q);
    s.record(
        d.seq.0,
        RecordSpecRow {
            count_in_bars: 1,
            ..spec()
        },
    )
    .unwrap();
    // In the third bar, two bars past the end of an empty song.
    play_in(&s, 8 * BEAT as u64);
    // One more, still held at Stop.
    assert!(s.inject_midi("Keys".into(), vec![0x90, 64, 100]).unwrap());
    let at = frames(&s);
    record_to(&s, at + BEAT as u64);
    s.stop().unwrap();
    let got = notes(&s, d.seq.0, d.keys.0);
    let pitches: Vec<u8> = got.iter().map(|(_, p)| *p).collect();
    assert_eq!(pitches, [60, 64], "{got:?}");
    assert!((8 * Q..16 * Q).contains(&got[0].0), "{got:?}");
    let held = s
        .lane_events(d.seq.0, d.keys.0)
        .unwrap()
        .events
        .iter()
        .find(|e| e.kind == EventKindRow::Note && e.pitch == 64)
        .map(|e| (e.tick, e.duration))
        .unwrap();
    assert!(held.1 >= Q / 2, "held to Stop: {held:?}");
    let end = length(&s);
    assert!(end >= held.0 + held.1 && end % (4 * Q) == 0, "{end}");
    plays_to_the_end(&s, &d, end - Q);
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.undo().unwrap();
    assert!(notes(&s, d.seq.0, d.keys.0).is_empty());
    assert_eq!(length(&s), 4 * Q);
    assert!(s.snapshot().unwrap().undo_label.is_none(), "one step");
    s.close().unwrap();
}

/// An audio pass into an empty song: the take is as long as it was
/// recorded, past the bar the song was, also after an edit mid-pass
/// compiled the song again.
#[test]
fn an_audio_pass_into_an_empty_song_goes_on_until_stop() {
    let g = serial(Some(FakeInput::Signals));
    let d = derived(true, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    record_to(&s, 5 * BEAT as u64);
    // Past the old end, then a reload.
    s.rename_sequence(d.seq.0, "Renamed".into()).unwrap();
    record_to(&s, 7 * BEAT as u64);
    s.stop().unwrap();
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!((r[0].tick, r[0].source_offset), (0, 0));
    assert!(r[0].frames >= 7 * BEAT as u64, "{}", r[0].frames);
    assert_eq!(r[0].frames, s.media().unwrap()[0].frames);
    assert!(length(&s) >= 8 * Q, "{}", length(&s));
    s.undo().unwrap();
    assert!(regions(&s, d.seq.0, d.mic.0).is_empty());
    assert!(s.snapshot().unwrap().undo_label.is_none(), "one step");
    s.close().unwrap();
}

/// A pass started past the end of a song with notes rolls from there, not
/// from bar 1: the take lands where it was played, the old notes stay.
#[test]
fn a_pass_started_past_the_end_lands_where_it_started() {
    let g = serial(Some(FakeInput::Signals));
    let d = derived(false, true, true);
    let s = untitled(&g, d.doc.clone());
    assert_eq!(length(&s), 8 * Q);
    s.locate(12 * Q).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    play_in(&s, BEAT as u64);
    s.stop().unwrap();
    let got = notes(&s, d.seq.0, d.keys.0);
    let pitches: Vec<u8> = got.iter().map(|(_, p)| *p).collect();
    assert_eq!(pitches, [40, 41, 60], "{got:?}");
    assert!(got[2].0 >= 13 * Q, "{got:?}");
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!((r[0].tick, r[0].source_offset), (12 * Q, 0));
    assert!(length(&s) >= 16 * Q);
    s.close().unwrap();
}

/// The same from exactly the end (where playing to the end leaves the
/// transport), and from the middle over the end.
#[test]
fn a_pass_from_the_middle_rolls_over_the_end() {
    let g = serial(None);
    let d = derived(false, true, false);
    let s = untitled(&g, d.doc.clone());
    plays_to_the_end(&s, &d, 7 * Q);
    s.record(d.seq.0, spec()).unwrap();
    play_in(&s, BEAT as u64);
    s.stop().unwrap();
    let got = notes(&s, d.seq.0, d.keys.0);
    assert_eq!(got.len(), 3, "{got:?}");
    assert!((9 * Q..16 * Q).contains(&got[2].0), "{got:?}");
    s.undo().unwrap();
    s.locate(6 * Q).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    play_in(&s, 4 * BEAT as u64);
    s.stop().unwrap();
    let got = notes(&s, d.seq.0, d.keys.0);
    assert_eq!(got.len(), 3, "{got:?}");
    assert!((10 * Q..18 * Q).contains(&got[2].0), "{got:?}");
    s.close().unwrap();
}

/// A punch after the end of a song with a derived length is reached, and
/// the pass rolls on past the punch-out until Stop.
#[test]
fn a_punch_past_the_end_is_reached() {
    let g = serial(Some(FakeInput::Signals));
    let d = derived(true, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(
        d.seq.0,
        RecordSpecRow {
            punch: Some(TickRange {
                start: 5 * Q,
                end: 7 * Q,
            }),
            ..spec()
        },
    )
    .unwrap();
    record_to(&s, 9 * BEAT as u64);
    s.stop().unwrap();
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!((r[0].tick, r[0].frames), (5 * Q, 2 * BEAT as u64));
    s.close().unwrap();
}

/// A locked length still ends the pass by itself.
#[test]
fn a_locked_length_still_ends_the_pass() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(1, false, true);
    let s = untitled(&g, d.doc.clone());
    s.locate(2 * Q).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("the pass to end", || {
        s.idle().unwrap();
        !s.record_state().unwrap().recording
    });
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!((r[0].tick, r[0].frames), (2 * Q, 2 * BEAT as u64));
    assert_eq!(length(&s), 4 * Q);
    s.close().unwrap();
}

/// Review I1 (2026-12-02): a pass without a loop that would record nothing
/// inside a locked length is refused before anything starts, with why. The
/// position, the transport, the count-in and the document stay as they
/// were, and the refusal is the same however often it is asked.
#[test]
fn a_pass_that_a_locked_length_would_drop_is_refused() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(2, true, true);
    let s = untitled(&g, d.doc.clone());
    let at_end = "The playhead is at the end of this sequence, whose length is locked. \
                  Move it back to record.";
    let past_end = "The playhead is past the end of this sequence, whose length is locked. \
                    Move it back to record.";
    let punch_out = "The punch range is past the end of this sequence, whose length is locked. \
                     Move it back to record.";
    let punch_behind = PUNCH_BEHIND;
    let punch = |start: i64, end: i64| {
        Some(TickRange {
            start: start * Q,
            end: end * Q,
        })
    };
    let check = |at: i64, spec: RecordSpecRow, why: &str| {
        // A locate reaches a running engine with its next block.
        wait_until("the position", || s.transport().unwrap().tick == at);
        let before = s.snapshot().unwrap();
        for _ in 0..2 {
            match s.record(d.seq.0, spec.clone()) {
                Err(VizError::Model { message }) => assert_eq!(message, why, "{spec:?}"),
                r => panic!("{spec:?} at {at}: {r:?}"),
            }
        }
        assert!(!s.record_state().unwrap().recording);
        let t = s.transport().unwrap();
        assert!(!t.playing && !t.counting_in, "{spec:?}");
        assert_eq!(t.tick, at, "{spec:?}");
        let after = s.snapshot().unwrap();
        assert_eq!(after.version, before.version, "{spec:?}");
        assert_eq!(after.undo_label, before.undo_label, "{spec:?}");
    };
    // Never played (the position is the session's own).
    s.locate(8 * Q).unwrap();
    check(8 * Q, spec(), at_end);
    // Where playing to the end leaves the transport, also with a count-in
    // or a pre-roll that starts inside.
    plays_to_the_end(&s, &d, 7 * Q);
    check(8 * Q, spec(), at_end);
    for (count_in_bars, pre_roll_bars) in [(1, 0), (0, 1), (2, 1)] {
        let spec = RecordSpecRow {
            count_in_bars,
            pre_roll_bars,
            ..spec()
        };
        check(8 * Q, spec, at_end);
    }
    s.locate(12 * Q).unwrap();
    check(12 * Q, spec(), past_end);
    // Punches: wholly past the end, or behind the playhead.
    s.locate(Q).unwrap();
    for (a, b) in [(8, 9), (10, 12)] {
        let spec = RecordSpecRow {
            punch: punch(a, b),
            ..spec()
        };
        check(Q, spec, punch_out);
    }
    s.locate(5 * Q).unwrap();
    for (pre_roll_bars, a, b) in [(0, 2, 5), (0, 1, 3), (1, 0, 1)] {
        let spec = RecordSpecRow {
            pre_roll_bars,
            punch: punch(a, b),
            ..spec()
        };
        check(5 * Q, spec, punch_behind);
    }
    assert!(s.media().unwrap().is_empty());
    assert!(s.snapshot().unwrap().undo_label.is_none());
    s.close().unwrap();
}

/// The refusal of a punch that the Play starts at or past the end of.
const PUNCH_BEHIND: &str = "The playhead is at or past the end of the punch range. \
                            Move it back to record.";

/// A derived length never ends the pass, so one that starts at or past the
/// punch-out would roll on for nothing: refused, before anything starts.
#[test]
fn a_pass_behind_its_punch_is_refused_on_a_derived_length_too() {
    let g = serial(Some(FakeInput::Signals));
    let d = derived(false, true, true);
    let s = untitled(&g, d.doc.clone());
    let version = s.snapshot().unwrap().version;
    // The last: a pre-roll that only reaches the punch-out itself.
    for (at, pre_roll_bars, a, b) in [(2, 0, 1, 2), (3, 0, 1, 2), (40, 0, 1, 2), (6, 1, 1, 2)] {
        s.locate(at * Q).unwrap();
        wait_until("the position", || s.transport().unwrap().tick == at * Q);
        let spec = RecordSpecRow {
            pre_roll_bars,
            count_in_bars: 1,
            punch: Some(TickRange {
                start: a * Q,
                end: b * Q,
            }),
            ..spec()
        };
        match s.record(d.seq.0, spec) {
            Err(VizError::Model { message }) => assert_eq!(message, PUNCH_BEHIND, "{at}"),
            r => panic!("{at}: {r:?}"),
        }
        let t = s.transport().unwrap();
        assert!(!t.playing && !t.counting_in && t.tick == at * Q, "{at}");
        assert!(!s.record_state().unwrap().recording);
    }
    assert_eq!(s.snapshot().unwrap().version, version);
    assert!(s.media().unwrap().is_empty());
    s.close().unwrap();
}

/// What still records on a derived length: a pre-roll that reaches into the
/// punch, and a loop, which comes round to it.
#[test]
fn a_punch_the_pass_still_reaches_records_on_a_derived_length() {
    let g = serial(Some(FakeInput::Signals));
    let d = derived(false, false, true);
    for (at, pre_roll_bars, looped, (a, b), landed) in [
        (5, 1, false, (0, 3), 1),
        (3, 1, false, (1, 2), 1),
        (3, 0, true, (1, 2), 1),
    ] {
        let s = untitled(&g, d.doc.clone());
        s.locate(at * Q).unwrap();
        let spec = RecordSpecRow {
            pre_roll_bars,
            looped,
            punch: Some(TickRange {
                start: a * Q,
                end: b * Q,
            }),
            ..spec()
        };
        s.record(d.seq.0, spec).unwrap();
        wait_until("the punch to be over", || {
            s.idle().unwrap();
            !regions(&s, d.seq.0, d.mic.0).is_empty() || frames(&s) >= 10 * BEAT as u64
        });
        s.stop().unwrap();
        let r = regions(&s, d.seq.0, d.mic.0);
        assert!(!r.is_empty(), "{at} {a} {b}");
        assert_eq!(r[0].tick, landed * Q, "{at} {a} {b}");
        s.close().unwrap();
    }
}

/// A refusal leaves a transport that plays playing (Record pressed behind
/// the punch of a locked song).
#[test]
fn a_refused_pass_leaves_playing_alone() {
    let g = serial(None);
    let d = doc(64, true, false);
    let s = untitled(&g, d.doc.clone());
    s.play_from(d.seq.0, 8 * Q, None).unwrap();
    wait_until("playing", || s.transport().unwrap().tick > 8 * Q);
    let at = s.transport().unwrap().tick;
    let behind = RecordSpecRow {
        punch: Some(TickRange { start: 0, end: Q }),
        ..spec()
    };
    assert!(matches!(
        s.record(d.seq.0, behind),
        Err(VizError::Model { .. })
    ));
    assert!(s.transport().unwrap().playing);
    wait_until("playing on", || s.transport().unwrap().tick > at + Q);
    s.stop().unwrap();
    s.close().unwrap();
}

/// What a locked length still lets through: a pass that starts inside it
/// (a punch or pre-roll that reaches in), and a punch asked for from the
/// end, which plays from bar 1 and is reached.
#[test]
fn a_locked_length_refuses_only_what_would_be_lost() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(2, false, true);
    for (at, pre_roll_bars, punch, landed) in [
        (7, 0, None, 7),
        (5, 1, Some((2, 4)), 2),
        (7, 0, Some((6, 12)), 7),
        (8, 0, Some((1, 2)), 1),
    ] {
        let s = untitled(&g, d.doc.clone());
        s.locate(at * Q).unwrap();
        s.record(
            d.seq.0,
            RecordSpecRow {
                pre_roll_bars,
                punch: punch.map(|(a, b)| TickRange {
                    start: a * Q,
                    end: b * Q,
                }),
                ..spec()
            },
        )
        .unwrap();
        wait_until("the pass to end", || {
            s.idle().unwrap();
            !s.record_state().unwrap().recording
        });
        let r = regions(&s, d.seq.0, d.mic.0);
        assert_eq!(r.len(), 1, "{at} {punch:?}: {r:?}");
        assert_eq!(r[0].tick, landed * Q, "{at} {punch:?}");
        s.close().unwrap();
    }
}

/// A loop pass on a derived length keeps its loop: it wraps at the song's
/// end into pass 2 and its takes are as long as the song was.
#[test]
fn a_loop_pass_on_a_derived_length_keeps_its_loop() {
    let g = serial(Some(FakeInput::Signals));
    let d = derived(true, false, true);
    let s = untitled(&g, d.doc.clone());
    assert_eq!(length(&s), 4 * Q);
    s.record(
        d.seq.0,
        RecordSpecRow {
            looped: true,
            ..spec()
        },
    )
    .unwrap();
    record_to(&s, 6 * BEAT as u64);
    let st = s.record_state().unwrap();
    assert_eq!((st.pass, st.pass_start_tick), (2, Some(0)));
    s.stop().unwrap();
    assert_eq!(takes(&s, d.seq.0, d.mic.0).0, 3, "two passes, two takes");
    assert_eq!(length(&s), 4 * Q);
    s.close().unwrap();
}

/// A pass that rolled past the end and recorded nothing leaves a plain
/// Play as it was: from past the end it starts at bar 1, and it stops at
/// the song's end.
#[test]
fn a_plain_play_after_an_open_pass_stops_at_the_end() {
    let g = serial(None);
    let d = derived(false, true, false);
    let s = untitled(&g, d.doc.clone());
    s.locate(7 * Q).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    record_to(&s, 2 * BEAT as u64);
    s.stop().unwrap();
    assert_eq!(length(&s), 8 * Q);
    assert!(s.transport().unwrap().tick > 8 * Q);
    s.play(d.seq.0).unwrap();
    wait_until("bar 1", || {
        let t = s.transport().unwrap();
        t.playing && t.tick < 4 * Q
    });
    s.stop().unwrap();
    plays_to_the_end(&s, &d, 7 * Q);
    s.close().unwrap();
}

/// Plan 5d-1 M12: Stop during the count-in cancels the pass: nothing was
/// captured, so no region lands, recording ends, and the transport never
/// rolls.
#[test]
fn stop_during_a_count_in_records_nothing() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    // Saved, so the package (and its Media/Recorded) has a known path.
    let package = g.dir.path().join("Count.vizdaw");
    let s = untitled(&g, d.doc.clone());
    s.save_as(package.display().to_string()).unwrap();
    s.record(
        d.seq.0,
        RecordSpecRow {
            count_in_bars: 1,
            ..spec()
        },
    )
    .unwrap();
    wait_until("the count-in", || s.transport().unwrap().counting_in);
    let recorded = package.join("Media/Recorded");
    let files = |dir: &std::path::Path| -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    };
    let opened = files(&recorded);
    assert!(!opened.is_empty(), "the pass opened its take file");
    s.stop().unwrap();
    assert!(!s.record_state().unwrap().recording);
    assert!(!s.transport().unwrap().counting_in);
    assert!(!s.transport().unwrap().playing);
    assert_eq!(frames(&s), 0);
    assert!(
        regions(&s, d.seq.0, d.mic.0).is_empty(),
        "nothing was captured"
    );
    // The (empty) take file is left in place, never unlinked.
    for f in &opened {
        assert!(f.is_file(), "{f:?} was removed");
    }
    s.close().unwrap();
}

/// Review m5: with Software Monitoring off an armed lane still records.
#[test]
fn recording_goes_on_with_software_monitoring_off() {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            vizdaw_ffi::audio::set_software_monitoring(true);
        }
    }
    let g = serial(Some(FakeInput::Signals));
    let _r = Restore;
    vizdaw_ffi::audio::set_software_monitoring(false);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("a second of audio", || frames(&s) >= 48_000);
    s.stop().unwrap();
    let media = s.media().unwrap();
    assert_eq!(media.len(), 1);
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1);
    let (_, data) = read(&s.media_file(media[0].id).unwrap());
    let peak = data.iter().fold(0.0f32, |a, x| a.max(x.abs()));
    assert!((peak - 0.2512).abs() < 0.01, "{peak}");
    s.close().unwrap();
}

/// Plan 5d-1 Ruling 16 (Task 8 review m4): an arm in another window never
/// takes a recording engine.
#[test]
fn an_arm_never_takes_a_recording_engine() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let other = untitled(&g, doc(8, false, false).doc);
    s.record(d.seq.0, spec()).unwrap();
    let owner = vizdaw_ffi::host::holder();
    other
        .edit(
            vizdaw_ffi::EditCommand::Lane {
                edit: vizdaw_ffi::LaneEdit::SetFlags {
                    seq: d.seq.0,
                    lane: d.keys.0,
                    mute: None,
                    solo: None,
                    arm: Some(true),
                },
            },
            None,
        )
        .unwrap();
    assert_eq!(
        vizdaw_ffi::host::holder(),
        owner,
        "a recording engine is not taken"
    );
    assert!(s.record_state().unwrap().recording);
    assert!(other.debug_engine_inputs().is_none());
    s.stop().unwrap();
    other.close().unwrap();
    s.close().unwrap();
}

fn arm_edit(seq: SeqId, lane: LaneId, on: bool) -> vizdaw_ffi::EditCommand {
    vizdaw_ffi::EditCommand::Lane {
        edit: vizdaw_ffi::LaneEdit::SetFlags {
            seq: seq.0,
            lane: lane.0,
            mute: None,
            solo: None,
            arm: Some(on),
        },
    }
}

/// Plan 5d-1 Ruling 18 (5c carry M6; Review Focus 5): while a pass
/// records, arming, disarming, Move Record Arm and input changes are
/// Busy and change nothing; monitor changes apply; the take is whole.
#[test]
fn arming_changes_are_refused_while_recording() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    let busy = |r: Result<vizdaw_ffi::DocSnapshot, VizError>| matches!(&r, Err(VizError::Busy { message }) if message.contains("Stop recording"));
    assert!(busy(s.edit(arm_edit(d.seq, d.mic, false), None)));
    assert!(busy(s.edit(arm_edit(d.seq, d.keys, true), None)));
    assert!(busy(s.move_record_arm(d.seq.0, false)));
    assert!(busy(s.edit_all(
        "Arm".into(),
        vec![arm_edit(d.seq, d.keys, true), arm_edit(d.seq, d.src, true)],
        None
    )));
    assert!(busy(s.edit(
        vizdaw_ffi::EditCommand::Lane {
            edit: vizdaw_ffi::LaneEdit::SetInput {
                seq: d.seq.0,
                lane: d.mic.0,
                input: None,
            },
        },
        None
    )));
    // Monitoring changes only what is heard.
    s.edit(
        vizdaw_ffi::EditCommand::Lane {
            edit: vizdaw_ffi::LaneEdit::SetMonitor {
                seq: d.seq.0,
                lane: d.mic.0,
                monitor: vizdaw_ffi::MonitorModeRow::Input,
            },
        },
        None,
    )
    .unwrap();
    let lanes = s.lanes(d.seq.0).unwrap();
    assert!(lanes.iter().find(|l| l.id == d.mic.0).unwrap().arm);
    assert!(!lanes.iter().find(|l| l.id == d.keys.0).unwrap().arm);
    wait_until("more audio", || frames(&s) >= 48_000);
    s.stop().unwrap();
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1);
    // After Stop, arming works again.
    s.edit(arm_edit(d.seq, d.keys, true), None).unwrap();
    s.close().unwrap();
}

/// Plan 5d-1 Ruling 19 (5c carry M5; Review Focus 5): a Save while
/// recording saves the project now and again when the pass lands, so the
/// take is in the saved project after Stop.
#[test]
fn a_save_while_recording_saves_the_take_after_stop() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    assert!(!s.saves_after_pass().unwrap());
    s.save().unwrap();
    assert!(s.saves_after_pass().unwrap(), "the take is saved at Stop");
    let saved = core_model::file::load(&pkg).unwrap();
    assert!(
        saved.media().is_empty(),
        "the take is not in the project yet"
    );
    s.stop().unwrap();
    assert!(!s.saves_after_pass().unwrap());
    let saved = core_model::file::load(&pkg).unwrap();
    assert_eq!(saved.media().len(), 1, "saved with the take");
    assert!(!s.snapshot().unwrap().dirty);
    s.close().unwrap();
}

/// Plan 5d-1 Ruling 20 (5c-2 carry finding 13): an edit while a drag or
/// fader holds an edit open is Busy, for one command and for several.
#[test]
fn an_edit_during_an_open_edit_is_busy() {
    let g = serial(None);
    let d = doc(8, false, false);
    let s = untitled(&g, d.doc.clone());
    s.begin_edit("Drag".into()).unwrap();
    let busy = |r: Result<vizdaw_ffi::DocSnapshot, VizError>| matches!(&r, Err(VizError::Busy { message }) if message == "Finish the open edit first.");
    assert!(busy(s.edit(arm_edit(d.seq, d.keys, true), None)));
    assert!(busy(s.edit_all(
        "Arm".into(),
        vec![arm_edit(d.seq, d.keys, true), arm_edit(d.seq, d.mic, true)],
        None
    )));
    s.end_edit().unwrap();
    s.edit(arm_edit(d.seq, d.keys, true), None).unwrap();
    s.close().unwrap();
}

/// Hostile input for Ruling 18: an arm or input change naming no lane,
/// no sequence, or arriving through a gesture is still Busy while
/// recording, changes nothing, and the take is whole.
#[test]
fn hostile_arming_while_recording_is_busy_and_changes_nothing() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    let before = s.lanes(d.seq.0).unwrap();
    let lanes_busy = |r: Result<vizdaw_ffi::DocSnapshot, VizError>| {
        matches!(&r, Err(VizError::Busy { message })
            if message == vizdaw_ffi::session::RECORDING_LANES)
    };
    assert!(lanes_busy(
        s.edit(arm_edit(d.seq, LaneId(u64::MAX), true), None)
    ));
    assert!(lanes_busy(
        s.edit(arm_edit(SeqId(u64::MAX), d.keys, true), None)
    ));
    assert!(lanes_busy(s.edit(
        vizdaw_ffi::EditCommand::Lane {
            edit: vizdaw_ffi::LaneEdit::SetInput {
                seq: u64::MAX,
                lane: 0,
                input: None,
            },
        },
        None
    )));
    // One arm among other commands refuses them all.
    let rename = vizdaw_ffi::EditCommand::Lane {
        edit: vizdaw_ffi::LaneEdit::Rename {
            seq: d.seq.0,
            lane: d.keys.0,
            name: "Renamed".into(),
        },
    };
    assert!(lanes_busy(s.edit_all(
        "Mixed".into(),
        vec![rename.clone(), arm_edit(d.seq, d.keys, true)],
        None
    )));
    // A gesture is no way around it, and the open gesture survives.
    s.begin_edit("Drag".into()).unwrap();
    s.edit_gesture(rename.clone(), None).unwrap();
    assert!(lanes_busy(
        s.edit_gesture(arm_edit(d.seq, d.keys, true), None)
    ));
    let during = s.lanes(d.seq.0).unwrap();
    assert_eq!(
        during.iter().find(|l| l.id == d.keys.0).unwrap().name,
        "Renamed",
        "the refused gesture step left the earlier one"
    );
    s.abort_edit().unwrap();
    assert_eq!(s.lanes(d.seq.0).unwrap(), before, "nothing changed");
    // An unarmed, non-recording edit still applies.
    s.edit(rename, None).unwrap();
    wait_until("more audio", || frames(&s) >= 48_000);
    s.stop().unwrap();
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1);
    s.close().unwrap();
}

/// Hostile input for Ruling 18: while a stopped pass waits behind an open
/// edit (not yet in the document), arming is still Busy, by gesture too.
#[test]
fn arming_while_a_pass_waits_behind_an_open_edit_is_busy() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    // Waiting behind an open edit.
    s.begin_edit("Drag".into()).unwrap();
    s.stop().unwrap();
    assert!(matches!(
        s.edit(arm_edit(d.seq, d.keys, true), None),
        Err(VizError::Busy { .. })
    ));
    assert!(matches!(
        s.edit_gesture(arm_edit(d.seq, d.keys, true), None),
        Err(VizError::Busy { message }) if message == vizdaw_ffi::session::RECORDING_LANES
    ));
    s.end_edit().unwrap();
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1, "the pass landed");
    s.edit(arm_edit(d.seq, d.keys, true), None).unwrap();
    s.close().unwrap();
}

/// Plan 5c-2 takes Task 2 (Task 1 review carry): choosing, renaming and
/// deleting a take are `Busy` [`RECORDING_LANES`] in Rust while this
/// session records, while it finishes, and while its pass waits to apply,
/// through `edit`, `edit_all` and a gesture alike, and change nothing;
/// afterwards they apply.
#[test]
fn take_edits_wait_while_recording_finishing_or_pending() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let lane = |s: &Session| {
        s.lanes(d.seq.0)
            .unwrap()
            .into_iter()
            .find(|l| l.id == d.src.0)
            .unwrap()
    };
    s.edit(
        vizdaw_ffi::EditCommand::Lane {
            edit: vizdaw_ffi::LaneEdit::AddTake {
                seq: d.seq.0,
                lane: d.src.0,
                name: "Take 2".into(),
            },
        },
        None,
    )
    .unwrap();
    let row = lane(&s);
    let (first, second) = (row.takes[0].id, row.takes[1].id);
    let take_edits = || {
        [
            vizdaw_ffi::LaneEdit::SetActiveTake {
                seq: d.seq.0,
                lane: d.src.0,
                take: first,
            },
            vizdaw_ffi::LaneEdit::RenameTake {
                seq: d.seq.0,
                lane: d.src.0,
                take: first,
                name: "Verse".into(),
            },
            vizdaw_ffi::LaneEdit::RemoveTake {
                seq: d.seq.0,
                lane: d.src.0,
                take: second,
            },
            vizdaw_ffi::LaneEdit::SetOutput {
                seq: d.seq.0,
                lane: d.src.0,
                output: None,
            },
        ]
        .map(|edit| vizdaw_ffi::EditCommand::Lane { edit })
    };
    let lanes_busy = |r: Result<vizdaw_ffi::DocSnapshot, VizError>| {
        matches!(&r, Err(VizError::Busy { message })
            if message == vizdaw_ffi::session::RECORDING_LANES)
    };
    let all_busy = |s: &Session, state: &str| {
        for cmd in take_edits() {
            assert!(lanes_busy(s.edit(cmd.clone(), None)), "{state} {cmd:?}");
            assert!(
                lanes_busy(s.edit_all("Takes".into(), vec![cmd.clone()], None)),
                "{state} {cmd:?}"
            );
        }
    };
    // Recording, with a gesture open too.
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    all_busy(&s, "recording");
    s.begin_edit("Drag".into()).unwrap();
    for cmd in take_edits() {
        assert!(lanes_busy(s.edit_gesture(cmd.clone(), None)), "{cmd:?}");
    }
    s.abort_edit().unwrap();
    // Finishing (held, on another thread).
    set_hold_finish(true);
    let stopper = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || s.stop())
    };
    wait_until("the pass to be finishing", || {
        !s.record_state().unwrap().recording
    });
    all_busy(&s, "finishing");
    set_hold_finish(false);
    stopper.join().unwrap().unwrap();
    // Pending behind a drag.
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.begin_edit("Drag".into()).unwrap();
    s.stop().unwrap();
    // A plain edit meets the open drag first; the gesture meets the pass.
    for cmd in take_edits() {
        assert!(
            matches!(s.edit(cmd.clone(), None), Err(VizError::Busy { .. })),
            "pending {cmd:?}"
        );
        assert!(
            lanes_busy(s.edit_gesture(cmd.clone(), None)),
            "pending {cmd:?}"
        );
    }
    s.end_edit().unwrap();
    // Nothing changed, and now each applies.
    assert_eq!(lane(&s).takes, row.takes);
    assert_eq!(lane(&s).active_take_id, second);
    for cmd in take_edits() {
        s.edit(cmd, None).unwrap();
    }
    let after = lane(&s);
    assert_eq!(after.takes.len(), 1);
    assert_eq!(after.takes[0].name, "Verse");
    assert_eq!(after.active_take_id, first);
    s.close().unwrap();
}

/// Hostile input for Ruling 19: an untitled Save while recording is the
/// usual `Io` and marks nothing; Save As stays Busy and marks nothing;
/// `saves_after_pass` answers on a closed session.
#[test]
fn a_refused_save_while_recording_marks_nothing() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    assert!(matches!(s.save(), Err(VizError::Io { .. })));
    assert!(!s.saves_after_pass().unwrap());
    let pkg = g.dir.path().join("P.vizdaw");
    assert!(matches!(
        s.save_as(pkg.display().to_string()),
        Err(VizError::Busy { .. })
    ));
    assert!(!s.saves_after_pass().unwrap());
    assert!(!pkg.exists(), "Save As wrote nothing");
    s.stop().unwrap();
    assert!(s.snapshot().unwrap().dirty, "nothing saved the take");
    s.close().unwrap();
    assert!(!s.saves_after_pass().unwrap());
}

/// Fix round 1 M2: mute and solo still apply during a pass (Ruling 18
/// refuses only what changes which lanes record).
#[test]
fn mute_and_solo_apply_while_recording() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.edit(
        vizdaw_ffi::EditCommand::Lane {
            edit: vizdaw_ffi::LaneEdit::SetFlags {
                seq: d.seq.0,
                lane: d.keys.0,
                mute: Some(true),
                solo: Some(true),
                arm: None,
            },
        },
        None,
    )
    .unwrap();
    s.set_lane_mute(d.seq.0, d.mic.0, true).unwrap();
    let lanes = s.lanes(d.seq.0).unwrap();
    let keys = lanes.iter().find(|l| l.id == d.keys.0).unwrap();
    let mic = lanes.iter().find(|l| l.id == d.mic.0).unwrap();
    assert!(keys.mute && keys.solo && !keys.arm);
    assert!(mic.mute && mic.arm);
    assert!(s.record_state().unwrap().recording);
    wait_until("more audio", || frames(&s) >= 9600);
    s.stop().unwrap();
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1);
    s.close().unwrap();
}

/// Fix round 1 M3: hostile commands while an edit is open are Busy with
/// the exact message (the guard comes first), change nothing and never
/// panic.
#[test]
fn hostile_edits_during_an_open_edit_are_busy() {
    let g = serial(None);
    let d = doc(8, false, false);
    let s = untitled(&g, d.doc.clone());
    s.begin_edit("Drag".into()).unwrap();
    let before = s.snapshot().unwrap();
    let lanes = s.lanes(d.seq.0).unwrap();
    let busy = |r: Result<vizdaw_ffi::DocSnapshot, VizError>| matches!(&r, Err(VizError::Busy { message }) if message == "Finish the open edit first.");
    let tempo = vizdaw_ffi::EditCommand::Sequence {
        edit: vizdaw_ffi::SequenceEdit::SetTempo {
            seq: u64::MAX,
            tempo: vec![],
        },
    };
    let input = vizdaw_ffi::EditCommand::Lane {
        edit: vizdaw_ffi::LaneEdit::SetInput {
            seq: u64::MAX,
            lane: u64::MAX,
            input: None,
        },
    };
    let cmds = [
        arm_edit(d.seq, LaneId(u64::MAX), true),
        arm_edit(SeqId(0), LaneId(0), false),
        vizdaw_ffi::EditCommand::ModifyAgain,
        tempo,
        input,
    ];
    for c in &cmds {
        assert!(busy(s.edit(c.clone(), None)), "{c:?}");
        assert!(busy(s.edit_all("X".into(), vec![c.clone()], None)), "{c:?}");
    }
    assert!(busy(s.edit_all("Empty".into(), vec![], None)));
    assert!(busy(s.edit_all("All".into(), cmds.to_vec(), None)));
    assert!(busy(s.edit_all(String::new(), cmds.to_vec(), None)));
    let after = s.snapshot().unwrap();
    assert_eq!(after.version, before.version, "nothing changed");
    assert_eq!(s.lanes(d.seq.0).unwrap(), lanes);
    let snap = s.end_edit().unwrap();
    assert_eq!(snap.undo_label, None);
    s.close().unwrap();
}

/// Fix round 1 I2 (Ruling 19): a save at Stop that fails is reported,
/// the mark goes, the document stays dirty and the take is kept.
#[test]
#[cfg_attr(
    windows,
    ignore = "makes a read-only package with Unix permission bits"
)]
fn a_failed_save_at_stop_is_reported_and_keeps_the_take() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    let rel = s.record_state().unwrap().lanes[0].path.clone().unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.save().unwrap();
    assert!(s.saves_after_pass().unwrap());
    // The package refuses writes (inside this test's own folder).
    let project = pkg.join("project.json");
    let mode = |p: &Path, m: u32| common::set_mode(p, m);
    /// Gives the package its modes back however the test ends (Task 9
    /// parked m1), so the temp folder can always be removed.
    struct Restore(std::path::PathBuf, std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let set = |p: &Path, m: u32| {
                let _ = common::set_mode(p, m);
            };
            set(&self.0, 0o755);
            set(&self.1, 0o644);
        }
    }
    let restore = Restore(pkg.clone(), project.clone());
    mode(&project, 0o444).unwrap();
    mode(&pkg, 0o555).unwrap();
    s.stop().unwrap();
    let problems = s.idle().unwrap().problems;
    drop(restore);
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("The take could not be saved")),
        "{problems:?}"
    );
    assert!(!s.saves_after_pass().unwrap(), "the mark goes");
    assert!(s.snapshot().unwrap().dirty, "still unsaved");
    assert_eq!(s.media().unwrap().len(), 1);
    assert!(pkg.join(&rel).is_file(), "the take is kept");
    let saved = core_model::file::load(&pkg).unwrap();
    assert!(saved.media().is_empty(), "the failed save wrote nothing");
    s.close().unwrap();
}

/// Task 9 parked m3: a save at Stop the busy registry put off is made by
/// a close that comes before the next idle, so the take the user was told
/// is saved is on disk (whatever the close prompt answered).
#[test]
fn a_put_off_save_at_stop_is_made_by_close() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.save().unwrap();
    vizdaw_ffi::plugins::with(0, |_| s.stop().unwrap()).unwrap();
    assert!(s.saves_after_pass().unwrap(), "still owed");
    s.close().unwrap();
    assert_eq!(
        core_model::file::load(&pkg).unwrap().media().len(),
        1,
        "the take was saved"
    );
}

/// Next small fixes Task 6: a clean song that is recording asks before
/// it closes (the take is not in the file yet). Only the prompts read
/// this: autosave and the snapshot's `dirty` still follow the document.
#[test]
fn a_clean_song_that_is_recording_has_unsaved_changes() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    assert!(!s.has_unsaved_changes().unwrap(), "saved");
    s.record(d.seq.0, spec()).unwrap();
    assert!(s.has_unsaved_changes().unwrap(), "recording");
    assert!(
        !s.snapshot().unwrap().dirty,
        "the snapshot (and autosave) still read the document only"
    );
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    let _ = s.idle().unwrap();
    assert!(s.has_unsaved_changes().unwrap(), "the take is not saved");
    s.save().unwrap();
    assert!(!s.has_unsaved_changes().unwrap(), "stopped and saved");
    s.close().unwrap();
}

/// Next small fixes Task 6 (Review Focus 4): Don't Save on a song that is
/// recording never saves the pass. A Save made while recording is owed
/// again at Stop; `cancel_save_after_pass` drops it, so the close that
/// ends the recording leaves the song on disk as it was.
#[test]
fn dont_save_while_recording_leaves_the_file_as_it_was() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.save().unwrap();
    assert!(s.saves_after_pass().unwrap(), "owed at Stop");
    let project = pkg.join("project.json");
    let before = std::fs::read(&project).unwrap();
    s.cancel_save_after_pass().unwrap();
    assert!(!s.saves_after_pass().unwrap(), "no longer owed");
    assert!(
        s.has_unsaved_changes().unwrap(),
        "still recording: a close still asks"
    );
    s.close().unwrap();
    assert_eq!(
        std::fs::read(&project).unwrap(),
        before,
        "the song on disk is byte-identical"
    );
    assert!(
        core_model::file::load(&pkg).unwrap().media().is_empty(),
        "the take was not saved"
    );
}

/// Task 10 parked: a stereo take's waveform rows are channel-major
/// (`channel * columns + column`). The fake input's channel 1 is the
/// −12 dBFS sine, channel 2 an impulse every half second: two half-second
/// columns give the sine's level twice, then the impulse's twice.
#[test]
fn a_stereo_takes_waveform_is_channel_major() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.edit(
        vizdaw_ffi::EditCommand::Lane {
            edit: vizdaw_ffi::LaneEdit::SetInput {
                seq: d.seq.0,
                lane: d.mic.0,
                input: Some(vizdaw_ffi::LaneInputRow::Audio {
                    first: 0,
                    stereo: true,
                    return_of: None,
                }),
            },
        },
        None,
    )
    .unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("a second of audio", || frames(&s) >= 48_000);
    let w = s.recording_waveform(d.mic.0, 0, 48_000, 2).unwrap();
    assert_eq!((w.channels, w.columns), (2, 2));
    assert_eq!((w.max.len(), w.min.len()), (4, 4));
    let near = |x: f32, y: f32, tol: f32| (x - y).abs() < tol;
    assert!(
        near(w.max[0], 0.2512, 0.02) && near(w.max[1], 0.2512, 0.02),
        "channel 1 first: {:?}",
        w.max
    );
    assert!(
        near(w.max[2], 1.0, 1e-3) && near(w.max[3], 1.0, 1e-3),
        "then channel 2: {:?}",
        w.max
    );
    assert!(near(w.min[0], -0.2512, 0.02) && near(w.min[1], -0.2512, 0.02));
    s.stop().unwrap();
    s.close().unwrap();
}

/// Fix round 1 M4: a save at Stop that finds the plugin registry busy
/// (a nested run loop) keeps the mark and saves at the next idle.
#[test]
fn a_save_at_stop_while_the_registry_is_busy_waits_for_idle() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let pkg = g.dir.path().join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.save().unwrap();
    vizdaw_ffi::plugins::with(0, |_| s.stop().unwrap()).unwrap();
    assert!(s.saves_after_pass().unwrap(), "still owed");
    assert!(core_model::file::load(&pkg).unwrap().media().is_empty());
    let problems = s.idle().unwrap().problems;
    assert!(
        !problems.iter().any(|p| p.contains("could not be saved")),
        "{problems:?}"
    );
    assert!(!s.saves_after_pass().unwrap());
    assert_eq!(core_model::file::load(&pkg).unwrap().media().len(), 1);
    assert!(!s.snapshot().unwrap().dirty);
    s.close().unwrap();
}

/// Fix round 1 M5 (Ruling 18): a recording that starts between the check
/// and the command (another thread) still refuses the arm: both are
/// under one lock.
#[test]
fn a_recording_that_starts_mid_edit_refuses_the_arm() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let other = s.clone();
    vizdaw_ffi::session::set_before_execute_hook(Some(Box::new(move || {
        other.record(d.seq.0, spec()).unwrap();
    })));
    let r = s.edit(arm_edit(d.seq, d.keys, true), None);
    vizdaw_ffi::session::set_before_execute_hook(None);
    assert!(s.record_state().unwrap().recording);
    assert!(
        matches!(&r, Err(VizError::Busy { message })
            if message == vizdaw_ffi::session::RECORDING_LANES),
        "{r:?}"
    );
    let lanes = s.lanes(d.seq.0).unwrap();
    assert!(!lanes.iter().find(|l| l.id == d.keys.0).unwrap().arm);
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    s.close().unwrap();
}

/// Plan 5d-1 Ruling 21 (spec §6.2: the region draws as it grows; 5c carry
/// M8): while it records, the take's waveform is there to draw, placed at
/// the pass's start; after Stop the media's overview peaks at the fake
/// sine's level (−12 dBFS, 0.2512).
#[test]
fn the_take_draws_while_it_grows_and_its_overview_peaks_at_the_sine() {
    use vizdaw_ffi::OverviewStateRow;
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.locate(4 * Q).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    // The live peaks trail the captured frames by the writer's latest
    // blocks, so wait for the peaks themselves to cover the first second
    // (a slow CI runner showed the last column still silent).
    wait_until("a second of peaks", || {
        frames(&s) >= 48_000
            && s.recording_waveform(d.mic.0, 0, 48_000, 100)
                .is_ok_and(|w| w.max.last().is_some_and(|x| *x > 0.2))
    });
    let st = s.record_state().unwrap();
    assert_eq!(
        (
            st.pass_start_tick,
            st.pass_start_file_frame,
            st.range_start_tick
        ),
        (Some(4 * Q), 0, 4 * Q)
    );
    assert!(
        (st.lanes[0].peak - 0.2512).abs() < 0.01,
        "{}",
        st.lanes[0].peak
    );
    let w = s.recording_waveform(d.mic.0, 0, 48_000, 100).unwrap();
    assert_eq!(
        (w.state, w.channels, w.columns),
        (OverviewStateRow::Ready, 1, 100)
    );
    assert!(
        w.max.iter().all(|x| (x - 0.2512).abs() < 0.02),
        "{:?}",
        w.max
    );
    assert!(
        w.min.iter().all(|x| (x + 0.2512).abs() < 0.02),
        "{:?}",
        w.min
    );
    // Not yet written: silent columns.
    let ahead = s
        .recording_waveform(d.mic.0, 10_000_000, 10_000_100, 4)
        .unwrap();
    assert!(ahead.max.iter().all(|x| *x == 0.0));
    let model =
        |r: Result<vizdaw_ffi::OverviewRows, VizError>| matches!(r, Err(VizError::Model { .. }));
    assert!(
        model(s.recording_waveform(d.keys.0, 0, 10, 10)),
        "not recording audio"
    );
    assert!(model(s.recording_waveform(d.mic.0, 10, 10, 10)), "empty");
    assert!(model(s.recording_waveform(d.mic.0, 0, 10, 0)), "no columns");
    assert!(
        model(s.recording_waveform(d.mic.0, 0, 10, u32::MAX)),
        "too many"
    );
    s.stop().unwrap();
    assert!(
        model(s.recording_waveform(d.mic.0, 0, 10, 10)),
        "nothing records"
    );
    wait_until("the overview", || s.media().unwrap()[0].peak.is_some());
    let p = s.media().unwrap()[0].peak.unwrap();
    assert!((p - 0.2512).abs() < 0.01, "{p}");
    s.close().unwrap();
}

/// Puts the global latency trim back to 0 when dropped, even if the test
/// fails first (it would leak into the next test).
struct Trim;

impl Trim {
    fn set(frames: i32) -> Trim {
        vizdaw_ffi::set_record_latency_trim(frames);
        Trim
    }
}

impl Drop for Trim {
    fn drop(&mut self) {
        vizdaw_ffi::set_record_latency_trim(0);
    }
}

/// Task 10 review I1: the growing take is drawn where Stop places it. File
/// frame k lands at S(k - D - L) (+R on a synth return), so with a device
/// delay (here a negative trim) the live anchor is the file frame at the
/// pass's start tick, and it is the committed region's source offset.
#[test]
fn the_live_anchor_is_where_stop_places_the_take() {
    let g = serial(Some(FakeInput::Signals));
    let _trim = Trim::set(-4800);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.locate(4 * Q).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("the roll", || {
        let st = s.record_state().unwrap();
        st.pass_start_tick.is_some() && st.frames >= 48_000
    });
    let st = s.record_state().unwrap();
    assert_eq!(st.lanes[0].return_frames, 0);
    s.stop().unwrap();
    vizdaw_ffi::set_record_latency_trim(0);
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1);
    assert!(
        st.pass_start_file_frame >= 4800,
        "{}",
        st.pass_start_file_frame
    );
    assert_eq!(
        (st.pass_start_tick, st.pass_start_file_frame),
        (Some(r[0].tick), r[0].source_offset as i64)
    );
    s.close().unwrap();
}

/// Task 10 review M6: after a loop wrap the anchor moves to the wrap.
#[test]
fn the_live_anchor_follows_a_loop_wrap() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(1, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(
        d.seq.0,
        RecordSpecRow {
            looped: true,
            ..spec()
        },
    )
    .unwrap();
    wait_until("pass 2", || s.record_state().unwrap().pass >= 2);
    let st = s.record_state().unwrap();
    assert_eq!(st.pass_start_tick, Some(0));
    assert!(
        st.pass_start_file_frame >= 90_000,
        "{}",
        st.pass_start_file_frame
    );
    s.stop().unwrap();
    s.close().unwrap();
}

/// Task 10 review M1: hostile frames do not overflow or panic.
#[test]
fn a_hostile_waveform_range_is_answered_not_overflowed() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    for (a, b) in [(1, u64::MAX), (u64::MAX - 1, u64::MAX), (0, u64::MAX)] {
        let w = s.recording_waveform(d.mic.0, a, b, 8).unwrap();
        assert_eq!(w.columns, 8);
    }
    let w = s.recording_waveform(d.mic.0, 0, u64::MAX, 8).unwrap();
    assert!(w.max.iter().all(|x| x.is_finite()));
    let ahead = s
        .recording_waveform(d.mic.0, 10_000_000, 10_000_100, 4)
        .unwrap();
    assert!(ahead.min.iter().all(|x| *x == 0.0));
    s.stop().unwrap();
    s.close().unwrap();
}

/// Task 10 re-review I1: a positive trim larger than the device delay plus
/// the latency on a roll pass puts file frame 0 *after* the pass's start:
/// the anchor goes negative and the region starts later, with no offset.
#[test]
fn a_positive_trim_puts_the_live_take_later_like_stop_does() {
    let g = serial(Some(FakeInput::Signals));
    let _trim = Trim::set(24_000);
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.locate(4 * Q).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("the roll", || {
        let st = s.record_state().unwrap();
        st.pass_start_tick.is_some() && st.frames >= 72_000
    });
    let st = s.record_state().unwrap();
    s.stop().unwrap();
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1);
    let at = st.pass_start_file_frame;
    assert!(at < 0, "{at}");
    // File frame 0 is heard -at frames after the start tick.
    assert_eq!(r[0].source_offset, 0);
    let later = r[0].tick - st.pass_start_tick.unwrap();
    let want = -at * Q / BEAT;
    assert!((later - want).abs() <= 2, "{later} vs {want}");
    s.close().unwrap();
}

/// Task 10 re-review N1: a request reaching past what is written keeps its
/// column width: the columns beyond the end are silent, not stretched.
#[test]
fn a_request_past_the_written_end_leaves_silent_columns() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 48_000);
    let w = s.recording_waveform(d.mic.0, 0, 100_000_000, 4).unwrap();
    assert!(w.max[0] > 0.1, "{:?}", w.max);
    assert!(w.max[1..].iter().all(|x| *x == 0.0), "{:?}", w.max);
    assert!(w.min[1..].iter().all(|x| *x == 0.0), "{:?}", w.min);
    s.stop().unwrap();
    s.close().unwrap();
}

/// Plan 5g-1 (spec §6.8, §12.3): a chord held into an armed lane with an
/// arpeggiator while recording is recorded as the arpeggio: what thru
/// played, on the sixteenths, each a half step long.
#[test]
fn an_arpeggiated_chord_is_recorded_as_thru_played_it() {
    use core_model::input_fx::{Arp, InputFx, InputFxKind};
    let g = serial(Some(FakeInput::Signals));
    let d = doc(2, true, false);
    let mut b = Builder::from_doc(d.doc.clone());
    b.run(Command::Lane(LaneCmd::SetInputFx {
        seq: d.seq,
        lane: d.keys,
        chain: vec![InputFx::new(InputFxKind::Arpeggiator(Arp::default()))],
    }))
    .unwrap();
    let s = untitled(&g, b.finish());
    s.record(d.seq.0, spec()).unwrap();
    wait_until("beat 1", || s.transport().unwrap().tick >= Q);
    for p in [60u8, 64, 67] {
        assert!(s.inject_midi("Keys".into(), vec![0x90, p, 100]).unwrap());
    }
    wait_until("beat 3", || s.transport().unwrap().tick >= 3 * Q);
    for p in [60u8, 64, 67] {
        assert!(s.inject_midi("Keys".into(), vec![0x80, p, 0]).unwrap());
    }
    wait_until("beat 4", || s.transport().unwrap().tick >= 4 * Q);
    s.stop().unwrap();
    let got: Vec<(i64, u8)> = notes(&s, d.seq.0, d.keys.0)
        .into_iter()
        .filter(|(t, p)| *t >= Q && [60, 64, 67].contains(p))
        .collect();
    assert!(got.len() >= 6, "{got:?}");
    let first = [60u8, 64, 67].iter().position(|p| *p == got[0].1).unwrap();
    for (k, (tick, pitch)) in got.iter().enumerate() {
        assert_eq!(*pitch, [60, 64, 67][(first + k) % 3], "{got:?}");
        let off = tick % (Q / 4);
        assert!(
            off.min(Q / 4 - off) <= 2,
            "{tick} is not on a sixteenth: {got:?}"
        );
    }
    let durations: Vec<i64> = s
        .lane_events(d.seq.0, d.keys.0)
        .unwrap()
        .events
        .iter()
        .filter(|e| e.tick >= Q && [60, 64, 67].contains(&e.pitch))
        .map(|e| e.duration)
        .collect();
    assert!(
        durations.iter().all(|t| (t - Q / 8).abs() <= 2),
        "{durations:?}"
    );
    s.close().unwrap();
}

/// Plan 5g-1 Ruling 15: a chain edit made while recording joins the
/// take's Record step, as every edit made during a take does.
#[test]
fn a_chain_edit_while_recording_joins_the_record_step() {
    use vizdaw_ffi::input_fx::{InputFxKindRow, InputFxRow};
    use vizdaw_ffi::{EditCommand, LaneEdit};
    let g = serial(Some(FakeInput::Signals));
    let d = doc(2, true, false);
    let s = untitled(&g, d.doc.clone());
    let before = s.lanes(d.seq.0).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    wait_until("beat 1", || s.transport().unwrap().tick >= Q);
    assert!(s.inject_midi("Keys".into(), vec![0x90, 60, 100]).unwrap());
    let chain = vec![InputFxRow {
        kind: InputFxKindRow::Transpose { semitones: 12 },
        bypass: false,
    }];
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::SetInputFx {
                seq: d.seq.0,
                lane: d.keys.0,
                chain,
            },
        },
        None,
    )
    .unwrap();
    assert!(s.inject_midi("Keys".into(), vec![0x80, 60, 0]).unwrap());
    wait_until("beat 2", || s.transport().unwrap().tick >= 2 * Q);
    s.stop().unwrap();
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.undo().unwrap();
    assert_eq!(
        s.lanes(d.seq.0).unwrap(),
        before,
        "one Undo removes the take and the chain"
    );
    s.close().unwrap();
}

/// Plan 8c final review, Important 1: a Co-Producer export while the
/// composer records is refused before its dated folder is made, both at
/// the enter and at the plan.
#[test]
fn an_export_while_recording_makes_no_folder() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let parent = g.dir.path().join("Exports");
    std::fs::create_dir(&parent).unwrap();
    s.co_producer_begin("export the mix".into()).unwrap();
    s.record(d.seq.0, spec()).unwrap();
    let busy = |r: Result<_, VizError>| match r {
        Err(VizError::Busy { message }) => assert_eq!(message, "Stop recording first."),
        other => panic!("{other:?}"),
    };
    busy(s.co_producer_enter("2026-11-17 10-00".into()).map(|_| ()));
    busy(
        s.co_producer_export_plan(
            vizdaw_ffi::ExportWhatRow::Mix,
            "2026-11-17".into(),
            Some(parent.display().to_string()),
            None,
        )
        .map(|_| ()),
    );
    assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0, "no folder");
    s.stop().unwrap();
    s.co_producer_end().unwrap();
    s.close().unwrap();
}

/// Sets (`Some`) or clears sequence `seq`'s loop range, one undo step.
fn set_loop_range(
    s: &Session,
    seq: SeqId,
    range: Option<(i64, i64)>,
) -> Result<vizdaw_ffi::DocSnapshot, VizError> {
    s.edit(
        vizdaw_ffi::EditCommand::Sequence {
            edit: vizdaw_ffi::SequenceEdit::SetLoopRange {
                seq: seq.0,
                range: range.map(|(start, end)| TickRange { start, end }),
            },
        },
        None,
    )
}

fn loop_range_of(s: &Session, seq: SeqId) -> Option<(i64, i64)> {
    s.sequence_info(seq.0)
        .unwrap()
        .loop_range
        .map(|r| (r.start, r.end))
}

fn looped() -> RecordSpecRow {
    RecordSpecRow {
        looped: true,
        ..spec()
    }
}

/// Task 9 review Important 1: while a loop pass records, an undo or redo
/// that would move the loop range (the engine would then wrap elsewhere
/// than the passes are cut) is refused and changes nothing: the
/// recording's group lets only its own steps be undone or redone
/// (`History::undo_floor`, `can_redo`), and a loop range edit cannot be
/// made inside it (`RECORDING_LOOP`). The take is whole and lies in the
/// range.
#[test]
fn undoing_a_loop_range_while_loop_recording_is_refused() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(4, false, true);
    let s = untitled(&g, d.doc.clone());
    set_loop_range(&s, d.seq, Some((4 * Q, 8 * Q))).unwrap();
    set_loop_range(&s, d.seq, Some((8 * Q, 12 * Q))).unwrap();
    s.undo().unwrap();
    // Undo would clear [4Q, 8Q); redo would set [8Q, 12Q).
    assert_eq!(loop_range_of(&s, d.seq), Some((4 * Q, 8 * Q)));
    s.locate(4 * Q).unwrap();
    s.record(d.seq.0, looped()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    for (what, r) in [("undo", s.undo()), ("redo", s.redo())] {
        match r {
            Err(VizError::Model { message }) => {
                assert_eq!(message, format!("invalid: nothing to {what}"))
            }
            other => panic!("{what}: {:?}", other.map(|_| ())),
        }
    }
    assert_eq!(loop_range_of(&s, d.seq), Some((4 * Q, 8 * Q)));
    // Past the wrap into pass 2, two beats in.
    record_to(&s, 6 * BEAT as u64);
    let st = s.record_state().unwrap();
    assert_eq!((st.pass, st.pass_start_tick), (2, Some(4 * Q)));
    s.stop().unwrap();
    assert_eq!(takes(&s, d.seq.0, d.mic.0).0, 3, "two passes, two takes");
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].tick, 4 * Q);
    // After Stop the loop range steps go through again.
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(loop_range_of(&s, d.seq), None);
    s.close().unwrap();
}

/// Task 9 review Important 2: a looped Record from at or past the loop
/// range's end would play on to the song's end and keep nothing; it is
/// refused with a sentence, and nothing records. From before the range
/// it plays into the loop and the take lies in the range.
#[test]
fn a_looped_record_past_the_loop_range_is_refused() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    set_loop_range(&s, d.seq, Some((4 * Q, 8 * Q))).unwrap();
    for at in [8 * Q, 10 * Q, 40 * Q] {
        s.locate(at).unwrap();
        wait_until("the locate", || s.transport().unwrap().tick == at);
        match s.record(d.seq.0, looped()) {
            Err(VizError::Model { message }) => {
                assert_eq!(message, vizdaw_ffi::session::PAST_THE_LOOP, "{at}")
            }
            other => panic!("{at}: {other:?}"),
        }
        assert!(!s.record_state().unwrap().recording);
        assert!(!s.transport().unwrap().playing);
    }
    // Without a loop the same position records.
    s.locate(10 * Q).unwrap();
    wait_until("the locate", || s.transport().unwrap().tick == 10 * Q);
    s.record(d.seq.0, spec()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    s.stop().unwrap();
    assert_eq!(s.snapshot().unwrap().undo_label.as_deref(), Some("Record"));
    s.undo().unwrap();
    assert_eq!(loop_range_of(&s, d.seq), Some((4 * Q, 8 * Q)));
    // Before the range: it plays into the loop. (Record reads the
    // position as heard, which follows a locate a block late.)
    s.locate(2 * Q).unwrap();
    wait_until("the locate", || s.transport().unwrap().tick == 2 * Q);
    s.record(d.seq.0, looped()).unwrap();
    assert_eq!(s.record_state().unwrap().range_start_tick, 4 * Q);
    // Two beats up to the loop, its four, then two beats of pass 2.
    record_to(&s, 8 * BEAT as u64);
    assert_eq!(s.record_state().unwrap().pass, 2);
    s.stop().unwrap();
    let r = regions(&s, d.seq.0, d.mic.0);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].tick, 4 * Q);
    s.close().unwrap();
}

/// Task 9 review Minor 4: a note played in the second pass of a loop range
/// lands where it was heard in the range, the pass placed against the
/// range's start, not bar 1.
#[test]
fn a_note_recorded_in_a_loop_range_lands_in_it() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, true, false);
    let s = untitled(&g, d.doc.clone());
    set_loop_range(&s, d.seq, Some((8 * Q, 12 * Q))).unwrap();
    s.locate(8 * Q).unwrap();
    s.record(d.seq.0, looped()).unwrap();
    // Pass 2 (after four beats), one beat in.
    play_in(&s, 5 * BEAT as u64);
    assert_eq!(s.record_state().unwrap().pass, 2);
    s.stop().unwrap();
    let got = notes(&s, d.seq.0, d.keys.0);
    let played: Vec<i64> = got
        .iter()
        .filter(|(_, p)| *p == 60)
        .map(|(t, _)| *t)
        .collect();
    assert_eq!(played.len(), 1, "{got:?}");
    assert!((9 * Q..10 * Q).contains(&played[0]), "{got:?}");
    // Each pass is a take; the note is in the active one, pass 2's.
    assert_eq!(takes(&s, d.seq.0, d.keys.0).0, 3, "two passes, two takes");
    s.close().unwrap();
}

/// Slice s88 final review I1: while a loop pass records, Insert Tempo
/// Change and Insert Meter Change over the channel (`run_chore`) are
/// `Busy` [`RECORDING_TEMPO`]: the pass's frames were fixed when it
/// started, so a new tempo would clip what is recorded after it. Nothing
/// changes; after Stop they apply.
///
/// [`RECORDING_TEMPO`]: vizdaw_ffi::session::RECORDING_TEMPO
#[test]
fn tempo_and_meter_inserts_wait_while_recording() {
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let s = untitled(&g, d.doc.clone());
    let args = |extra: (&str, &str)| {
        vec![
            ControlArg {
                name: "seq".into(),
                value: ControlValue::Int {
                    value: d.seq.0 as i64,
                },
            },
            ControlArg {
                name: "tick".into(),
                value: ControlValue::Int { value: 4 * Q },
            },
            ControlArg {
                name: extra.0.into(),
                value: ControlValue::Text {
                    value: extra.1.into(),
                },
            },
        ]
    };
    let maps = |s: &Session| {
        let i = s.sequence_info(d.seq.0).unwrap();
        format!("{:?} {:?}", i.tempo, i.meter)
    };
    let before = maps(&s);
    s.record(d.seq.0, looped()).unwrap();
    wait_until("audio", || frames(&s) >= 4800);
    for (id, extra) in [
        ("transport.insert_tempo", ("bpm", "60")),
        ("transport.insert_meter", ("meter", "3/4")),
    ] {
        match s.run_chore(id.into(), args(extra)) {
            Err(VizError::Busy { message }) => {
                assert_eq!(message, vizdaw_ffi::session::RECORDING_TEMPO, "{id}")
            }
            other => panic!("{id}: {:?}", other.map(|_| ())),
        }
    }
    assert_eq!(maps(&s), before, "nothing changed");
    s.stop().unwrap();
    assert_eq!(regions(&s, d.seq.0, d.mic.0).len(), 1, "the take is whole");
    s.run_chore("transport.insert_tempo".into(), args(("bpm", "60")))
        .unwrap();
    assert_ne!(maps(&s), before);
    s.close().unwrap();
}

/// A song with the VST3 test plug-in running on its first strip; its slot.
fn with_vst3(g: &Serial, d: &Doc, name: &str) -> (Arc<Session>, u64) {
    vizdaw_ffi::catalog::add_test_vst3_bundle(&test_plugins::vst3_bundle()).unwrap();
    let s = untitled(g, d.doc.clone());
    let slot = add_vst3(&s);
    let path = g.dir.path().join(format!("{name}.vizdaw"));
    s.save_as(path.display().to_string()).unwrap();
    ticks(&s);
    (s, slot)
}

fn add_vst3(s: &Session) -> u64 {
    add_vst3_to(s, s.mixer().unwrap().strips[0].id)
}

fn add_vst3_to(s: &Session, strip: u64) -> u64 {
    let slots = |s: &Session| s.plugin_slots().unwrap();
    let had: Vec<u64> = slots(s).iter().map(|x| x.id).collect();
    let unit = vizdaw_ffi::PluginRefRow {
        format: vizdaw_ffi::PluginFormatTag::Vst3,
        id: test_plugins::VST3_GAIN_ID.into(),
        name: "Test Gain".into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    };
    s.add_insert(strip, None, unit).unwrap();
    units_live(s);
    let new = slots(s).into_iter().find(|x| !had.contains(&x.id));
    new.unwrap().id
}

fn units_live(s: &Session) {
    wait_until("the plug-ins run", || {
        s.idle().unwrap();
        let slots = s.plugin_slots().unwrap();
        slots
            .iter()
            .all(|x| x.status == vizdaw_ffi::SlotStatus::Live)
    });
    ticks(s);
}

fn ticks(s: &Session) {
    for _ in 0..20 {
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A patch picked in the plug-in's window: it only says that something
/// changed.
fn pick_patch(patch: u64) {
    let probe = test_plugins::Vst3Probe::open(&test_plugins::vst3_bundle());
    probe.pick_memo(patch);
    probe.edit(test_plugins::Vst3Edit::Dirty(true));
}

/// The patch a plug-in was given last, and how often one was given any.
fn given_patch() -> (u64, u64) {
    let c = test_plugins::Vst3Probe::open(&test_plugins::vst3_bundle()).counters();
    (c.last_memo, c.controller_set_states)
}

fn hear(s: &Session, n: u64) {
    let to = frames(s) + n;
    wait_until("audio", || {
        s.idle().unwrap();
        frames(s) >= to
    });
}

/// Undo of the recording, in which `slot` was removed, brings the plug-in
/// back with `patch`; Redo and Undo again do too.
fn comes_back_with(s: &Session, d: &Doc, slot: u64, patch: u64) {
    let here = |s: &Session| s.plugin_slots().unwrap().iter().any(|x| x.id == slot);
    let recorded = regions(s, d.seq.0, d.mic.0);
    assert!(!recorded.is_empty());
    assert!(!here(s));
    for _ in 0..2 {
        let (_, before) = given_patch();
        s.undo().unwrap();
        units_live(s);
        assert!(here(s));
        assert!(regions(s, d.seq.0, d.mic.0).is_empty());
        let (now, given) = given_patch();
        assert!(given > before, "a fresh plug-in was given its settings");
        assert_eq!(now, patch);
        s.redo().unwrap();
        ticks(s);
        assert!(!here(s));
        assert_eq!(regions(s, d.seq.0, d.mic.0), recorded);
    }
}

#[test]
fn a_plugin_removed_while_recording_comes_back_with_its_patch() {
    let g = serial(Some(FakeInput::Signals));
    for (i, (edit, looped)) in [(false, false), (true, false), (true, true)]
        .into_iter()
        .enumerate()
    {
        let d = doc(1, false, true);
        let (s, slot) = with_vst3(&g, &d, &format!("patch {i}"));
        let patch = 70 + i as u64;
        pick_patch(patch);
        ticks(&s);
        let label = s.snapshot().unwrap().undo_label;
        let row = if looped { self::looped() } else { spec() };
        s.record(d.seq.0, row).unwrap();
        assert_eq!(s.snapshot().unwrap().undo_label, label, "no step");
        if edit {
            s.rename_sequence(d.seq.0, "Renamed".into()).unwrap();
        }
        // With the loop, into the second pass.
        hear(&s, if looped { 110_000 } else { 4_800 });
        s.remove_insert(slot).unwrap();
        s.stop().unwrap();
        ticks(&s);
        comes_back_with(&s, &d, slot, patch);
        s.close().unwrap();
    }
}

/// A song save, another plug-in that loads, a count-in and an edit in it, and
/// the transport rolling: a patch picked before or after any of them is kept.
#[test]
fn a_patch_picked_at_any_time_before_the_removal_is_kept() {
    let g = serial(Some(FakeInput::Signals));
    let count_in = || RecordSpecRow {
        count_in_bars: 1,
        ..spec()
    };
    let cases = [
        "save",
        "after a save",
        "load",
        "late",
        "count-in",
        "count-in, after an edit",
        "rolling",
        "rolling, then a save",
        "rolling, then an autosave",
        "rolling, and nothing said",
    ];
    for (i, case) in cases.into_iter().enumerate() {
        let d = doc(8, false, true);
        let (s, slot) = with_vst3(&g, &d, case);
        let patch = 80 + i as u64;
        let pick = |patch| {
            pick_patch(patch);
            ticks(&s);
        };
        let edit = |name: &str| s.rename_sequence(d.seq.0, name.into()).unwrap();
        match case {
            "save" => {
                pick(patch);
                s.save().unwrap();
            }
            "after a save" => {
                pick(7);
                s.save().unwrap();
                ticks(&s);
                pick(patch);
            }
            "load" => {
                pick(patch);
                add_builtin(&s);
            }
            "late" => pick_patch(patch),
            _ => pick(7),
        }
        if case.starts_with("count-in") {
            s.record(d.seq.0, count_in()).unwrap();
            // Timer steps also before the audio thread knows of the count-in.
            s.idle().unwrap();
            wait_until("the count-in", || s.transport().unwrap().counting_in);
            if case != "count-in" {
                edit("Early");
            }
            pick(patch);
        } else {
            s.record(d.seq.0, spec()).unwrap();
        }
        hear(&s, 4_800);
        if case.starts_with("rolling") {
            edit("Early");
            if case.ends_with("nothing said") {
                test_plugins::Vst3Probe::open(&test_plugins::vst3_bundle()).pick_memo(patch);
            } else {
                pick(patch);
            }
        }
        if case.ends_with("then a save") {
            s.save().unwrap();
        }
        if case.ends_with("autosave") {
            vizdaw_ffi::recovery::set_autosave_interval_ms(0);
            s.idle().unwrap();
            vizdaw_ffi::recovery::set_autosave_interval_ms(120_000);
        }
        edit("Renamed");
        s.remove_insert(slot).unwrap();
        s.stop().unwrap();
        ticks(&s);
        comes_back_with(&s, &d, slot, patch);
        s.close().unwrap();
    }
}

/// A patch that is in no version yet: Undo and Redo of recordings leave it
/// playing, as no version got another patch from a recording. Record and a
/// recording ask no plug-in for its settings, so none can delay them.
#[test]
fn a_recording_stores_no_patch_and_asks_for_none() {
    let g = serial(Some(FakeInput::Signals));
    let counters = || test_plugins::Vst3Probe::open(&test_plugins::vst3_bundle()).counters();
    for takes in 1..=2 {
        let d = doc(8, false, true);
        let (s, _) = with_vst3(&g, &d, &format!("takes {takes}"));
        s.rename_sequence(d.seq.0, "First".into()).unwrap();
        let before = counters();
        for take in 1..=takes {
            pick_patch(take);
            ticks(&s);
            s.record(d.seq.0, spec()).unwrap();
            hear(&s, 4_800);
            pick_patch(take);
            ticks(&s);
            s.stop().unwrap();
            ticks(&s);
        }
        pick_patch(3);
        ticks(&s);
        for undo in [true, true, false, false] {
            if undo {
                s.undo().unwrap();
            } else {
                s.redo().unwrap();
            }
            ticks(&s);
            let now = counters();
            assert_eq!(now.controller_set_states, before.controller_set_states);
            assert_eq!(now.controller_get_states, before.controller_get_states);
        }
        s.close().unwrap();
    }
}

/// Turns the test plug-in's gain, and waits until its processor, and so its
/// settings, have it.
fn turn_gain(s: &Session, slot: u64, value: f64) {
    let id = u64::from(test_plugins::VST3_PARAM_GAIN);
    s.set_param(slot, id, value).unwrap();
    s.commit_params(slot, vec![vizdaw_ffi::ParamValue { id, value }])
        .unwrap();
    let probe = test_plugins::Vst3Probe::open(&test_plugins::vst3_bundle());
    wait_until("the knob's value", || {
        s.idle().unwrap();
        let got = probe.counters().param_in(test_plugins::VST3_PARAM_GAIN);
        got.is_some_and(|v| (v - gain_norm(value)).abs() < 1e-4)
    });
    ticks(s);
}

fn gain_norm(db: f64) -> f64 {
    (db + 60.0) / 72.0
}

fn gain(s: &Session, slot: u64) -> f64 {
    let id = u64::from(test_plugins::VST3_PARAM_GAIN);
    let rows = s.params(slot).unwrap();
    let value = rows.iter().find(|p| p.id == id).unwrap().value;
    (value * 100.0).round() / 100.0
}

/// Once a knob of the plug-in was turned as a step of the recording, Undo
/// gives the settings the song had before that step: the old value with the
/// old patch, or with a new one a save stored before the knob.
#[test]
fn undo_of_a_recording_turns_a_knob_back_with_the_patch_it_had() {
    let g = serial(Some(FakeInput::Signals));
    let old = 5;
    // Whether the song had the new patch before the knob's step.
    let orders = [
        (["knob", "patch", ""], false),
        (["patch", "knob", ""], false),
        (["knob", "save", "patch"], false),
        (["patch", "save", "knob"], true),
        (["knob and patch", "save", ""], false),
        (["knob", "save", ""], false),
    ];
    for removed in [true, false] {
        for (i, (order, stored)) in orders.into_iter().enumerate() {
            let d = doc(8, false, true);
            let (s, slot) = with_vst3(&g, &d, &format!("knob {removed} {i}"));
            let patch = 90 + i as u64;
            pick_patch(old);
            s.play(d.seq.0).unwrap();
            turn_gain(&s, slot, -6.0);
            s.stop().unwrap();
            s.save().unwrap();
            s.record(d.seq.0, spec()).unwrap();
            for what in order {
                if what.starts_with("knob") {
                    turn_gain(&s, slot, -30.0);
                }
                if what.ends_with("patch") {
                    pick_patch(patch);
                    ticks(&s);
                }
                if what == "save" {
                    s.save().unwrap();
                }
            }
            if removed {
                s.remove_insert(slot).unwrap();
            }
            s.stop().unwrap();
            ticks(&s);
            let (_, before) = given_patch();
            s.undo().unwrap();
            units_live(&s);
            let (now, given) = given_patch();
            if !removed && !order.contains(&"save") {
                // Nothing was stored, so nothing is loaded: the patch, in no
                // version, plays on.
                assert_eq!(given, before, "{order:?}");
            } else {
                assert_eq!(now, if stored { patch } else { old }, "{order:?}");
            }
            assert_eq!(gain(&s, slot), -6.0, "{order:?}");
            s.close().unwrap();
        }
    }
}

/// A patch that sets a parameter itself, and the plug-in only says that
/// something changed, over a knob the song has as a step since its last
/// save: Undo gives one sound or the other, never a mixture.
#[test]
fn undo_of_a_recording_never_mixes_two_patches() {
    let g = serial(Some(FakeInput::Signals));
    for (i, (knob, want)) in [(false, (4, -20.0)), (true, (2, -6.0))]
        .into_iter()
        .enumerate()
    {
        let d = doc(8, false, true);
        let (s, slot) = with_vst3(&g, &d, &format!("mix {i}"));
        pick_patch(2);
        ticks(&s);
        s.save().unwrap();
        s.play(d.seq.0).unwrap();
        turn_gain(&s, slot, -6.0);
        s.stop().unwrap();
        s.record(d.seq.0, spec()).unwrap();
        hear(&s, 4_800);
        s.rename_sequence(d.seq.0, "Renamed".into()).unwrap();
        if knob {
            turn_gain(&s, slot, -30.0);
        }
        test_plugins::Vst3Probe::open(&test_plugins::vst3_bundle()).pick_gain(gain_norm(-20.0));
        pick_patch(4);
        ticks(&s);
        s.remove_insert(slot).unwrap();
        s.stop().unwrap();
        ticks(&s);
        for _ in 0..2 {
            s.undo().unwrap();
            units_live(&s);
            assert_eq!((given_patch().0, gain(&s, slot)), want, "knob {knob}");
            s.redo().unwrap();
            ticks(&s);
        }
        s.close().unwrap();
    }
}

/// Two recordings, a patch picked in each: Undo of the second, in which the
/// plug-in was removed, gives the second one.
#[test]
fn undo_of_the_second_recording_gives_its_patch() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let (s, slot) = with_vst3(&g, &d, "second");
    for patch in [31, 32] {
        s.record(d.seq.0, spec()).unwrap();
        hear(&s, 4_800);
        s.rename_sequence(d.seq.0, format!("Take {patch}")).unwrap();
        pick_patch(patch);
        ticks(&s);
        if patch == 32 {
            s.remove_insert(slot).unwrap();
        }
        s.stop().unwrap();
        ticks(&s);
    }
    s.undo().unwrap();
    units_live(&s);
    assert_eq!(given_patch().0, 32);
    s.close().unwrap();
}

/// Undo and Redo while recording, and then of the recording.
#[test]
fn undo_and_redo_inside_a_recording_keep_the_patch() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let (s, slot) = with_vst3(&g, &d, "inside");
    let here = || s.plugin_slots().unwrap().iter().any(|x| x.id == slot);
    s.record(d.seq.0, spec()).unwrap();
    hear(&s, 4_800);
    s.rename_sequence(d.seq.0, "One".into()).unwrap();
    s.rename_sequence(d.seq.0, "Two".into()).unwrap();
    pick_patch(60);
    ticks(&s);
    s.remove_insert(slot).unwrap();
    ticks(&s);
    s.undo().unwrap();
    units_live(&s);
    assert!(here());
    assert_eq!(given_patch().0, 60);
    s.redo().unwrap();
    ticks(&s);
    assert!(!here());
    // Back to the start of the recording, and forth again.
    for _ in 0..3 {
        s.undo().unwrap();
        units_live(&s);
    }
    assert!(s.undo().is_err(), "not past the recording");
    assert_eq!(given_patch().0, 60);
    for _ in 0..3 {
        s.redo().unwrap();
        ticks(&s);
    }
    s.stop().unwrap();
    ticks(&s);
    comes_back_with(&s, &d, slot, 60);
    s.close().unwrap();
}

/// A bus removed with its plug-in; and a plug-in added while recording,
/// which the version before the recording does not have.
#[test]
fn a_bus_removed_while_recording_comes_back_with_its_plugins_patch() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let (s, first) = with_vst3(&g, &d, "bus");
    s.remove_insert(first).unwrap();
    s.add_bus("Room".into()).unwrap();
    let strips = s.mixer().unwrap().strips;
    let bus = strips.iter().find(|x| x.name == "Room").unwrap().id;
    let slot = add_vst3_to(&s, bus);
    s.record(d.seq.0, spec()).unwrap();
    hear(&s, 4_800);
    s.rename_sequence(d.seq.0, "Renamed".into()).unwrap();
    pick_patch(61);
    ticks(&s);
    s.remove_bus(bus).unwrap();
    s.stop().unwrap();
    ticks(&s);
    comes_back_with(&s, &d, slot, 61);

    s.record(d.seq.0, spec()).unwrap();
    let added = add_vst3(&s);
    pick_patch(62);
    ticks(&s);
    s.remove_insert(added).unwrap();
    s.stop().unwrap();
    ticks(&s);
    s.undo().unwrap();
    ticks(&s);
    assert!(s.plugin_slots().unwrap().iter().all(|x| x.id != added));
    s.close().unwrap();
}

/// A Co-Producer request is one undo step too: a patch the user picks
/// between its calls is not Co-Producer's.
#[test]
fn a_plugin_co_producer_removes_comes_back_with_the_patch_picked_meanwhile() {
    let g = serial(Some(FakeInput::Signals));
    let d = doc(8, false, true);
    let (s, slot) = with_vst3(&g, &d, "request");
    let call = |f: &dyn Fn()| {
        s.co_producer_enter("2026-12-30 10-00".into()).unwrap();
        f();
        s.co_producer_leave();
    };
    s.co_producer_begin("tidy up".into()).unwrap();
    call(&|| {
        s.rename_sequence(d.seq.0, "Tidy".into()).unwrap();
    });
    pick_patch(63);
    ticks(&s);
    call(&|| {
        let slot = vizdaw_ffi::control::ControlArg {
            name: "slot".into(),
            value: vizdaw_ffi::control::ControlValue::Int { value: slot as i64 },
        };
        s.run_mixer("mixer.remove_insert".into(), vec![slot])
            .unwrap();
    });
    s.co_producer_end().unwrap();
    ticks(&s);
    s.undo().unwrap();
    units_live(&s);
    assert!(s.plugin_slots().unwrap().iter().any(|x| x.id == slot));
    assert_eq!(given_patch().0, 63);
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Add Plugin")
    );
    s.close().unwrap();
}

fn add_builtin(s: &Session) {
    let strip = s.mixer().unwrap().strips[0].id;
    let unit = vizdaw_ffi::PluginRefRow {
        format: vizdaw_ffi::PluginFormatTag::Builtin,
        id: "compressor".into(),
        name: "Compressor".into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    };
    s.add_insert(strip, None, unit).unwrap();
    units_live(s);
}

/// The same when the plug-in is given a preset while recording.
#[test]
fn a_preset_loaded_while_recording_does_not_lose_the_patch_before_it() {
    let g = serial(Some(FakeInput::Signals));
    let support = tempfile::tempdir().unwrap();
    vizdaw_ffi::recovery::set_support_dir(support.path().display().to_string()).unwrap();
    let cases = [
        (false, "load"),
        (true, "load"),
        (true, "load, remove"),
        (true, "save, remove"),
    ];
    for (i, (edit, then)) in cases.into_iter().enumerate() {
        let d = doc(8, false, true);
        let (s, slot) = with_vst3(&g, &d, &format!("load {i}"));
        let name = format!("Old {i}");
        let done = s.preset_save(slot, name.clone(), None).unwrap().run();
        s.preset_finish(done).unwrap();
        let patch = 90 + i as u64;
        pick_patch(patch);
        ticks(&s);
        let label = s.snapshot().unwrap().undo_label;
        s.record(d.seq.0, spec()).unwrap();
        if edit {
            s.rename_sequence(d.seq.0, "Renamed".into()).unwrap();
        }
        hear(&s, 4_800);
        if then.starts_with("load") {
            let done = s.preset_load(slot, name, None, None).unwrap().run();
            s.preset_finish(done).unwrap();
            assert_ne!(given_patch().0, patch, "it has the preset");
        } else {
            let done = s.preset_save(slot, "New".into(), None).unwrap().run();
            s.preset_finish(done).unwrap();
        }
        if then.ends_with("remove") {
            s.remove_insert(slot).unwrap();
        }
        s.stop().unwrap();
        ticks(&s);
        s.undo().unwrap();
        units_live(&s);
        assert_eq!(s.snapshot().unwrap().undo_label, label, "one step");
        assert_eq!(given_patch().0, patch, "{edit} {then}");
        s.close().unwrap();
    }
}
