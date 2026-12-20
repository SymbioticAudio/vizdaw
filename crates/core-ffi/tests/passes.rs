//! Placing a recording (plan 5c Task 7; sub-project 5 spec §6.3–§6.5):
//! input files become regions at the timeline frame that was heard when
//! they were captured (device delay and graph latency taken off), pre-roll
//! stays as region handles, punch and loop ranges cut what is kept, loop
//! passes become takes (discarded ones dropped), and MIDI lands where it
//! was played with replace clearing only the recorded range.

use core_engine::fixtures::{Builder, Q};
use core_engine::input_fx::{LiveMsg, RecordQuantize};
use core_engine::midi1::Midi1Msg;
use core_engine::record::{Mark, RecordedMidi};
use core_engine::schedule::TempoTable;
use core_model::command::{RecordPass, RecordedMedia};
use core_model::document::Document;
use core_model::event::EventBody;
use core_model::ids::{LaneId, SeqId};
use core_model::time::Tick;
use vizdaw_ffi::passes::{AudioTake, Captured, PassFate, RecordRange, decide, plan};

/// 120 BPM at 48 kHz: one beat (Q ticks) is 24 000 frames.
const BEAT: u64 = 24_000;

struct Doc {
    doc: Document,
    seq: SeqId,
    keys: LaneId,
    mic: LaneId,
}

fn doc(bpm: Option<u32>) -> Doc {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("Song", "Keys", Some(synth)).unwrap();
    // An old note at beat 2 and a CC at beat 6.
    b.notes(seq, keys, &[(2 * Q, 40, 0x8000, Q)]).unwrap();
    let mic = b.lane(seq, "Mic", None).unwrap();
    if let Some(bpm) = bpm {
        b.tempo(seq, &[(0, bpm, false)]).unwrap();
    }
    Doc {
        doc: b.finish(),
        seq,
        keys,
        mic,
    }
}

fn file(frames: u64) -> RecordedMedia {
    RecordedMedia {
        path: "Media/Recorded/Mic 2026-10-20 120000.caf".into(),
        sample_rate: 48_000,
        channels: 1,
        length_frames: frames,
        content_hash: "cd".repeat(32),
        name: "Mic 2026-10-20 120000".into(),
        pass: 1,
    }
}

fn mark(run: u64, frame: u64, wrap: bool) -> Mark {
    Mark {
        run,
        frame,
        wrap,
        latency: 0,
    }
}

struct Case<'a> {
    marks: Vec<Mark>,
    end_run: u64,
    /// Added to every mark's latency: the graph latency through the whole
    /// recording.
    latency: u64,
    input_delay: i64,
    range: RecordRange,
    looped: bool,
    replace: bool,
    takes: bool,
    fates: Vec<PassFate>,
    audio: Vec<AudioTake>,
    midi: Vec<RecordedMidi>,
    midi_lanes: Vec<LaneId>,
    d: &'a Doc,
}

impl<'a> Case<'a> {
    fn new(d: &'a Doc, start: u64) -> Case<'a> {
        Case {
            marks: vec![mark(0, start, false)],
            end_run: 4 * BEAT,
            latency: 0,
            input_delay: 0,
            range: RecordRange { start, end: None },
            looped: false,
            replace: true,
            takes: true,
            fates: Vec::new(),
            audio: Vec::new(),
            midi: Vec::new(),
            midi_lanes: Vec::new(),
            d,
        }
    }

    fn run(&self) -> Option<RecordPass> {
        let marks: Vec<Mark> = self
            .marks
            .iter()
            .map(|m| Mark {
                latency: m.latency + self.latency,
                ..*m
            })
            .collect();
        plan(&Captured {
            doc: &self.d.doc,
            seq: self.d.seq,
            marks: &marks,
            end_run: self.end_run,
            input_delay: self.input_delay,
            range: self.range,
            looped: self.looped,
            replace: self.replace,
            passes_as_takes: self.takes,
            fates: &self.fates,
            audio: &self.audio,
            midi_lanes: &self.midi_lanes,
            midi: &self.midi,
            with_gaps: false,
        })
        .unwrap()
    }
}

/// `(tick, source_offset, length)` of every region in the pass's active
/// content of lane `lane`.
fn active_regions(p: &RecordPass, lane: LaneId) -> Vec<(i64, u64, u64)> {
    p.lanes
        .iter()
        .filter(|l| l.lane == lane)
        .flat_map(|l| l.active.regions.iter())
        .map(|r| (r.tick.0, r.source_offset, r.length))
        .collect()
}

fn audio_case(d: &Doc, start: u64, frames: u64) -> Case<'_> {
    let mut c = Case::new(d, start);
    c.end_run = frames;
    c.audio = vec![AudioTake {
        lane: d.mic,
        media: file(frames),
        return_frames: 0,
    }];
    c
}

#[test]
fn a_take_lands_where_it_was_heard_from_the_record_start() {
    let d = doc(None);
    let c = audio_case(&d, 2 * BEAT, 4 * BEAT);
    let p = c.run().unwrap();
    assert_eq!(p.media.len(), 1);
    assert_eq!(active_regions(&p, d.mic), vec![(2 * Q, 0, 4 * BEAT)]);
    assert!(
        p.lanes.iter().all(|l| l.takes.is_empty()),
        "no takes without a loop"
    );
}

#[test]
fn the_device_delay_and_graph_latency_come_off_the_file() {
    let d = doc(None);
    let mut c = audio_case(&d, 2 * BEAT, 4 * BEAT);
    c.latency = 512;
    c.input_delay = 300;
    let p = c.run().unwrap();
    // File frame 812 was captured while the record start was heard.
    assert_eq!(
        active_regions(&p, d.mic),
        vec![(2 * Q, 812, 4 * BEAT - 812)]
    );
}

#[test]
fn pre_roll_is_kept_as_a_handle_and_punch_cuts_the_rest() {
    let d = doc(None);
    // Playing from beat 1, recording from beat 2: the first beat of the
    // file is a handle before the region.
    let mut c = audio_case(&d, BEAT, 5 * BEAT);
    c.marks = vec![mark(0, 0, false)];
    let p = c.run().unwrap();
    assert_eq!(active_regions(&p, d.mic), vec![(Q, BEAT, 4 * BEAT)]);
    // Punch beats 3–4: only that much, the rest of the file as handles.
    c.range = RecordRange {
        start: 2 * BEAT,
        end: Some(4 * BEAT),
    };
    let p = c.run().unwrap();
    assert_eq!(active_regions(&p, d.mic), vec![(2 * Q, 2 * BEAT, 2 * BEAT)]);
    // A punch the playback never reached records nothing.
    c.range = RecordRange {
        start: 9 * BEAT,
        end: Some(10 * BEAT),
    };
    assert_eq!(c.run(), None);
}

#[test]
fn loop_passes_become_takes_and_discarded_ones_are_dropped() {
    let d = doc(None);
    let len = 2 * BEAT;
    let mut c = audio_case(&d, BEAT, 3 * len);
    c.looped = true;
    c.range = RecordRange {
        start: BEAT,
        end: Some(BEAT + len),
    };
    c.marks = vec![
        mark(0, BEAT, false),
        mark(len, BEAT, true),
        mark(2 * len, BEAT, true),
    ];
    let p = c.run().unwrap();
    let l = p.lanes.iter().find(|l| l.lane == d.mic).unwrap();
    let names: Vec<&str> = l.takes.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["Take 2", "Take 3", "Take 4"]);
    let offsets: Vec<u64> = l
        .takes
        .iter()
        .map(|(_, t)| t.regions[0].source_offset)
        .collect();
    assert_eq!(offsets, vec![0, len, 2 * len]);
    assert!(l.takes.iter().all(|(_, t)| t.regions[0].tick == Tick(Q)));
    // Keep after pass 1, discard after pass 2: passes 1 and 3 stay.
    let mut fates = Vec::new();
    decide(&mut fates, 1, true);
    decide(&mut fates, 2, false);
    assert_eq!(fates, vec![PassFate::Kept, PassFate::Discarded]);
    c.fates = fates;
    let p = c.run().unwrap();
    let l = p.lanes.iter().find(|l| l.lane == d.mic).unwrap();
    let offsets: Vec<u64> = l
        .takes
        .iter()
        .map(|(_, t)| t.regions[0].source_offset)
        .collect();
    assert_eq!(offsets, vec![0, 2 * len]);
    assert_eq!(l.takes[1].0, "Take 3");
    // Every pass discarded: nothing to apply.
    c.fates = vec![PassFate::Discarded; 3];
    assert_eq!(c.run(), None);
}

#[test]
fn keep_protects_and_discard_drops_since_the_last_keep() {
    let mut f = Vec::new();
    decide(&mut f, 2, false);
    assert_eq!(f, vec![PassFate::Discarded; 2]);
    decide(&mut f, 3, true);
    assert_eq!(f[2], PassFate::Kept);
    decide(&mut f, 5, false);
    assert_eq!(
        f,
        vec![
            PassFate::Discarded,
            PassFate::Discarded,
            PassFate::Kept,
            PassFate::Discarded,
            PassFate::Discarded
        ]
    );
    // A pass playing when nothing completed is untouched.
    let mut g = Vec::new();
    decide(&mut g, 0, false);
    assert!(g.is_empty());
}

fn on(pitch: u8, vel: u8) -> Midi1Msg {
    Midi1Msg::three(0x90, pitch, vel)
}

fn off(pitch: u8) -> Midi1Msg {
    Midi1Msg::three(0x80, pitch, 64)
}

fn midi(lane: LaneId, run: i64, msg: Midi1Msg) -> RecordedMidi {
    RecordedMidi {
        lane,
        run,
        msg: LiveMsg::from_midi1(msg),
        quantize: None,
    }
}

#[test]
fn midi_lands_where_it_was_played_and_replace_clears_the_range() {
    let d = doc(None);
    let mut c = Case::new(&d, 2 * BEAT);
    // Four beats were heard: the output ran on by the latency.
    c.end_run = 4 * BEAT + 256;
    c.latency = 256;
    c.midi_lanes = vec![d.keys];
    let r = |beats: f64| (beats * BEAT as f64) as i64 + 256;
    c.midi = vec![
        // Before the record start (pre-roll): dropped.
        midi(d.keys, r(-0.5), on(50, 100)),
        midi(d.keys, r(0.0), on(60, 127)),
        midi(d.keys, r(0.5), off(60)),
        midi(d.keys, r(1.0), Midi1Msg::three(0xB0, 1, 64)),
        // Held at Stop: it ends at the end of what was recorded.
        midi(d.keys, r(3.0), on(62, 1)),
    ];
    let p = c.run().unwrap();
    let l = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    // Replace: the recorded range, from the record start to Stop.
    assert_eq!(l.clear, vec![(Tick(2 * Q), Tick(6 * Q))]);
    let got: Vec<(i64, String)> = l
        .active
        .events
        .iter()
        .map(|e| {
            let what = match &e.body {
                EventBody::Note {
                    pitch,
                    velocity,
                    release_velocity,
                    duration,
                    ..
                } => format!("note {pitch} {velocity} {release_velocity} {}", duration.0),
                EventBody::Cc { index, value } => format!("cc {index} {value:#x}"),
                other => format!("{other:?}"),
            };
            (e.tick.0, what)
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (2 * Q, format!("note 60 65535 32768 {}", Q / 2)),
            (3 * Q, "cc 1 0x80000000".to_string()),
            (5 * Q, format!("note 62 512 0 {Q}")),
        ]
    );
    // Overdub clears nothing.
    c.replace = false;
    let p = c.run().unwrap();
    assert!(p.lanes[0].clear.is_empty());
    // Replace with nothing played still clears the range.
    c.replace = true;
    c.midi.clear();
    let p = c.run().unwrap();
    assert_eq!(p.lanes[0].clear, vec![(Tick(2 * Q), Tick(6 * Q))]);
    assert!(p.lanes[0].active.events.is_empty());
}

#[test]
fn midi_loop_passes_make_takes_or_merge() {
    let d = doc(None);
    let len = 2 * BEAT;
    let mut c = Case::new(&d, 0);
    c.looped = true;
    c.end_run = 2 * len;
    c.range = RecordRange {
        start: 0,
        end: Some(len),
    };
    c.marks = vec![mark(0, 0, false), mark(len, 0, true)];
    c.midi_lanes = vec![d.keys];
    let half = (BEAT / 2) as i64;
    c.midi = vec![
        midi(d.keys, half, on(60, 100)),
        midi(d.keys, 2 * half, off(60)),
        // In pass 2, at the same place in the loop.
        midi(d.keys, len as i64 + half, on(64, 100)),
        midi(d.keys, len as i64 + 2 * half, off(64)),
    ];
    let p = c.run().unwrap();
    let l = &p.lanes[0];
    assert_eq!(l.takes.len(), 2);
    let pitch = |e: &core_model::event::EventSpec| match e.body {
        EventBody::Note { pitch, .. } => pitch,
        _ => 0,
    };
    assert_eq!(pitch(&l.takes[0].1.events[0]), 60);
    assert_eq!(pitch(&l.takes[1].1.events[0]), 64);
    assert_eq!(l.takes[1].1.events[0].tick, Tick(Q / 2));
    // Without passes as takes, MIDI passes merge into the active take.
    c.takes = false;
    let p = c.run().unwrap();
    let l = &p.lanes[0];
    assert!(l.takes.is_empty());
    let pitches: Vec<u8> = l.active.events.iter().map(pitch).collect();
    assert_eq!(pitches, vec![60, 64]);
}

#[test]
fn a_region_on_an_awkward_tempo_still_lands_on_its_frame() {
    // 97 BPM: frames per tick are not whole.
    let d = doc(Some(97));
    let start = 12_345;
    let mut c = audio_case(&d, start, 100_000);
    c.input_delay = 77;
    let p = c.run().unwrap();
    let (tick, offset, length) = active_regions(&p, d.mic)[0];
    let seq = d.doc.sequence(d.seq).unwrap();
    let t = TempoTable::build(&seq.tempo, Tick(0), 48_000.0);
    let at = t.tick_to_frame(Tick(tick));
    // File frame `offset` plays at frame `at`: the same pairing the
    // capture had (frame `start` ↔ file frame 77).
    assert_eq!(at as i64 - offset as i64, start as i64 - 77);
    assert!(at.abs_diff(start) <= 2, "{at} {start}");
    assert_eq!(offset + length, 100_000);
}

#[test]
fn nothing_armed_or_recorded_is_no_pass() {
    let d = doc(None);
    let c = Case::new(&d, 0);
    assert_eq!(c.run(), None);
    let mut c = Case::new(&d, 0);
    c.marks.clear();
    c.audio = vec![AudioTake {
        lane: d.mic,
        media: file(1000),
        return_frames: 0,
    }];
    assert_eq!(c.run(), None, "no marks: the transport never rolled");
}

/// The `(frame, source_offset, length)` of lane `lane`'s active regions,
/// in timeline frames at 120 BPM.
fn active_frames(p: &RecordPass, lane: LaneId, d: &Doc) -> Vec<(u64, u64, u64)> {
    let seq = d.doc.sequence(d.seq).unwrap();
    let t = TempoTable::build(&seq.tempo, Tick(0), 48_000.0);
    active_regions(p, lane)
        .into_iter()
        .map(|(tick, off, len)| (t.tick_to_frame(Tick(tick)), off, len))
        .collect()
}

fn assert_no_overlap(regions: &[(u64, u64, u64)]) {
    for w in regions.windows(2) {
        assert!(
            w[0].0 + w[0].2 <= w[1].0,
            "regions overlap on the timeline: {regions:?}"
        );
    }
}

#[test]
fn an_xrun_cuts_the_region_where_the_transport_stood_still() {
    // Pre-flight M1 with Task 5's xrun: 256 frames played from 500, an
    // 8192-frame block the transport did not advance through, then 256
    // more from 756.
    let d = doc(None);
    let frames = 256 + 8192 + 256;
    let mut c = audio_case(&d, 500, frames);
    c.marks = vec![mark(0, 500, false), mark(256 + 8192, 756, false)];
    let p = c.run().unwrap();
    let got = active_frames(&p, d.mic, &d);
    assert_no_overlap(&got);
    assert_eq!(got, vec![(500, 0, 256), (756, 256 + 8192, 256)]);
}

#[test]
fn a_one_frame_resync_keeps_one_region() {
    // Pre-flight M1: a schedule swap moves the frame by one either way.
    let d = doc(None);
    for nudge in [1i64, -1] {
        let mut c = audio_case(&d, 2 * BEAT, 4 * BEAT);
        let at = (3 * BEAT) as i64 + nudge;
        c.marks = vec![mark(0, 2 * BEAT, false), mark(BEAT, at as u64, false)];
        let p = c.run().unwrap();
        let got = active_regions(&p, d.mic);
        assert_eq!(got.len(), 1, "nudge {nudge}: {got:?}");
        assert_eq!(got[0].0, 2 * Q);
        assert_eq!(got[0].1, 0);
        // The file plays on, one frame early or late.
        assert!(got[0].2.abs_diff(4 * BEAT) <= 1, "nudge {nudge}: {got:?}");
    }
}

#[test]
fn a_stop_and_resume_cuts_the_region() {
    // A stop at run 2 beats (at the stop's frame), then a resume from beat
    // 1: the same run, a new frame (Task 5).
    let d = doc(None);
    let mut c = audio_case(&d, BEAT, 4 * BEAT);
    c.marks = vec![
        mark(0, BEAT, false),
        mark(2 * BEAT, 3 * BEAT, false),
        mark(2 * BEAT, BEAT, false),
    ];
    // The resumed pass replays beats 1–3: it replaces what the first one
    // recorded there (review m1: never two regions over each other).
    let p = c.run().unwrap();
    let got = active_frames(&p, d.mic, &d);
    assert_no_overlap(&got);
    assert_eq!(got, vec![(BEAT, 2 * BEAT, 2 * BEAT)]);
    // Resumed where it stopped: one region, the file plays on.
    c.marks[2] = mark(2 * BEAT, 3 * BEAT, false);
    let p = c.run().unwrap();
    assert_eq!(active_frames(&p, d.mic, &d), vec![(BEAT, 0, 4 * BEAT)]);
    // Resumed after a jump forward: two regions, apart.
    c.marks[2] = mark(2 * BEAT, 5 * BEAT, false);
    let p = c.run().unwrap();
    assert_eq!(
        active_frames(&p, d.mic, &d),
        vec![(BEAT, 0, 2 * BEAT), (5 * BEAT, 2 * BEAT, 2 * BEAT)]
    );
}

#[test]
fn a_region_never_starts_before_the_punch_in() {
    // Review m3: a punch-in between two ticks rounds the region's tick up.
    let d = doc(None);
    let seq = d.doc.sequence(d.seq).unwrap();
    let t = TempoTable::build(&seq.tempo, Tick(0), 48_000.0);
    for s in 2 * BEAT..2 * BEAT + 8 {
        let mut c = audio_case(&d, 0, 4 * BEAT);
        c.marks = vec![mark(0, 0, false)];
        c.range = RecordRange {
            start: s,
            end: Some(3 * BEAT),
        };
        let p = c.run().unwrap();
        let (tick, offset, length) = active_regions(&p, d.mic)[0];
        let at = t.tick_to_frame(Tick(tick));
        assert!(at >= s, "punch-in {s}: region at {at}");
        // Still the capture's pairing: file frame f was heard at frame f.
        assert_eq!(at, offset, "punch-in {s}");
        assert_eq!(offset + length, 3 * BEAT, "punch-in {s}");
    }
}

#[test]
fn a_stop_mark_at_the_song_end_ends_the_region_there() {
    // Pre-flight M2: the transport stopped at the song end (beat 4); the
    // run stopped growing there, and nothing plays after the stop mark.
    let d = doc(None);
    let mut c = audio_case(&d, 2 * BEAT, 2 * BEAT);
    c.marks = vec![mark(0, 2 * BEAT, false), mark(2 * BEAT, 4 * BEAT, false)];
    c.end_run = 2 * BEAT;
    c.midi_lanes = vec![d.keys];
    c.midi = vec![midi(d.keys, BEAT as i64, on(60, 100))];
    let p = c.run().unwrap();
    assert_eq!(active_regions(&p, d.mic), vec![(2 * Q, 0, 2 * BEAT)]);
    let l = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    assert_eq!(l.clear, vec![(Tick(2 * Q), Tick(4 * Q))]);
    // Held at the stop: it ends at the song end.
    assert_eq!(l.active.events.len(), 1);
    assert_eq!(l.active.events[0].tick, Tick(3 * Q));
    match l.active.events[0].body {
        EventBody::Note { duration, .. } => assert_eq!(duration, Tick(Q)),
        ref other => panic!("{other:?}"),
    }
}

fn take_names(p: &RecordPass, lane: LaneId) -> Vec<String> {
    p.lanes
        .iter()
        .filter(|l| l.lane == lane)
        .flat_map(|l| l.takes.iter().map(|(n, _)| n.clone()))
        .collect()
}

/// A loop of two beats from beat 1, played once and then `tail` frames of
/// a second pass.
fn sliver_case(d: &Doc, tail: u64) -> Case<'_> {
    let len = 2 * BEAT;
    let mut c = audio_case(d, BEAT, len + tail);
    c.looped = true;
    c.range = RecordRange {
        start: BEAT,
        end: Some(BEAT + len),
    };
    c.marks = vec![mark(0, BEAT, false), mark(len, BEAT, true)];
    c.midi_lanes = vec![d.keys];
    c
}

#[test]
fn a_short_pass_after_a_wrap_is_no_take() {
    // Pre-flight M3 (Ruling): Stop 100 frames after a wrap.
    let d = doc(None);
    let mut c = sliver_case(&d, 100);
    let p = c.run().unwrap();
    assert_eq!(take_names(&p, d.mic), vec!["Take 2"]);
    assert_eq!(take_names(&p, d.keys), vec!["Take 2"]);
    // A fate the caller set to Kept keeps it.
    c.fates = vec![PassFate::Undecided, PassFate::Kept];
    let p = c.run().unwrap();
    assert_eq!(take_names(&p, d.mic), vec!["Take 2", "Take 3"]);
    // A whole beat is a pass.
    let mut c = sliver_case(&d, BEAT);
    let p = c.run().unwrap();
    assert_eq!(take_names(&p, d.mic), vec!["Take 2", "Take 3"]);
    // The pass before it discarded: the short one is all there is, kept.
    c = sliver_case(&d, 100);
    c.fates = vec![PassFate::Discarded];
    let p = c.run().unwrap();
    assert_eq!(take_names(&p, d.mic), vec!["Take 2"]);
    assert_eq!(p.lanes[0].takes.len(), 1);
    let take = &p.lanes.iter().find(|l| l.lane == d.mic).unwrap().takes[0].1;
    assert_eq!(take.regions[0].source_offset, 2 * BEAT);
}

#[test]
fn an_only_pass_under_a_beat_is_kept() {
    // Review I1: loop recording stopped within a beat of its start.
    let d = doc(None);
    let mut c = audio_case(&d, BEAT, 100);
    c.looped = true;
    c.range = RecordRange {
        start: BEAT,
        end: Some(3 * BEAT),
    };
    c.midi_lanes = vec![d.keys];
    c.midi = vec![midi(d.keys, 10, on(60, 100))];
    let p = c.run().unwrap();
    assert_eq!(take_names(&p, d.mic), vec!["Take 2"]);
    assert_eq!(take_names(&p, d.keys), vec!["Take 2"]);
    assert_eq!(p.media.len(), 1, "the file is referenced");
    let keys = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    assert_eq!(keys.takes[0].1.events.len(), 1);
}

#[test]
fn merged_midi_keeps_what_was_played_after_the_last_wrap() {
    // Review I1: without passes as takes nothing becomes a take, so the
    // short last pass's MIDI stays (audio still makes takes, and drops it).
    let d = doc(None);
    let mut c = sliver_case(&d, 100);
    c.takes = false;
    let len = (2 * BEAT) as i64;
    c.midi = vec![
        midi(d.keys, 10, on(60, 100)),
        midi(d.keys, 20, off(60)),
        midi(d.keys, len + 10, on(64, 100)),
        midi(d.keys, len + 20, off(64)),
    ];
    let p = c.run().unwrap();
    let keys = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    assert!(keys.takes.is_empty());
    let pitches: Vec<u8> = keys
        .active
        .events
        .iter()
        .map(|e| match e.body {
            EventBody::Note { pitch, .. } => pitch,
            _ => 0,
        })
        .collect();
    assert_eq!(pitches, vec![60, 64]);
    // Replace clears the short pass's window too.
    assert_eq!(keys.clear.len(), 2, "{:?}", keys.clear);
    assert_eq!(take_names(&p, d.mic), vec!["Take 2"]);
}

#[test]
fn the_short_pass_rule_is_decided_per_lane() {
    // Re-review I1: a MIDI lane silent through pass 0 (a count-in) with one
    // note just after the wrap keeps that note's pass, while a lane that
    // recorded in pass 0 still drops the sliver.
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("Song", "Keys", Some(synth)).unwrap();
    let pads = b.lane(seq, "Pads", Some(synth)).unwrap();
    let mic = b.lane(seq, "Mic", None).unwrap();
    let d = Doc {
        doc: b.finish(),
        seq,
        keys,
        mic,
    };
    let mut c = sliver_case(&d, 100);
    let len = (2 * BEAT) as i64;
    c.midi_lanes = vec![keys, pads];
    c.midi = vec![
        midi(pads, 10, on(48, 100)),
        midi(pads, 20, off(48)),
        midi(keys, len + 10, on(60, 100)),
    ];
    let p = c.run().unwrap();
    let lane = |id: LaneId| p.lanes.iter().find(|l| l.lane == id).unwrap();
    let k = lane(keys);
    assert_eq!(k.takes.len(), 2, "{:?}", k.takes);
    assert!(k.takes[0].1.events.is_empty());
    assert_eq!(k.takes[1].1.events.len(), 1, "the note is kept");
    assert_eq!(lane(pads).takes.len(), 1);
    assert_eq!(lane(pads).takes[0].1.events.len(), 1);
    assert_eq!(take_names(&p, mic).len(), 1, "audio recorded in pass 0");
}

#[test]
fn a_lone_controller_in_pass_0_does_not_stand_in_for_a_note() {
    // Re-review 2 m5: a sustain pedal resting through the count-in is no
    // take; the note just after the wrap is kept.
    let d = doc(None);
    let mut c = sliver_case(&d, 100);
    c.audio.clear();
    let len = (2 * BEAT) as i64;
    c.midi = vec![
        midi(d.keys, 10, Midi1Msg::three(0xB0, 64, 127)),
        midi(d.keys, len + 10, on(60, 100)),
    ];
    let p = c.run().unwrap();
    let k = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    assert_eq!(k.takes.len(), 2, "{:?}", k.takes);
    assert_eq!(k.takes[1].1.events.len(), 1, "the note is kept");
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    /// Whatever the marks, delays and ranges: every region lies inside
    /// its file and starts inside the record range.
    #[test]
    fn regions_stay_inside_their_file_and_range(
        len in 1_000u64..50_000,
        passes in 1u64..5,
        delay in -500i64..2_000,
        latency in 0u64..1_024,
        start in 0u64..60_000,
        span in proptest::option::of(1u64..60_000),
        looped in proptest::bool::ANY,
    ) {
        let d = doc(None);
        let frames = passes * len;
        let mut c = audio_case(&d, start, frames);
        c.looped = looped;
        c.latency = latency;
        c.input_delay = delay;
        c.end_run = frames;
        c.range = RecordRange { start, end: span.map(|s| start + s) };
        c.marks = (0..passes).map(|k| mark(k * len, start, k > 0)).collect();
        if let Some(p) = c.run() {
            for l in &p.lanes {
                let all = l.active.regions.iter().chain(l.takes.iter().flat_map(|(_, t)| t.regions.iter()));
                for r in all {
                    proptest::prop_assert!(r.length > 0);
                    proptest::prop_assert!(r.source_offset + r.length <= frames);
                    proptest::prop_assert!(r.tick.0 >= 0);
                }
            }
        }
    }
}

/// Task 6 review M3 (carried to Task 10): the engine records a message
/// taken in the block whose sequence end falls at offset 0 (its live MIDI
/// runs before the block's `Step::End`), stamped at or after the stop
/// mark's run, where the run froze. Nothing plays after the stop: what
/// was heard at or after the song end is dropped, so nothing lands there;
/// with graph latency the output heard then was still the song's last
/// frames, and what was played against them stays.
#[test]
fn midi_stamped_at_or_after_the_song_end_is_dropped() {
    let d = doc(None);
    for latency in [0u64, 64] {
        let mut c = Case::new(&d, 2 * BEAT);
        // Stopped at the song end (beat 4) at run 2 beats; the run froze.
        c.marks = vec![mark(0, 2 * BEAT, false), mark(2 * BEAT, 4 * BEAT, false)];
        c.end_run = 2 * BEAT;
        c.latency = latency;
        c.midi_lanes = vec![d.keys];
        let end = (2 * BEAT) as i64;
        c.midi = vec![
            // Played at beat 3 as heard (output run + latency).
            midi(d.keys, BEAT as i64 + latency as i64, on(60, 100)),
            midi(d.keys, BEAT as i64 + latency as i64 + 100, off(60)),
            // Taken by the end block: offset 0, 10 and 100.
            midi(d.keys, end, on(61, 100)),
            midi(d.keys, end + 10, Midi1Msg::three(0xB0, 64, 127)),
            midi(d.keys, end + 100, on(62, 100)),
        ];
        let p = c.run().unwrap();
        let k = p.lanes.iter().find(|x| x.lane == d.keys).unwrap();
        let ticks: Vec<i64> = k.active.events.iter().map(|e| e.tick.0).collect();
        assert!(
            ticks.iter().all(|t| *t < 4 * Q),
            "latency {latency}: {ticks:?}"
        );
        let want = if latency == 0 { 1 } else { 3 };
        assert_eq!(ticks.len(), want, "latency {latency}: {ticks:?}");
        assert_eq!(ticks[0], 3 * Q);
    }
}

fn latent(run: u64, frame: u64, latency: u64) -> Mark {
    Mark {
        run,
        frame,
        wrap: false,
        latency,
    }
}

/// Final review I1: the graph latency rose from 0 to 4 800 frames at
/// run 2 beats (a latent plugin came in). What follows is placed with
/// the new latency: the audio after the change starts where the new
/// graph was first heard, and a note played while its delay filled lands
/// where the next piece starts.
#[test]
fn a_latency_rise_places_what_follows_with_the_new_latency() {
    let d = doc(None);
    let mut c = audio_case(&d, 0, 8 * BEAT);
    c.marks = vec![latent(0, 0, 0), latent(2 * BEAT, 2 * BEAT, 4800)];
    c.midi_lanes = vec![d.keys];
    let b = BEAT as i64;
    c.midi = vec![
        midi(d.keys, b, on(60, 100)),
        midi(d.keys, b + 100, off(60)),
        // In the gap the rise opened: lands at the next start.
        midi(d.keys, 2 * b + 1000, on(61, 100)),
        midi(d.keys, 2 * b + 2000, off(61)),
        // Played at beat 4 as heard.
        midi(d.keys, 4 * b + 4800, on(62, 100)),
        midi(d.keys, 4 * b + 4900, off(62)),
    ];
    let p = c.run().unwrap();
    assert_eq!(
        active_regions(&p, d.mic),
        vec![(0, 0, 2 * BEAT), (2 * Q, 2 * BEAT + 4800, 6 * BEAT - 4800)]
    );
    let k = p.lanes.iter().find(|x| x.lane == d.keys).unwrap();
    let ticks: Vec<i64> = k.active.events.iter().map(|e| e.tick.0).collect();
    assert_eq!(ticks, vec![Q, 2 * Q, 4 * Q]);
}

/// Final review I1: the latency fell from 4 800 frames to 0 at run 2
/// beats (a latent plugin was removed). The new graph is heard over the
/// old one's tail, so the timeline in that tail was never heard; what
/// follows is placed with no latency.
#[test]
fn a_latency_fall_places_what_follows_with_the_new_latency() {
    let d = doc(None);
    let mut c = audio_case(&d, 0, 8 * BEAT);
    c.marks = vec![latent(0, 0, 4800), latent(2 * BEAT, 2 * BEAT, 0)];
    c.midi_lanes = vec![d.keys];
    let b = BEAT as i64;
    c.midi = vec![
        midi(d.keys, b + 4800, on(60, 100)),
        midi(d.keys, b + 4900, off(60)),
        // Heard over the old tail: the new graph's.
        midi(d.keys, 2 * b + 1200, on(61, 100)),
        midi(d.keys, 2 * b + 1300, off(61)),
        midi(d.keys, 4 * b, on(62, 100)),
        midi(d.keys, 4 * b + 100, off(62)),
    ];
    let p = c.run().unwrap();
    assert_eq!(
        active_regions(&p, d.mic),
        vec![(0, 4800, 2 * BEAT - 4800), (2 * Q, 2 * BEAT, 6 * BEAT)]
    );
    let k = p.lanes.iter().find(|x| x.lane == d.keys).unwrap();
    let ticks: Vec<i64> = k.active.events.iter().map(|e| e.tick.0).collect();
    assert_eq!(ticks, vec![Q, 2 * Q + 1200 * Q / BEAT as i64, 4 * Q]);
}

/// 5c final review carry (plan 5c-2 Ruling 13): a schedule-only resync
/// landed less than the latency fall before it, so two older pieces are
/// heard past the new piece's start. Both are cut there: MIDI played after
/// the fall lands with the new latency, and no file frame is placed twice.
#[test]
fn a_latency_fall_cuts_every_piece_it_is_heard_over() {
    let d = doc(None);
    let mut c = audio_case(&d, 0, 8 * BEAT);
    let b = BEAT as i64;
    c.marks = vec![
        latent(0, 0, 4800),
        // An edit recompiled the schedule; 1000 frames later the latent
        // plugin went.
        latent(2 * BEAT, 2 * BEAT, 4800),
        latent(2 * BEAT + 1000, 2 * BEAT + 1000, 0),
    ];
    c.midi_lanes = vec![d.keys];
    c.midi = vec![
        midi(d.keys, b + 4800, on(60, 100)),
        midi(d.keys, b + 4900, off(60)),
        // Heard over both older tails: the new graph's.
        midi(d.keys, 2 * b + 2000, on(61, 100)),
        midi(d.keys, 2 * b + 2100, off(61)),
    ];
    let p = c.run().unwrap();
    assert_eq!(
        active_regions(&p, d.mic),
        vec![
            (0, 4800, 2 * BEAT - 3800),
            (2 * Q + 640, 2 * BEAT + 1000, 6 * BEAT - 1000),
        ]
    );
    let got = active_frames(&p, d.mic, &d);
    assert_no_overlap(&got);
    for w in got.windows(2) {
        assert!(
            w[0].1 + w[0].2 <= w[1].1,
            "file frames placed twice: {got:?}"
        );
    }
    let k = p.lanes.iter().find(|x| x.lane == d.keys).unwrap();
    let ticks: Vec<i64> = k.active.events.iter().map(|e| e.tick.0).collect();
    assert_eq!(ticks, vec![Q, 2 * Q + 1280]);
}

/// Spec §6.7 (plan 5c-2 Ruling 4): a lane recording a synth's return
/// lands earlier by the synth's return latency, on top of the device
/// delay and the graph latency; MIDI recorded in the same pass does not
/// move.
#[test]
fn a_return_lane_lands_earlier_by_its_return_latency() {
    let d = doc(None);
    let mut c = audio_case(&d, 2 * BEAT, 4 * BEAT);
    c.latency = 512;
    c.input_delay = 300;
    c.audio[0].return_frames = 1200;
    c.midi_lanes = vec![d.keys];
    c.midi = vec![
        midi(d.keys, 512 + 2400, on(60, 100)),
        midi(d.keys, 512 + 4800, off(60)),
    ];
    let p = c.run().unwrap();
    // File frame 812 + 1200 holds the synth's answer to what was heard at
    // the record start.
    assert_eq!(
        active_regions(&p, d.mic),
        vec![(2 * Q, 2012, 4 * BEAT - 2012)]
    );
    let k = p.lanes.iter().find(|x| x.lane == d.keys).unwrap();
    let ticks: Vec<i64> = k.active.events.iter().map(|e| e.tick.0).collect();
    assert_eq!(ticks, vec![2 * Q + 2400 * Q / BEAT as i64]);
}

/// Plan 5c-2 Ruling 4: a return latency longer than the take means
/// nothing of the file was heard in time; no region reaches outside it.
#[test]
fn a_return_latency_longer_than_the_take_places_nothing() {
    let d = doc(None);
    let mut c = audio_case(&d, 2 * BEAT, 4 * BEAT);
    c.audio[0].return_frames = 5 * BEAT as i64;
    assert_eq!(c.run(), None);
}

/// Task 1 review I1/M2: a fall that cuts an older piece to zero length
/// (its heard start lies past the newer piece's) must not stop a later rise
/// from opening its gap: the stale piece is not the one just before.
#[test]
fn a_rise_after_a_fall_that_cut_a_piece_to_nothing_still_opens_its_gap() {
    let d = doc(None);
    let mut c = audio_case(&d, 0, 8 * BEAT);
    c.marks = vec![
        latent(0, 0, 10_000),
        // Heard from 26 000, which the next mark (heard at 15 000) cuts to
        // nothing: it ends where it starts, past the last mark's start.
        latent(14_000, 14_000, 12_000),
        latent(15_000, 15_000, 0),
        latent(20_000, 20_000, 3000),
    ];
    c.midi_lanes = vec![d.keys];
    c.midi = vec![
        // In the gap the last rise opened: lands where that piece starts
        // as the one before it ended (frame 20 000).
        midi(d.keys, 21_000, on(60, 100)),
        midi(d.keys, 21_500, off(60)),
        // Heard inside the cut piece's stale [24 000, 26 000) too, but the
        // last piece is the one that plays it: frame 20 000 + 2 000.
        midi(d.keys, 25_000, on(62, 100)),
        midi(d.keys, 25_100, off(62)),
    ];
    let p = c.run().unwrap();
    let k = p.lanes.iter().find(|x| x.lane == d.keys).unwrap();
    let ticks: Vec<i64> = k.active.events.iter().map(|e| e.tick.0).collect();
    let t = 20_000 * Q / BEAT as i64;
    let t2 = 22_000 * Q / BEAT as i64;
    assert_eq!(ticks, vec![t, t2]);
}

/// Task 1 review M2: a rise right after a fall keeps its gap.
#[test]
fn a_rise_after_a_fall_lands_gap_messages_at_its_start() {
    let d = doc(None);
    let mut c = audio_case(&d, 0, 8 * BEAT);
    let b = BEAT as i64;
    c.marks = vec![
        latent(0, 0, 4800),
        latent(2 * BEAT, 2 * BEAT, 0),
        latent(4 * BEAT, 4 * BEAT, 2400),
    ];
    c.midi_lanes = vec![d.keys];
    c.midi = vec![
        midi(d.keys, 4 * b + 1000, on(60, 100)),
        midi(d.keys, 4 * b + 1100, off(60)),
    ];
    let p = c.run().unwrap();
    let k = p.lanes.iter().find(|x| x.lane == d.keys).unwrap();
    let ticks: Vec<i64> = k.active.events.iter().map(|e| e.tick.0).collect();
    assert_eq!(ticks, vec![4 * Q]);
    let got = active_frames(&p, d.mic, &d);
    assert_no_overlap(&got);
}

fn midi_q(lane: LaneId, run: i64, msg: Midi1Msg, grid: i64, strength: u8) -> RecordedMidi {
    RecordedMidi {
        lane,
        run,
        msg: LiveMsg::from_midi1(msg),
        quantize: Some(RecordQuantize { grid, strength }),
    }
}

/// `(tick, duration)` of the notes of `pitches` in the pass's active
/// content of `lane`.
fn note_spans(p: &RecordPass, lane: LaneId, pitches: &[u8]) -> Vec<(i64, i64)> {
    p.lanes
        .iter()
        .filter(|l| l.lane == lane)
        .flat_map(|l| l.active.events.iter())
        .filter_map(|e| match &e.body {
            EventBody::Note {
                pitch, duration, ..
            } if pitches.contains(pitch) => Some((e.tick.0, duration.0)),
            _ => None,
        })
        .collect()
}

/// Plan 5g-1 Ruling 12: Input Quantize moves recorded starts toward the
/// grid by its strength and keeps each note's length; controllers stay.
#[test]
fn input_quantize_moves_recorded_starts_and_keeps_lengths() {
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    let r = |beats: f64| (beats * BEAT as f64) as i64;
    let g = Q / 4;
    c.midi = vec![
        midi_q(d.keys, r(0.3), on(60, 100), g, 100),
        midi_q(d.keys, r(0.8), off(60), g, 100),
        midi_q(d.keys, r(1.1), on(62, 100), g, 50),
        midi_q(d.keys, r(1.6), off(62), g, 50),
        midi(d.keys, r(2.1), Midi1Msg::three(0xB0, 1, 64)),
    ];
    let p = c.run().unwrap();
    assert_eq!(
        note_spans(&p, d.keys, &[60, 62]),
        vec![(Q / 4, Q / 2), (Q + Q / 20, Q / 2)]
    );
    let cc: Vec<i64> = p
        .lanes
        .iter()
        .filter(|l| l.lane == d.keys)
        .flat_map(|l| l.active.events.iter())
        .filter(|e| matches!(e.body, EventBody::Cc { .. }))
        .map(|e| e.tick.0)
        .collect();
    assert_eq!(cc, vec![Q * 21 / 10]);
}

/// Poly pressure records as poly pressure (MIDI 2.0 per-note pressure;
/// plan 5g-1 Ruling 4).
#[test]
fn poly_pressure_records_as_poly_pressure() {
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    c.midi = vec![midi(d.keys, 12_000, Midi1Msg::three(0xA0, 60, 64))];
    let p = c.run().unwrap();
    let got: Vec<(i64, u8, u32)> = p
        .lanes
        .iter()
        .filter(|l| l.lane == d.keys)
        .flat_map(|l| l.active.events.iter())
        .filter_map(|e| match e.body {
            EventBody::PolyPressure { pitch, value } => Some((e.tick.0, pitch, value)),
            _ => None,
        })
        .collect();
    assert_eq!(got, vec![(Q / 2, 60, 0x8000_0000)]);
}

/// Task 4 review M7: a note played on any channel records as the same
/// note (events carry no channel of their own; a note's channel is its
/// destination's), paired with its off.
#[test]
fn a_note_played_on_channel_n_records_like_any_other() {
    let d = doc(None);
    let spans = |ch: u8| {
        let mut c = Case::new(&d, 0);
        c.midi_lanes = vec![d.keys];
        c.midi = vec![
            midi(d.keys, 0, Midi1Msg::three(0x90 | ch, 60, 100)),
            midi(d.keys, BEAT as i64, Midi1Msg::three(0x80 | ch, 60, 64)),
        ];
        let p = c.run().unwrap();
        let l = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
        let g: Vec<Option<(u8, u8)>> = l.active.events.iter().map(|e| e.group_channel).collect();
        (note_spans(&p, d.keys, &[60]), g)
    };
    let (s0, g0) = spans(0);
    let (s5, g5) = spans(5);
    assert_eq!(s5, vec![(0, Q)]);
    assert_eq!((s5, g5), (s0, g0));
}

/// Task 4 review M6: the recorder's arrivals follow block offset, not
/// position; the recorded events end up ordered by position and notes
/// still pair with their own off.
#[test]
fn recorded_events_are_ordered_by_position_whatever_the_arrival_order() {
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    let r = |beats: f64| (beats * BEAT as f64) as i64;
    c.midi = vec![
        midi(d.keys, r(1.0), Midi1Msg::three(0xB0, 1, 64)),
        midi(d.keys, r(0.5), off(60)),
        midi(d.keys, r(0.0), on(60, 100)),
    ];
    let p = c.run().unwrap();
    let l = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    let ticks: Vec<i64> = l.active.events.iter().map(|e| e.tick.0).collect();
    assert_eq!(ticks, vec![0, Q]);
    assert_eq!(note_spans(&p, d.keys, &[60]), vec![(0, Q / 2)]);
}

/// Final review I2: in loop recording, a note played in the last half
/// grid of a pass (an early downbeat) quantizes onto the loop end, which
/// never plays while the loop cycles: it wraps back by the loop length to
/// the loop start, and its length runs on over the wrap to its off.
#[test]
fn an_early_downbeat_in_a_loop_pass_lands_at_the_loop_start() {
    let d = doc(None);
    let len = 2 * BEAT;
    let mut c = Case::new(&d, 0);
    c.looped = true;
    c.end_run = 2 * len;
    c.range = RecordRange {
        start: 0,
        end: Some(len),
    };
    c.marks = vec![mark(0, 0, false), mark(len, 0, true)];
    c.midi_lanes = vec![d.keys];
    let g = Q / 4;
    let len = len as i64;
    // 1000 frames before the wrap (a 1/16 is 6000), held 6000 past it.
    c.midi = vec![
        midi_q(d.keys, len - 1000, on(60, 100), g, 100),
        midi_q(d.keys, len + 6000, off(60), g, 100),
        midi_q(d.keys, len + 12_000, on(64, 100), g, 100),
        midi_q(d.keys, len + 18_000, off(64), g, 100),
    ];
    let ticks = |frames: i64| frames * Q / BEAT as i64;
    let notes = |e: &[core_model::event::EventSpec]| -> Vec<(i64, u8, i64)> {
        e.iter()
            .filter_map(|e| match &e.body {
                EventBody::Note {
                    pitch, duration, ..
                } => Some((e.tick.0, *pitch, duration.0)),
                _ => None,
            })
            .collect()
    };
    let p = c.run().unwrap();
    let l = &p.lanes[0];
    assert_eq!(l.takes.len(), 2);
    assert_eq!(
        notes(&l.takes[0].1.events),
        vec![(0, 60, ticks(7000))],
        "pass 0's downbeat at the loop start, its heard length kept"
    );
    assert_eq!(notes(&l.takes[1].1.events), vec![(Q / 2, 64, Q / 4)]);
    // Merged into the active take, it is the loop's first note.
    c.takes = false;
    let p = c.run().unwrap();
    assert_eq!(
        notes(&p.lanes[0].active.events),
        vec![(0, 60, ticks(7000)), (Q / 2, 64, Q / 4)]
    );
}

/// Final review I2: without a loop, a note played just before punch-out
/// whose start quantizes onto the punch-out stays inside the replaced
/// range, and its end does not pass the punch-out; one just after an
/// off-grid punch-in that quantizes before it starts at the punch-in.
#[test]
fn a_quantized_start_stays_inside_the_punch_range() {
    let d = doc(None);
    // Punch [1/2 beat + 1000, 2 beats): off the 1/16 grid at the start.
    let pin = BEAT / 2 + 1000;
    let pout = 2 * BEAT;
    let mut c = Case::new(&d, 0);
    c.range = RecordRange {
        start: pin,
        end: Some(pout),
    };
    c.midi_lanes = vec![d.keys];
    let g = Q / 4;
    let (pin, pout) = (pin as i64, pout as i64);
    c.midi = vec![
        // 500 frames after punch-in: snaps back to 1/2 beat, before it.
        midi_q(d.keys, pin + 500, on(62, 100), g, 100),
        midi_q(d.keys, pin + 6500, off(62), g, 100),
        // 1000 frames before punch-out, held past it: snaps onto it.
        midi_q(d.keys, pout - 1000, on(60, 100), g, 100),
        midi_q(d.keys, pout + 3000, off(60), g, 100),
    ];
    let ticks = |frames: i64| frames * Q / BEAT as i64;
    let p = c.run().unwrap();
    let l = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    let (lo, hi) = (Tick(ticks(pin)), Tick(2 * Q));
    assert_eq!(l.clear, vec![(lo, hi)]);
    let spans = note_spans(&p, d.keys, &[60, 62]);
    assert_eq!(spans.len(), 2, "{spans:?}");
    for (at, dur) in &spans {
        assert!(
            *at >= lo.0 && at + dur <= hi.0 && *dur >= 1,
            "inside the replaced range {lo:?}..{hi:?}: {spans:?}"
        );
    }
    assert_eq!(spans[0], (lo.0, ticks(6000)), "62 starts at the punch-in");
    assert_eq!(spans[1].0, hi.0 - 1, "60 starts on the last tick in range");
}

/// Plan 5g-2 Ruling 6: per-note bend and timbre join their note (at its
/// start and later offsets); pressure is poly pressure.
#[test]
fn per_note_expression_records_with_its_note() {
    use core_engine::input_fx::{CENTER, Expr, NoteExpr};
    use core_model::event::PerNoteKind;
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    let live = |run: i64, msg: LiveMsg| RecordedMidi {
        lane: d.keys,
        run,
        msg,
        quantize: None,
    };
    c.midi = vec![
        live(
            0,
            LiveMsg::NoteOn {
                pitch: 60,
                velocity: 0xC924,
                expr: NoteExpr {
                    bend: 0xA000_0000,
                    pressure: 0x4000_0000,
                    timbre: CENTER,
                },
            },
        ),
        live(
            12_000,
            LiveMsg::PerNote {
                pitch: 60,
                expr: Expr::Bend,
                value: 0x9000_0000,
            },
        ),
        live(
            18_000,
            LiveMsg::PerNote {
                pitch: 60,
                expr: Expr::Timbre,
                value: 7,
            },
        ),
        live(
            20_000,
            LiveMsg::PerNote {
                pitch: 60,
                expr: Expr::Pressure,
                value: 0x6000_0000,
            },
        ),
        live(
            24_000,
            LiveMsg::NoteOff {
                pitch: 60,
                velocity: 0,
            },
        ),
        live(
            30_000,
            LiveMsg::PerNote {
                pitch: 60,
                expr: Expr::Bend,
                value: 1,
            },
        ),
    ];
    let p = c.run().unwrap();
    let events: Vec<_> = p
        .lanes
        .iter()
        .filter(|l| l.lane == d.keys)
        .flat_map(|l| l.active.events.iter())
        .collect();
    let n = events
        .iter()
        .find(|e| matches!(e.body, EventBody::Note { pitch: 60, .. }))
        .unwrap();
    let EventBody::Note {
        per_note, duration, ..
    } = &n.body
    else {
        unreachable!()
    };
    assert_eq!(n.tick.0, 0);
    assert_eq!(duration.0, Q);
    let got: Vec<(PerNoteKind, i64, u32)> = per_note
        .iter()
        .map(|x| (x.kind, x.offset.0, x.value))
        .collect();
    assert_eq!(
        got,
        vec![
            (PerNoteKind::PitchBend, 0, 0xA000_0000),
            (PerNoteKind::PitchBend, Q / 2, 0x9000_0000),
            (PerNoteKind::Registered(74), Q * 3 / 4, 7),
        ],
        "the bend after the note ended is dropped"
    );
    let pressure: Vec<(i64, u32)> = events
        .iter()
        .filter_map(|e| match e.body {
            EventBody::PolyPressure { pitch: 60, value } => Some((e.tick.0, value)),
            _ => None,
        })
        .collect();
    assert_eq!(pressure, vec![(0, 0x4000_0000), (Q * 5 / 6, 0x6000_0000)]);
}

/// P10: a per-note offset is measured from the played start, also when
/// Input Quantize moved the note later; one sent between the played and
/// the moved start is kept.
#[test]
fn per_note_offsets_count_from_the_played_start_when_quantized() {
    use core_engine::input_fx::{CENTER, Expr, NoteExpr};
    use core_model::event::PerNoteKind;
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    let on = LiveMsg::NoteOn {
        pitch: 60,
        velocity: 0xC924,
        expr: NoteExpr {
            bend: CENTER,
            pressure: 0,
            timbre: CENTER,
        },
    };
    let q = Some(RecordQuantize {
        grid: Q / 2,
        strength: 100,
    });
    let live = |run: i64, msg: LiveMsg, quantize| RecordedMidi {
        lane: d.keys,
        run,
        msg,
        quantize,
    };
    // Played at frame 7 200 (tick 4 608), moved to tick Q / 2.
    c.midi = vec![
        live(7_200, on, q),
        live(
            7_800,
            LiveMsg::PerNote {
                pitch: 60,
                expr: Expr::Bend,
                value: 5,
            },
            None,
        ),
        live(
            10_200,
            LiveMsg::PerNote {
                pitch: 60,
                expr: Expr::Bend,
                value: 6,
            },
            None,
        ),
        live(
            24_000,
            LiveMsg::NoteOff {
                pitch: 60,
                velocity: 0,
            },
            None,
        ),
    ];
    let p = c.run().unwrap();
    let n = p
        .lanes
        .iter()
        .flat_map(|l| l.active.events.iter())
        .find(|e| matches!(e.body, EventBody::Note { pitch: 60, .. }))
        .unwrap();
    assert_eq!(n.tick.0, Q / 2, "the start moved");
    let EventBody::Note { per_note, .. } = &n.body else {
        unreachable!()
    };
    let got: Vec<(PerNoteKind, i64, u32)> = per_note
        .iter()
        .map(|x| (x.kind, x.offset.0, x.value))
        .collect();
    assert_eq!(
        got,
        vec![
            (PerNoteKind::PitchBend, 384, 5),
            (PerNoteKind::PitchBend, Q / 8, 6)
        ]
    );
}

/// Final review m5: pressure played after the note-on but before the
/// start Input Quantize moved later becomes the note's starting pressure
/// (the latest such value), so it plays on the note's member channel and
/// never before the note (on the manager channel).
#[test]
fn pressure_before_a_quantized_start_becomes_the_starting_pressure() {
    use core_engine::input_fx::{CENTER, Expr, NoteExpr};
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    let on = LiveMsg::NoteOn {
        pitch: 60,
        velocity: 0xC924,
        expr: NoteExpr {
            bend: CENTER,
            pressure: 10,
            timbre: CENTER,
        },
    };
    let q = Some(RecordQuantize {
        grid: Q / 2,
        strength: 100,
    });
    let live = |run: i64, msg: LiveMsg, quantize| RecordedMidi {
        lane: d.keys,
        run,
        msg,
        quantize,
    };
    let pressure = |value| LiveMsg::PerNote {
        pitch: 60,
        expr: Expr::Pressure,
        value,
    };
    // Played at frame 7 200, moved to tick Q / 2 (frame 12 000).
    c.midi = vec![
        live(7_200, on, q),
        live(7_300, pressure(15), None),
        live(7_350, pressure(20), None),
        live(13_000, pressure(30), None),
        live(
            24_000,
            LiveMsg::NoteOff {
                pitch: 60,
                velocity: 0,
            },
            None,
        ),
    ];
    let p = c.run().unwrap();
    let events: Vec<_> = p
        .lanes
        .iter()
        .flat_map(|l| l.active.events.iter())
        .collect();
    let n = events
        .iter()
        .find(|e| matches!(e.body, EventBody::Note { pitch: 60, .. }))
        .unwrap();
    assert_eq!(n.tick.0, Q / 2, "the start moved");
    let got: Vec<(i64, u32)> = events
        .iter()
        .filter_map(|e| match e.body {
            EventBody::PolyPressure { pitch: 60, value } => Some((e.tick.0, value)),
            _ => None,
        })
        .collect();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(
        got[0],
        (Q / 2, 20),
        "the latest early pressure starts the note"
    );
    assert!(got[1].0 > Q / 2 && got[1].1 == 30, "{got:?}");
}

/// Final review m5 with no pressure at the note-on: the early values
/// still give one starting pressure, the latest.
#[test]
fn early_pressure_without_a_start_pressure_gives_one() {
    use core_engine::input_fx::{CENTER, Expr, NoteExpr};
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    let on = LiveMsg::NoteOn {
        pitch: 60,
        velocity: 0xC924,
        expr: NoteExpr {
            bend: CENTER,
            pressure: 0,
            timbre: CENTER,
        },
    };
    let q = Some(RecordQuantize {
        grid: Q / 2,
        strength: 100,
    });
    let live = |run: i64, msg: LiveMsg, quantize| RecordedMidi {
        lane: d.keys,
        run,
        msg,
        quantize,
    };
    let pressure = |value| LiveMsg::PerNote {
        pitch: 60,
        expr: Expr::Pressure,
        value,
    };
    c.midi = vec![
        live(7_200, on, q),
        live(7_300, pressure(15), None),
        live(7_350, pressure(20), None),
        live(
            24_000,
            LiveMsg::NoteOff {
                pitch: 60,
                velocity: 0,
            },
            None,
        ),
    ];
    let p = c.run().unwrap();
    let got: Vec<(i64, u32)> = p
        .lanes
        .iter()
        .flat_map(|l| l.active.events.iter())
        .filter_map(|e| match e.body {
            EventBody::PolyPressure { pitch: 60, value } => Some((e.tick.0, value)),
            _ => None,
        })
        .collect();
    assert_eq!(got, vec![(Q / 2, 20)]);
}

/// Spec §13 5g's round trip (plan 5g-2): MPE bytes from a controller,
/// decoded, recorded, played back to an MPE destination give the same
/// bytes (the configuration message aside).
#[test]
fn mpe_round_trips_through_a_recording() {
    use core_engine::backend::AudioBackend;
    use core_engine::engine::{Engine, EngineConfig};
    use core_engine::mpe::MpeDecoder;
    use core_engine::offline::{OfflineBackend, OfflineSinks};
    use core_model::command::{Command, RoutingCmd};
    use core_model::mpe::MpeConfig;
    let phrase: Vec<(i64, [u8; 3])> = vec![
        (0, [0xE1, 0x00, 0x50]),
        (0, [0xB1, 74, 0x30]),
        (0, [0xD1, 0x20, 0]),
        (0, [0x91, 60, 100]),
        (6000, [0xE1, 0x10, 0x60]),
        (9000, [0xD1, 0x40, 0]),
        (12_000, [0xB1, 74, 0x7F]),
        (24_000, [0x81, 60, 0]),
        (30_000, [0xE2, 0x00, 0x40]),
        (30_000, [0xB2, 74, 0x40]),
        (30_000, [0xD2, 0x00, 0]),
        (30_000, [0x92, 64, 100]),
        (42_000, [0x82, 64, 0]),
    ];
    let d = doc(None);
    let mut dec = MpeDecoder::new(MpeConfig::default());
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    for (run, b) in &phrase {
        let msg = if b[0] & 0xF0 == 0xD0 {
            Midi1Msg::two(b[0], b[1])
        } else {
            Midi1Msg::three(b[0], b[1], b[2])
        };
        dec.decode(msg, &mut |m| {
            c.midi.push(RecordedMidi {
                lane: d.keys,
                run: *run,
                msg: m,
                quantize: None,
            })
        });
    }
    let pass = c.run().unwrap();
    let synth = *d.doc.instruments().keys().next().unwrap();
    let doc = core_model::command::apply(&d.doc, &Command::Record(pass))
        .unwrap()
        .doc;
    let doc = core_model::command::apply(
        &doc,
        &Command::Routing(RoutingCmd::SetMpe {
            dest: synth,
            mpe: Some(MpeConfig::default()),
        }),
    )
    .unwrap()
    .doc;
    let sinks = OfflineSinks::new(100_000);
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(48_000.0), Box::new(sinks)).unwrap();
    engine.load(&doc, d.seq).unwrap();
    let mut be = OfflineBackend::new(48_000.0, 256);
    be.start(renderer).unwrap();
    engine.play().unwrap();
    be.run_frames(48_000);
    let got: Vec<(u64, Vec<u8>)> = log
        .drain()
        .into_iter()
        .map(|r| (r.frame, r.bytes().to_vec()))
        .filter(|(_, b)| !(b[0] & 0xF0 == 0xB0 && [101, 100, 6, 38].contains(&b[1])))
        .filter(|(_, b)| ![40u8, 41].contains(&b[1]) || b[0] & 0xE0 != 0x80)
        .collect();
    let want: Vec<(u64, Vec<u8>)> = phrase
        .iter()
        .map(|(f, b)| {
            (
                *f as u64,
                if b[0] & 0xF0 == 0xD0 {
                    vec![b[0], b[1]]
                } else {
                    b.to_vec()
                },
            )
        })
        .collect();
    assert_eq!(got, want);
}

/// A note's start tick and its `(kind, offset, value)` per-note controls.
type PerNotesOfNote = (i64, Vec<(core_model::event::PerNoteKind, i64, u32)>);

/// The `(kind, offset, value)` of every per-note control of every note of
/// `pitch` in `events`, one list per note.
fn per_notes_of(events: &[core_model::event::EventSpec], pitch: u8) -> Vec<PerNotesOfNote> {
    events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::Note {
                pitch: p, per_note, ..
            } if *p == pitch => Some((
                e.tick.0,
                per_note
                    .iter()
                    .map(|x| (x.kind, x.offset.0, x.value))
                    .collect(),
            )),
            _ => None,
        })
        .collect()
}

fn bend(lane: LaneId, run: i64, pitch: u8, value: u32) -> RecordedMidi {
    use core_engine::input_fx::Expr;
    RecordedMidi {
        lane,
        run,
        msg: LiveMsg::PerNote {
            pitch,
            expr: Expr::Bend,
            value,
        },
        quantize: None,
    }
}

fn note_on(lane: LaneId, run: i64, pitch: u8) -> RecordedMidi {
    midi(lane, run, on(pitch, 100))
}

fn note_off(lane: LaneId, run: i64, pitch: u8) -> RecordedMidi {
    midi(lane, run, off(pitch))
}

/// A per-note control joins the latest note of its pitch; one after that
/// note's off, or with no note at all, is dropped.
#[test]
fn per_note_controls_join_the_latest_note_of_their_pitch() {
    use core_model::event::PerNoteKind::PitchBend;
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    c.midi = vec![
        bend(d.keys, 0, 62, 9), // no note yet
        note_on(d.keys, 1000, 60),
        bend(d.keys, 2000, 60, 1),
        note_on(d.keys, 6000, 60), // retrigger without an off
        bend(d.keys, 7500, 60, 2),
        note_off(d.keys, 12_000, 60),
        bend(d.keys, 13_000, 60, 3), // after the off
    ];
    let p = c.run().unwrap();
    let ev = &p
        .lanes
        .iter()
        .find(|l| l.lane == d.keys)
        .unwrap()
        .active
        .events;
    let t = |f: i64| f * Q / BEAT as i64;
    assert_eq!(
        per_notes_of(ev, 60),
        vec![
            (t(1000), vec![(PitchBend, t(1000), 1)]),
            (t(6000), vec![(PitchBend, t(1500), 2)]),
        ]
    );
    assert!(per_notes_of(ev, 62).is_empty());
}

/// A per-note control outside the punch range is dropped, and so is one
/// whose note started before the punch-in.
#[test]
fn per_note_controls_outside_the_punch_range_drop() {
    let d = doc(None);
    let mut c = Case::new(&d, 0);
    c.midi_lanes = vec![d.keys];
    c.range = RecordRange {
        start: 10_000,
        end: Some(30_000),
    };
    c.midi = vec![
        note_on(d.keys, 2000, 60),
        bend(d.keys, 4000, 60, 1),
        bend(d.keys, 12_000, 60, 2), // note began before the punch-in
        note_on(d.keys, 14_000, 64),
        bend(d.keys, 16_000, 64, 3),
        bend(d.keys, 32_000, 64, 4), // after the punch-out
        note_off(d.keys, 34_000, 64),
    ];
    let p = c.run().unwrap();
    let ev = &p
        .lanes
        .iter()
        .find(|l| l.lane == d.keys)
        .unwrap()
        .active
        .events;
    let t = |f: i64| f * Q / BEAT as i64;
    assert!(per_notes_of(ev, 60).is_empty());
    assert_eq!(
        per_notes_of(ev, 64),
        vec![(
            t(14_000),
            vec![(core_model::event::PerNoteKind::PitchBend, t(2000), 3)]
        )]
    );
}

/// A note quantized onto the loop start keeps the per-notes heard before
/// the wrap (offset from its played start); those heard after the wrap,
/// in the next pass, are dropped, never attached to another note.
#[test]
fn a_note_held_across_a_loop_wrap_keeps_only_its_own_passs_controls() {
    use core_model::event::PerNoteKind::PitchBend;
    let d = doc(None);
    let len = 2 * BEAT;
    let mut c = Case::new(&d, 0);
    c.looped = true;
    c.end_run = 2 * len;
    c.range = RecordRange {
        start: 0,
        end: Some(len),
    };
    c.marks = vec![mark(0, 0, false), mark(len, 0, true)];
    c.midi_lanes = vec![d.keys];
    let len = len as i64;
    let g = Q / 4;
    let mut start = midi_q(d.keys, len - 1000, on(60, 100), g, 100);
    start.quantize = Some(RecordQuantize {
        grid: g,
        strength: 100,
    });
    c.midi = vec![
        start,
        bend(d.keys, len - 500, 60, 1),
        bend(d.keys, len + 3000, 60, 2),
        midi_q(d.keys, len + 6000, off(60), g, 100),
    ];
    let p = c.run().unwrap();
    let l = &p.lanes[0];
    assert_eq!(l.takes.len(), 2);
    let t = |f: i64| f * Q / BEAT as i64;
    assert_eq!(
        per_notes_of(&l.takes[0].1.events, 60),
        vec![(0, vec![(PitchBend, t(500), 1)])]
    );
    assert!(per_notes_of(&l.takes[1].1.events, 60).is_empty());
}

/// The pitches of the notes in take `i` of the keys lane, by tick.
fn take_pitches(doc: &Document, d: &Doc, i: usize) -> Vec<(i64, u8)> {
    let lane = doc.lane(d.seq, d.keys).unwrap();
    lane.takes[i]
        .events
        .values()
        // Not the MIDI regions the pencilled notes were drawn into.
        .filter(|e| !matches!(e.body, EventBody::MidiRegion { .. }))
        .map(|e| match e.body {
            EventBody::Note { pitch, .. } => (e.tick.0, pitch),
            _ => (e.tick.0, 0),
        })
        .collect()
}

#[test]
fn pencilled_notes_survive_a_merged_loop_run() {
    // Plan 5c-2 takes Rulings 1–3: the owner's bug. Two pencilled notes,
    // one inside the two-beat loop (at Q) and one outside it (at 3Q); a
    // loop run of three passes plays one note each.
    use core_model::command::Command;
    use core_model::history::History;
    use core_model::selection::ViewFilter;
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("Song", "Keys", Some(synth)).unwrap();
    b.notes(
        seq,
        keys,
        &[(Q, 40, 0x8000, Q / 4), (3 * Q, 41, 0x8000, Q / 4)],
    )
    .unwrap();
    let mic = b.lane(seq, "Mic", None).unwrap();
    let d = Doc {
        doc: b.finish(),
        seq,
        keys,
        mic,
    };
    let len = 2 * BEAT;
    let mut c = Case::new(&d, 0);
    c.looped = true;
    c.end_run = 3 * len;
    c.range = RecordRange {
        start: 0,
        end: Some(len),
    };
    c.marks = vec![
        mark(0, 0, false),
        mark(len, 0, true),
        mark(2 * len, 0, true),
    ];
    c.midi_lanes = vec![d.keys];
    c.takes = false;
    c.replace = false;
    let half = (BEAT / 2) as i64;
    let quarter = (BEAT / 4) as i64;
    c.midi = (0..3u8)
        .flat_map(|n| {
            let at = i64::from(n) * len as i64 + half;
            [
                midi(d.keys, at, on(60 + 2 * n, 100)),
                midi(d.keys, at + quarter, off(60 + 2 * n)),
            ]
        })
        .collect();
    let pencilled = vec![(Q, 40), (3 * Q, 41)];

    // Overdub: one take holding all five notes; undo leaves the pencilled.
    let p = c.run().unwrap();
    let l = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    assert!(l.takes.is_empty() && l.clear.is_empty(), "{l:?}");
    assert_eq!(l.active.events.len(), 3);
    let mut h = History::new(d.doc.clone());
    h.execute(&Command::Record(p), &ViewFilter::default())
        .unwrap();
    assert_eq!(h.doc().lane(d.seq, d.keys).unwrap().takes.len(), 1);
    assert_eq!(
        take_pitches(h.doc(), &d, 0),
        vec![(Q / 2, 60), (Q / 2, 62), (Q / 2, 64), (Q, 40), (3 * Q, 41)]
    );
    h.undo().unwrap();
    assert_eq!(take_pitches(h.doc(), &d, 0), pencilled);

    // Replace: the passes' windows are cleared once, before they go in.
    c.replace = true;
    let p = c.run().unwrap();
    let l = p.lanes.iter().find(|l| l.lane == d.keys).unwrap();
    assert!(!l.clear.is_empty());
    assert!(
        l.clear
            .iter()
            .all(|&(a, b)| a == Tick(0) && b == Tick(2 * Q)),
        "{:?}",
        l.clear
    );
    let doc = core_model::command::apply(&d.doc, &Command::Record(p))
        .unwrap()
        .doc;
    assert_eq!(
        take_pitches(&doc, &d, 0),
        vec![(Q / 2, 60), (Q / 2, 62), (Q / 2, 64), (3 * Q, 41)]
    );

    // MIDI passes as takes: three new takes, the last playing; Take 1
    // still holds both pencilled notes.
    c.replace = false;
    c.takes = true;
    let p = c.run().unwrap();
    let doc = core_model::command::apply(&d.doc, &Command::Record(p))
        .unwrap()
        .doc;
    let lane = doc.lane(d.seq, d.keys).unwrap();
    assert_eq!(lane.takes.len(), 4);
    assert_eq!(lane.active_take, lane.takes[3].id);
    assert_eq!(take_pitches(&doc, &d, 0), pencilled);
}

/// MIDI regions plan Task 15: each kept pass's content carries the
/// window it was heard over, so the model can give it one region.
#[test]
fn plan_fills_the_pass_window() {
    let d = doc(None);
    // One pass, from beat 2 for four beats.
    let mut c = Case::new(&d, 2 * BEAT);
    c.midi_lanes = vec![d.keys];
    c.midi = vec![
        midi(d.keys, BEAT as i64, on(60, 100)),
        midi(d.keys, 2 * BEAT as i64, off(60)),
    ];
    let p = c.run().unwrap();
    assert_eq!(p.lanes[0].active.window, Some((Tick(2 * Q), Tick(6 * Q))));
    // Replace with nothing played still carries it.
    c.midi.clear();
    let p = c.run().unwrap();
    assert_eq!(p.lanes[0].active.window, Some((Tick(2 * Q), Tick(6 * Q))));
    // Loop passes: each take has its pass's window; merged, the active
    // content spans every kept pass.
    let len = 2 * BEAT;
    let mut c = Case::new(&d, 0);
    c.looped = true;
    c.end_run = 2 * len;
    c.range = RecordRange {
        start: 0,
        end: Some(len),
    };
    c.marks = vec![mark(0, 0, false), mark(len, 0, true)];
    c.midi_lanes = vec![d.keys];
    let half = (BEAT / 2) as i64;
    c.midi = vec![
        midi(d.keys, half, on(60, 100)),
        midi(d.keys, 2 * half, off(60)),
        midi(d.keys, len as i64 + half, on(64, 100)),
        midi(d.keys, len as i64 + 2 * half, off(64)),
    ];
    let p = c.run().unwrap();
    let windows: Vec<_> = p.lanes[0].takes.iter().map(|t| t.1.window).collect();
    assert_eq!(windows, vec![Some((Tick(0), Tick(2 * Q))); 2]);
    c.takes = false;
    let p = c.run().unwrap();
    assert_eq!(p.lanes[0].active.window, Some((Tick(0), Tick(2 * Q))));
    // Audio content has no MIDI window.
    let a = audio_case(&d, 0, 4 * BEAT);
    let p = a.run().unwrap();
    let l = p.lanes.iter().find(|l| l.lane == d.mic).unwrap();
    assert_eq!(l.active.window, None);
}
