//! Slice s88 Task 14a (owner bug B-002): a region goes only on a track of
//! its kind. MIDI events go only on a MIDI or instrument track, audio
//! regions only on an audio track; references and automation points go
//! anywhere. Every path that puts events on a track is refused with one
//! sentence, in the core: a move to another track (a drag), a copy into
//! one (an ⌥-drag), the drag's own steps, a list of edits, an audio import
//! onto a track, a MIDI file dropped on one and step entry. A placement
//! already in a song stays where it is and still moves in time.

mod common;

use core_io::smf::{self, Division, SmfEvent, SmfFile, SmfTrack};
use core_media::caf::{CafWriter, WriteMode};
use core_model::format::BitDepth;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_synth};
use vizdaw_ffi::{
    AudioEdit, EditCommand, EventEdit, EventKindRow, EventRow, FadeRow, FadeShapeRow,
    ImportTargetRow, JobStateRow, LaneEdit, LaneRef, MidiImportRequestRow, Session, StepInputRow,
    StepNoteRow, TrackKindRow, VizError, step_state_new,
};

const MIDI_ON_AUDIO: &str = "A MIDI region goes only on a MIDI or instrument track.";
const AUDIO_ON_MIDI: &str = "An audio region goes only on an audio track.";
const Q: i64 = 15_360;
const NO_FADE: FadeRow = FadeRow {
    length: 0,
    shape: FadeShapeRow::Linear,
};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_synth(None);
    vizdaw_ffi::audio::reset_audio_settings();
    reset_host();
    g
}

/// A song with an audio track holding one region, an instrument track
/// and a MIDI track holding two notes each.
struct Song {
    s: Arc<Session>,
    seq: u64,
    audio: u64,
    inst: u64,
    midi: u64,
    _dir: tempfile::TempDir,
}

fn wait_job(s: &Session, id: u64) -> vizdaw_ffi::JobRow {
    let until = Instant::now() + common::wait_limit();
    loop {
        s.idle().unwrap();
        let j = s.job(id).unwrap();
        if j.state != JobStateRow::Running {
            return j;
        }
        assert!(Instant::now() < until, "job {id} still running");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A short tone in `dir`, written once.
fn tone(dir: &Path) -> String {
    let p = dir.join("tone.caf");
    if p.exists() {
        return p.display().to_string();
    }
    let mut w = CafWriter::create(&p, 48_000, 1, BitDepth::Float32, WriteMode::Normal).unwrap();
    w.write(&[0.25; 4_800]).unwrap();
    w.finish().unwrap();
    p.display().to_string()
}

fn notes_cmd(seq: u64, lane: u64, ticks: &[i64]) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::Insert {
            seq,
            lane,
            events: ticks
                .iter()
                .map(|t| EventRow {
                    pitch: 60,
                    velocity: 0x8000,
                    duration: Q,
                    ..EventRow::blank(0, *t, EventKindRow::Note)
                })
                .collect(),
        },
    }
}

fn import_onto(s: &Session, seq: u64, lane: u64, path: &str) -> vizdaw_ffi::JobRow {
    let id = s
        .import_audio(
            vec![path.to_owned()],
            Some(ImportTargetRow {
                seq,
                lane: Some(lane),
                tick: 0,
            }),
        )
        .unwrap();
    wait_job(s, id)
}

fn song() -> Song {
    let dir = tempfile::tempdir().unwrap();
    let s = Session::new_empty().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    for kind in [
        TrackKindRow::Audio,
        TrackKindRow::Instrument,
        TrackKindRow::Midi,
    ] {
        s.new_track(seq, kind, None).unwrap();
    }
    let lanes = s.lanes(seq).unwrap();
    let kinds: Vec<_> = lanes.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        [
            TrackKindRow::Audio,
            TrackKindRow::Instrument,
            TrackKindRow::Midi
        ]
    );
    let (audio, inst, midi) = (lanes[0].id, lanes[1].id, lanes[2].id);
    // Each kind takes its own events, by every path below.
    let job = import_onto(&s, seq, audio, &tone(dir.path()));
    assert_eq!(job.state, JobStateRow::Done, "{job:?}");
    s.edit(notes_cmd(seq, inst, &[0, Q]), None).unwrap();
    s.edit(notes_cmd(seq, midi, &[0, Q]), None).unwrap();
    Song {
        s,
        seq,
        audio,
        inst,
        midi,
        _dir: dir,
    }
}

impl Song {
    fn events(&self, lane: u64) -> Vec<EventRow> {
        self.s.lane_events(self.seq, lane).unwrap().events
    }

    fn ids(&self, lane: u64, kind: EventKindRow) -> Vec<u64> {
        self.events(lane)
            .into_iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.id)
            .collect()
    }

    fn kinds(&self, lane: u64) -> Vec<EventKindRow> {
        self.events(lane).into_iter().map(|e| e.kind).collect()
    }

    fn to(&self, lane: u64) -> Option<LaneRef> {
        Some(LaneRef {
            seq: self.seq,
            lane,
        })
    }

    /// What every track holds, to show a refusal changed nothing.
    fn all(&self) -> Vec<Vec<EventRow>> {
        [self.audio, self.inst, self.midi]
            .iter()
            .map(|l| self.events(*l))
            .collect()
    }
}

fn mv(events: Vec<u64>, delta: i64, to_lane: Option<LaneRef>) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::Move {
            events,
            delta,
            to_lane,
        },
    }
}

fn insert(seq: u64, lane: u64, events: Vec<EventRow>) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::Insert { seq, lane, events },
    }
}

#[track_caller]
fn refused<T: std::fmt::Debug>(r: Result<T, VizError>, sentence: &str) {
    match r {
        Err(VizError::Model { message }) => assert_eq!(message, sentence),
        other => panic!("expected {sentence:?}, got {other:?}"),
    }
}

#[test]
fn a_midi_region_is_refused_on_an_audio_track() {
    let _g = serial();
    let t = song();
    let before = t.all();
    let undo = t.s.snapshot().unwrap().undo_label;
    let notes = t.ids(t.midi, EventKindRow::Note);
    // A drag (a move) and an ⌥-drag (a copy).
    refused(
        t.s.edit(mv(notes.clone(), Q, t.to(t.audio)), None),
        MIDI_ON_AUDIO,
    );
    let rows = t.events(t.midi);
    refused(t.s.edit(insert(t.seq, t.audio, rows), None), MIDI_ON_AUDIO);
    // From the instrument track too.
    let inst_notes = t.ids(t.inst, EventKindRow::Note);
    refused(
        t.s.edit(mv(inst_notes, 0, t.to(t.audio)), None),
        MIDI_ON_AUDIO,
    );
    // One step of a list: none of it lands.
    refused(
        t.s.edit_all(
            "Move".into(),
            vec![
                mv(notes.clone(), 0, t.to(t.inst)),
                mv(t.ids(t.inst, EventKindRow::Note), 0, t.to(t.audio)),
            ],
            None,
        ),
        MIDI_ON_AUDIO,
    );
    // A drag's step (also `ui.drag`'s): refused, the drag stays open on
    // its start state.
    t.s.begin_edit("Move Block".into()).unwrap();
    t.s.edit_gesture(mv(notes.clone(), Q, None), None).unwrap();
    refused(
        t.s.edit_gesture(mv(notes.clone(), Q, t.to(t.audio)), None),
        MIDI_ON_AUDIO,
    );
    t.s.abort_edit().unwrap();
    assert_eq!(t.all(), before);
    assert_eq!(t.s.snapshot().unwrap().undo_label, undo);
    // An instrument track takes MIDI: a MIDI track's notes move there.
    t.s.edit(mv(notes, 0, t.to(t.inst)), None).unwrap();
    assert_eq!(t.ids(t.midi, EventKindRow::Note), Vec::<u64>::new());
    assert_eq!(t.ids(t.inst, EventKindRow::Note).len(), 4);
    t.s.close().unwrap();
}

#[test]
fn an_audio_region_is_refused_on_a_midi_or_instrument_track() {
    let _g = serial();
    let t = song();
    let before = t.all();
    let region = t.ids(t.audio, EventKindRow::AudioRegion);
    assert_eq!(region.len(), 1);
    let rows = t.events(t.audio);
    for lane in [t.midi, t.inst] {
        refused(
            t.s.edit(mv(region.clone(), 0, t.to(lane)), None),
            AUDIO_ON_MIDI,
        );
        refused(
            t.s.edit(insert(t.seq, lane, rows.clone()), None),
            AUDIO_ON_MIDI,
        );
        let r = &rows[0];
        refused(
            t.s.edit(
                EditCommand::Audio {
                    edit: AudioEdit::Insert {
                        seq: t.seq,
                        lane,
                        tick: 0,
                        media: r.media.unwrap(),
                        source_offset: 0,
                        length: 4_800,
                        gain_db: 0.0,
                        fade_in: NO_FADE,
                        fade_out: NO_FADE,
                    },
                },
                None,
            ),
            AUDIO_ON_MIDI,
        );
    }
    // An import onto a MIDI track: the job fails with the sentence and
    // adds nothing.
    let job = import_onto(&t.s, t.seq, t.midi, &tone(t._dir.path()));
    assert_eq!(job.state, JobStateRow::Failed, "{job:?}");
    assert_eq!(job.message.as_deref(), Some(AUDIO_ON_MIDI));
    assert_eq!(t.all(), before);
    // An audio track takes it: a region moves in time on its own track,
    // and an import onto it lands.
    t.s.edit(mv(region.clone(), Q, t.to(t.audio)), None)
        .unwrap();
    let job = import_onto(&t.s, t.seq, t.audio, &tone(t._dir.path()));
    assert_eq!(job.state, JobStateRow::Done, "{job:?}");
    assert_eq!(t.ids(t.audio, EventKindRow::AudioRegion).len(), 2);
    t.s.close().unwrap();
}

/// A one-track MIDI file of two notes.
fn one_track_file(dir: &Path) -> String {
    use core_engine::midi1::Midi1Msg;
    let ch = |b: u8, p: u8, v: u8| SmfEvent::Channel(Midi1Msg::three(b, p, v));
    let events = vec![
        (0, ch(0x90, 60, 100)),
        (480, ch(0x80, 60, 64)),
        (960, ch(0x90, 62, 100)),
        (1440, ch(0x80, 62, 64)),
        (
            1440,
            SmfEvent::Meta {
                kind: 0x2F,
                data: vec![],
            },
        ),
    ];
    let bytes = smf::write(&SmfFile {
        format: 0,
        division: Division::Ppq(960),
        tracks: vec![SmfTrack { events }],
    })
    .unwrap();
    let p = dir.join("one.mid");
    std::fs::write(&p, bytes).unwrap();
    p.display().to_string()
}

#[test]
fn a_midi_file_dropped_on_an_audio_track_is_refused() {
    let _g = serial();
    let t = song();
    let before = t.all();
    let lanes = t.s.lanes(t.seq).unwrap().len();
    let req = |lane| MidiImportRequestRow {
        path: one_track_file(t._dir.path()),
        new_project: false,
        seq: t.seq,
        lane: Some(lane),
        tick: 0,
        channel_map: Vec::new(),
        split_channels: None,
        mpe: false,
        use_tempo: false,
    };
    let job = wait_job(&t.s, t.s.import_midi(req(t.audio)).unwrap());
    assert_eq!(job.state, JobStateRow::Failed, "{job:?}");
    assert_eq!(job.message.as_deref(), Some(MIDI_ON_AUDIO));
    assert_eq!(t.all(), before);
    assert_eq!(t.s.lanes(t.seq).unwrap().len(), lanes);
    // On the MIDI track it lands.
    let job = wait_job(&t.s, t.s.import_midi(req(t.midi)).unwrap());
    assert_eq!(job.state, JobStateRow::Done, "{job:?}");
    assert_eq!(t.ids(t.midi, EventKindRow::Note).len(), 4);
    t.s.close().unwrap();
}

#[test]
fn step_entry_on_an_audio_track_is_refused() {
    let _g = serial();
    let t = song();
    let before = t.all();
    let st = step_state_new(2 * Q);
    let on = StepInputRow::NoteOn {
        note: StepNoteRow {
            pitch: 64,
            velocity: 0x8000,
        },
    };
    let off = StepInputRow::NoteOff { pitch: 64 };
    let r =
        t.s.step_entry(t.seq, t.audio, st.clone(), on.clone())
            .unwrap();
    refused(
        t.s.step_entry(t.seq, t.audio, r.state, off.clone()),
        MIDI_ON_AUDIO,
    );
    assert_eq!(t.all(), before);
    let r = t.s.step_entry(t.seq, t.midi, st, on).unwrap();
    let r = t.s.step_entry(t.seq, t.midi, r.state, off).unwrap();
    assert!(r.snapshot.is_some());
    assert_eq!(t.ids(t.midi, EventKindRow::Note).len(), 3);
    t.s.close().unwrap();
}

/// A song already holding notes on an audio track (a blank track given an
/// output path) keeps them through a save and a load; they still move in
/// time on their track, and onto a MIDI track, but not onto another audio
/// track.
#[test]
fn a_placement_already_in_a_song_stays_and_moves_in_time() {
    let _g = serial();
    let t = song();
    t.s.edit(
        EditCommand::Lane {
            edit: LaneEdit::Add {
                seq: t.seq,
                name: "Old".into(),
                index: None,
            },
        },
        None,
    )
    .unwrap();
    let old = t.s.lanes(t.seq).unwrap().last().unwrap().id;
    t.s.edit(notes_cmd(t.seq, old, &[0, Q]), None).unwrap();
    let out = t.s.lanes(t.seq).unwrap()[0].audio_out;
    t.s.edit(
        EditCommand::Lane {
            edit: LaneEdit::SetOutput {
                seq: t.seq,
                lane: old,
                output: out,
            },
        },
        None,
    )
    .unwrap();
    let seq = t.seq;
    let kind = |s: &Session| {
        s.lanes(seq)
            .unwrap()
            .into_iter()
            .find(|l| l.id == old)
            .unwrap()
            .kind
    };
    assert_eq!(kind(&t.s), TrackKindRow::Audio);
    let path = t._dir.path().join("Old.vizdaw").display().to_string();
    t.s.save_as(path.clone()).unwrap();
    let saved = t.events(old);
    // Two events and the MIDI region the note was drawn into.
    assert_eq!(saved.len(), 3);
    t.s.close().unwrap();
    let t = Song {
        s: Session::open(path).unwrap(),
        ..t
    };
    assert_eq!(kind(&t.s), TrackKindRow::Audio);
    assert_eq!(t.events(old), saved, "loaded unchanged");
    let notes = t.ids(old, EventKindRow::Note);
    t.s.edit(mv(notes.clone(), Q, None), None).unwrap();
    t.s.edit(mv(notes.clone(), Q, t.to(old)), None).unwrap();
    refused(
        t.s.edit(mv(notes.clone(), 0, t.to(t.audio)), None),
        MIDI_ON_AUDIO,
    );
    t.s.edit(mv(notes, 0, t.to(t.midi)), None).unwrap();
    // The notes' (now empty) MIDI region stays where it was.
    assert_eq!(t.kinds(old), vec![EventKindRow::MidiRegion]);
    t.s.close().unwrap();
}

impl Song {
    /// A blank track ("LaneEdit::Add": no input, destination or output,
    /// nothing on it), last.
    fn blank(&self, name: &str) -> u64 {
        self.s
            .edit(
                EditCommand::Lane {
                    edit: LaneEdit::Add {
                        seq: self.seq,
                        name: name.into(),
                        index: None,
                    },
                },
                None,
            )
            .unwrap();
        self.s.lanes(self.seq).unwrap().last().unwrap().id
    }
}

/// Fix round 1 (controller ruling): a blank track takes either kind; one
/// holding notes, routed or not, refuses audio.
#[test]
fn a_blank_track_takes_either_kind() {
    let _g = serial();
    let t = song();
    let region = t.ids(t.audio, EventKindRow::AudioRegion);
    // An audio region moved onto it lands; the track is an audio track now.
    let a = t.blank("A");
    t.s.edit(mv(region.clone(), 0, t.to(a)), None).unwrap();
    assert_eq!(t.ids(a, EventKindRow::AudioRegion), region);
    let kind = |lane| {
        t.s.lanes(t.seq)
            .unwrap()
            .into_iter()
            .find(|l| l.id == lane)
            .unwrap()
            .kind
    };
    assert_eq!(kind(a), TrackKindRow::Audio);
    refused(
        t.s.edit(mv(t.ids(t.midi, EventKindRow::Note), 0, t.to(a)), None),
        MIDI_ON_AUDIO,
    );
    // A copy of the region (an ⌥-drag) and an import onto blank tracks.
    let b = t.blank("B");
    t.s.edit(insert(t.seq, b, t.events(a)), None).unwrap();
    assert_eq!(t.kinds(b), [EventKindRow::AudioRegion]);
    let c = t.blank("C");
    let job = import_onto(&t.s, t.seq, c, &tone(t._dir.path()));
    assert_eq!(job.state, JobStateRow::Done, "{job:?}");
    assert_eq!(t.kinds(c), [EventKindRow::AudioRegion]);
    // A MIDI drag onto a blank track lands; then it holds notes and
    // refuses audio, though it has no routing.
    let d = t.blank("D");
    let notes = t.ids(t.midi, EventKindRow::Note);
    t.s.edit(mv(notes.clone(), 0, t.to(d)), None).unwrap();
    assert_eq!(t.ids(d, EventKindRow::Note), notes);
    refused(t.s.edit(mv(region, 0, t.to(d)), None), AUDIO_ON_MIDI);
    let job = import_onto(&t.s, t.seq, d, &tone(t._dir.path()));
    assert_eq!(job.message.as_deref(), Some(AUDIO_ON_MIDI), "{job:?}");
    t.s.close().unwrap();
}
