//! The MIDI writes of the gap slice (Task 8, H3) and `file.import_midi`
//! onto a track, on the fixture song: each does what it says through the
//! translator table (`Session::run_translated`), the ask rule (spec §5.3)
//! lets Co-Producer add, move and change notes and controllers on its own
//! tracks without a yes but asks for removing and for anything on the
//! composer's tracks, and hostile input is a `Model` error that changes
//! nothing.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, flag, int, text};
use vizdaw_ffi::control::ControlArg;
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::input::upscale_velocity;
use vizdaw_ffi::{Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// A quarter note in ticks.
const Q: u64 = 15_360;

/// One test at a time; offline; the test plug-ins in the catalog.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

fn planned(id: &str, args: Vec<ControlArg>) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: id.into(),
        args,
    }]
}

fn preview(s: &Session, plan: Vec<PlannedRow>) -> PreviewRow {
    s.co_producer_preview(plan).expect("the preview")
}

fn track(seq: u64, lane: u64) -> Vec<ControlArg> {
    vec![int("seq", seq), int("lane", lane)]
}

fn range(seq: u64, lane: u64, start: u64, end: u64) -> Vec<ControlArg> {
    let mut a = track(seq, lane);
    a.push(int("start", start));
    a.push(int("end", end));
    a
}

fn write_notes(seq: u64, lane: u64, notes: &str) -> Vec<PlannedRow> {
    let mut a = track(seq, lane);
    a.push(text("notes", notes));
    planned("midi.write_notes", a)
}

fn delete_notes(seq: u64, lane: u64, start: u64, end: u64) -> Vec<PlannedRow> {
    planned("midi.delete_notes", range(seq, lane, start, end))
}

fn move_notes(seq: u64, lane: u64, start: u64, end: u64, ticks: i64) -> Vec<PlannedRow> {
    let mut a = range(seq, lane, start, end);
    a.push(ControlArg {
        name: "ticks".into(),
        value: vizdaw_ffi::control::ControlValue::Int { value: ticks },
    });
    planned("midi.move_notes", a)
}

fn set_notes(seq: u64, lane: u64, start: u64, end: u64, more: Vec<ControlArg>) -> Vec<PlannedRow> {
    let mut a = range(seq, lane, start, end);
    a.extend(more);
    planned("midi.set_notes", a)
}

fn set_notes_velocity(seq: u64, lane: u64, start: u64, end: u64, v: u64) -> Vec<PlannedRow> {
    set_notes(seq, lane, start, end, vec![int("velocity", v)])
}

fn controller(
    seq: u64,
    lane: u64,
    kind: &str,
    number: Option<u64>,
    points: &str,
) -> Vec<PlannedRow> {
    let mut a = track(seq, lane);
    a.push(text("kind", kind));
    if let Some(n) = number {
        a.push(int("number", n));
    }
    a.push(text("points", points));
    planned("midi.write_controller", a)
}

fn import(fx: &Fixture, lane: u64, tick: u64) -> Vec<PlannedRow> {
    let mut a = vec![text("path", &fx.midi_file)];
    a.extend(track(fx.seq, lane));
    a.push(int("tick", tick));
    planned("file.import_midi", a)
}

/// The events of `kind` on `lane`, in tick order.
fn events(s: &Session, seq: u64, lane: u64, kind: EventKindRow) -> Vec<EventRow> {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.kind == kind)
        .collect()
}

fn notes(s: &Session, seq: u64, lane: u64) -> Vec<EventRow> {
    events(s, seq, lane, EventKindRow::Note)
}

/// Runs `plan`'s one command for real.
fn run(s: &Session, plan: Vec<PlannedRow>) {
    let row = plan.into_iter().next().unwrap();
    s.run_translated(row.id.clone(), row.args.clone())
        .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
}

#[test]
fn note_writes_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane) = (fx.seq, fx.own_midi);
    let before = notes(&s, seq, lane);
    assert_eq!(before.len(), 4);

    run(&s, write_notes(seq, lane, "0:72:3840:100; 20000:74:1920:1"));
    let after = notes(&s, seq, lane);
    assert_eq!(after.len(), 6);
    let new: Vec<&EventRow> = after.iter().filter(|n| n.pitch >= 72).collect();
    assert_eq!(new.len(), 2, "{after:?}");
    assert_eq!(
        (new[0].tick, new[0].pitch, new[0].duration, new[0].velocity),
        (0, 72, 3840, upscale_velocity(100))
    );
    assert_eq!(
        (new[1].tick, new[1].pitch, new[1].duration, new[1].velocity),
        (20_000, 74, 1920, upscale_velocity(1))
    );
    assert!(new.iter().all(|n| !n.mute && n.group_channel.is_none()));

    // Move the first two fixture notes (ticks 100 and Q + 100, pitches 60
    // and 62) a quarter later and up three semitones: only pitch 62 with
    // `pitches`.
    let mut m = move_notes(seq, lane, 0, 2 * Q, Q as i64);
    m[0].args.push(int("semitones", 3));
    m[0].args.push(text("pitches", "62"));
    run(&s, m);
    let n = notes(&s, seq, lane);
    assert!(n.iter().any(|e| e.pitch == 60 && e.tick == 100), "{n:?}");
    assert!(!n.iter().any(|e| e.pitch == 62), "{n:?}");
    assert!(
        n.iter()
            .any(|e| e.pitch == 65 && e.tick == (2 * Q + 100) as i64),
        "{n:?}"
    );

    // Set: velocity, length, mute and channel on the notes from 0 to Q.
    run(
        &s,
        set_notes(
            seq,
            lane,
            0,
            Q,
            vec![
                int("velocity", 90),
                int("length", 960),
                flag("mute", true),
                int("channel", 10),
            ],
        ),
    );
    let set: Vec<EventRow> = notes(&s, seq, lane)
        .into_iter()
        .filter(|e| (0..Q as i64).contains(&e.tick))
        .collect();
    assert_eq!(set.len(), 2, "{set:?}"); // pitch 72 at 0 and pitch 60 at 100
    for e in &set {
        assert_eq!(e.velocity, upscale_velocity(90));
        assert_eq!(e.duration, 960);
        assert!(e.mute);
        let gc = e.group_channel.as_ref().expect("a channel");
        assert_eq!((gc.group, gc.channel), (0, 9));
    }

    // Delete the notes from Q to 2Q of pitch 74 only, then all from 0 to Q.
    let mut d = delete_notes(seq, lane, 0, 2 * Q);
    d[0].args.push(text("pitches", "74"));
    run(&s, d);
    assert!(!notes(&s, seq, lane).iter().any(|e| e.pitch == 74));
    run(&s, delete_notes(seq, lane, 0, Q));
    let left = notes(&s, seq, lane);
    assert!(!left.iter().any(|e| e.tick < Q as i64), "{left:?}");
    assert_eq!(left.len(), 3, "{left:?}");
}

#[test]
fn controller_writes_replace_their_kind_in_the_span() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane) = (fx.seq, fx.own_midi);
    run(
        &s,
        controller(seq, lane, "cc", Some(1), "0:0;960:64;1920:127"),
    );
    run(&s, controller(seq, lane, "cc", Some(7), "960:100"));
    let cc = events(&s, seq, lane, EventKindRow::Cc);
    assert_eq!(cc.len(), 4, "{cc:?}");
    // CC values on the 32-bit scale: 0, the centre, the top.
    let one: Vec<(i64, i64)> = cc
        .iter()
        .filter(|e| e.value2 == 1)
        .map(|e| (e.tick, e.value))
        .collect();
    assert_eq!(
        one,
        vec![(0, 0), (960, 0x8000_0000), (1920, i64::from(u32::MAX))]
    );
    // A second write of CC 1 over 0..=960 replaces the two points there
    // and keeps the one after, and CC 7.
    run(&s, controller(seq, lane, "cc", Some(1), "0:10;960:20"));
    let cc = events(&s, seq, lane, EventKindRow::Cc);
    let ticks: Vec<(i64, i64)> = cc.iter().map(|e| (e.value2, e.tick)).collect();
    assert_eq!(cc.len(), 4, "{ticks:?}");
    assert!(ticks.contains(&(1, 1920)) && ticks.contains(&(7, 960)));

    run(
        &s,
        controller(seq, lane, "bend", None, "0:-8192;960:0;1920:8191"),
    );
    let bend: Vec<i64> = events(&s, seq, lane, EventKindRow::PitchBend)
        .iter()
        .map(|e| e.value)
        .collect();
    assert_eq!(bend, vec![0, 0x8000_0000, i64::from(u32::MAX)]);
    run(&s, controller(seq, lane, "pressure", None, "0:127"));
    assert_eq!(
        events(&s, seq, lane, EventKindRow::ChannelPressure)[0].value,
        i64::from(u32::MAX)
    );
    run(&s, controller(seq, lane, "program", None, "0:5"));
    let p = &events(&s, seq, lane, EventKindRow::Program)[0];
    assert_eq!(p.value, 5);
}

#[test]
fn writing_controller_points_is_described() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(
        &s,
        controller(
            fx.seq,
            fx.own_midi,
            "cc",
            Some(1),
            "0:10;1920:20;3840:30;5760:40;7680:50;9600:60;11520:70;13440:80",
        ),
    );
    assert_eq!(p.items[0].change, "8 controller points added (CC 1)");
    assert!(!p.needs_yes);
    for (kind, words) in [
        ("bend", "1 controller point added (pitch bend)"),
        ("pressure", "1 controller point added (pressure)"),
        ("program", "1 controller point added (program)"),
    ] {
        let p = preview(&s, controller(fx.seq, fx.own_midi, kind, None, "0:1"));
        assert_eq!(p.items[0].change, words);
    }
}

#[test]
fn replacing_controller_points_on_an_own_track_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    run(
        &s,
        controller(fx.seq, fx.own_midi, "cc", Some(1), "0:10;960:20;1920:30"),
    );
    let p = preview(
        &s,
        controller(fx.seq, fx.own_midi, "cc", Some(1), "0:40;1920:50"),
    );
    assert!(p.needs_yes && p.items[0].composers_work, "{p:?}");
    assert_eq!(
        p.items[0].change,
        "3 controller points removed (CC 1), 2 controller points added (CC 1)"
    );
}

#[test]
fn note_writes_follow_the_ask_rule() {
    let _g = serial();
    let (s, fx) = fixture();
    assert!(!preview(&s, write_notes(fx.seq, fx.own_midi, "0:60:3840:100")).needs_yes);
    assert!(!preview(&s, move_notes(fx.seq, fx.own_midi, 0, 61_440, 960)).needs_yes);
    assert!(!preview(&s, set_notes_velocity(fx.seq, fx.own_midi, 0, 61_440, 90)).needs_yes);
    assert!(preview(&s, delete_notes(fx.seq, fx.own_midi, 0, 61_440)).needs_yes);
    assert!(preview(&s, write_notes(fx.seq, fx.composers_midi, "0:60:3840:100")).needs_yes);
    for plan in [
        move_notes(fx.seq, fx.composers_midi, 0, 61_440, 960),
        set_notes_velocity(fx.seq, fx.composers_midi, 0, 61_440, 90),
        controller(fx.seq, fx.composers_midi, "cc", Some(1), "0:1"),
    ] {
        let p = preview(&s, plan);
        assert!(
            p.needs_yes && p.items.iter().all(|i| i.composers_work),
            "{p:?}"
        );
    }
}

#[test]
fn note_changes_name_what_changed() {
    let _g = serial();
    let (s, fx) = fixture();
    let change = |more| {
        preview(&s, set_notes(fx.seq, fx.own_midi, 0, 61_440, more)).items[0]
            .change
            .clone()
    };
    assert_eq!(change(vec![flag("mute", true)]), "4 notes changed (mute)");
    assert_eq!(change(vec![int("channel", 2)]), "4 notes changed (channel)");
    assert_eq!(
        change(vec![int("velocity", 90), int("length", 960)]),
        "4 notes changed (velocity, length)"
    );
    assert_eq!(
        preview(&s, write_notes(fx.seq, fx.own_midi, "0:60:3840:100")).items[0].change,
        "4 notes → 5 notes"
    );
}

#[test]
fn an_empty_note_range_changes_nothing() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(&s, delete_notes(fx.seq, fx.own_midi, 900_000, 900_001));
    assert!(p.items.is_empty() && !p.needs_yes, "{p:?}");
    let p = preview(&s, move_notes(fx.seq, fx.own_midi, 900_000, 900_001, 960));
    assert!(p.items.is_empty() && !p.needs_yes, "{p:?}");
}

#[test]
fn importing_a_midi_file_onto_a_track_adds_its_notes() {
    let _g = serial();
    let (s, fx) = fixture();
    // Onto Co-Producer's own track: an add, no yes.
    let p = preview(&s, import(&fx, fx.own_midi, 4 * Q));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(
        p.items[0].change,
        "1 region → 2 regions, 4 notes → 6 notes, 1 controller point added (CC 1), 1 controller point added (pitch bend), region \"Inst 1 (Co-Producer)\" added at 2.1.0"
    );
    // Onto the composer's track: asks.
    assert!(preview(&s, import(&fx, fx.composers_midi, 0)).needs_yes);

    let tracks = s.lanes(fx.seq).unwrap().len();
    run(&s, import(&fx, fx.own_midi, 4 * Q));
    assert_eq!(s.lanes(fx.seq).unwrap().len(), tracks, "no new track");
    let added: Vec<(i64, u8, i64)> = notes(&s, fx.seq, fx.own_midi)
        .into_iter()
        .filter(|e| e.tick >= (4 * Q) as i64)
        .map(|e| (e.tick, e.pitch, e.duration))
        .collect();
    // The fixture's file: C4 then E4, a quarter each, at 480 per quarter.
    assert_eq!(
        added,
        vec![
            ((4 * Q) as i64, 60, Q as i64),
            ((5 * Q) as i64, 64, Q as i64)
        ]
    );
    // Its controllers come too: CC 1 at 64 and a centred bend, at 4Q.
    let cc: Vec<(i64, i64, i64)> = events(&s, fx.seq, fx.own_midi, EventKindRow::Cc)
        .iter()
        .map(|e| (e.tick, e.value2, e.value))
        .collect();
    assert_eq!(cc, vec![((4 * Q) as i64, 1, 0x8000_0000)]);
    let bend: Vec<(i64, i64)> = events(&s, fx.seq, fx.own_midi, EventKindRow::PitchBend)
        .iter()
        .map(|e| (e.tick, e.value))
        .collect();
    assert_eq!(bend, vec![((4 * Q) as i64, 0x8000_0000)]);
}

/// Final review I2: the apply reads the file the preview showed. A file
/// rewritten after the sheet was shown is refused in plain words, and
/// nothing changes; previewed again, it lands.
#[test]
fn an_import_whose_file_changed_after_its_preview_is_refused() {
    use vizdaw_ffi::co_producer::CoProducerApproval;
    let _g = serial();
    let (s, fx) = fixture();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("riff.mid");
    std::fs::copy(&fx.midi_file, &path).unwrap();
    let mut args = vec![text("path", &path.display().to_string())];
    args.extend(track(fx.seq, fx.own_midi));
    let plan = planned("file.import_midi", args);
    let apply = |token: String| {
        s.co_producer_enter("2026-12-15 10-00".into()).unwrap();
        let r = s
            .co_producer_take(token, plan.clone(), CoProducerApproval::Sheet)
            .and_then(|()| {
                let row = &plan[0];
                s.run_translated(row.id.clone(), row.args.clone())
            });
        s.co_producer_leave();
        r
    };
    s.co_producer_begin("import a riff".into()).unwrap();
    let p = preview(&s, plan.clone());
    // Another file of one track, a note at another pitch, in its place.
    let mut other = std::fs::read(&fx.midi_file).unwrap();
    let at = other
        .windows(2)
        .position(|w| w == [0x90, 60])
        .expect("the fixture's first note");
    // C4's note on and off become C#4's.
    other[at + 1] = 61;
    assert_eq!(other[at + 5..at + 7], [0x80, 60]);
    other[at + 6] = 61;
    std::fs::write(&path, &other).unwrap();
    let song = || {
        let undo = s.snapshot().unwrap().undo_label;
        let events = s.lane_events(fx.seq, fx.own_midi).unwrap().events;
        format!("{undo:?} {events:?}")
    };
    let before = song();
    let e = apply(p.token).expect_err("a changed file is refused");
    assert!(
        matches!(&e, VizError::Model { message }
            if message == "The MIDI file changed after it was shown; preview it again."),
        "{e:?}"
    );
    assert_eq!(song(), before, "nothing changed");
    // Previewed again, the new file lands.
    let p = preview(&s, plan.clone());
    apply(p.token).expect("the file previewed again");
    s.co_producer_end().unwrap();
    assert!(notes(&s, fx.seq, fx.own_midi).iter().any(|n| n.pitch == 61));
}

/// The composer's own import onto a track is the job (fix round 1): the
/// real importer keeps the file's controllers there too.
#[test]
fn the_composers_import_job_keeps_controllers() {
    let _g = serial();
    let (s, fx) = fixture();
    let job = s
        .import_midi(vizdaw_ffi::MidiImportRequestRow {
            path: fx.midi_file.clone(),
            new_project: false,
            seq: fx.seq,
            lane: Some(fx.composers_midi),
            tick: 0,
            channel_map: vec![],
            split_channels: None,
            mpe: false,
            use_tempo: false,
        })
        .expect("the job");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        s.idle().unwrap();
        if s.job(job).unwrap().state != vizdaw_ffi::jobs::JobStateRow::Running {
            break;
        }
        assert!(std::time::Instant::now() < until, "the import still runs");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(
        events(&s, fx.seq, fx.composers_midi, EventKindRow::Cc).len(),
        1
    );
    assert_eq!(
        events(&s, fx.seq, fx.composers_midi, EventKindRow::PitchBend).len(),
        1
    );
}

/// A type 1 file of two tracks, a note each, written for one test: its
/// path, deleted when the guard goes.
struct TwoTracks(std::path::PathBuf);

impl Drop for TwoTracks {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn two_tracks() -> TwoTracks {
    let track: &[u8] = &[
        b'M', b'T', b'r', b'k', 0, 0, 0, 13, 0x00, 0x90, 60, 100, 0x83, 0x60, 0x80, 60, 64, 0x00,
        0xFF, 0x2F, 0x00,
    ];
    let mut bytes = vec![b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 1, 0, 2, 0x01, 0xE0];
    bytes.extend_from_slice(track);
    bytes.extend_from_slice(track);
    let path = std::env::temp_dir().join(format!(
        "vizdaw-translate-midi-two-tracks-{}.mid",
        std::process::id()
    ));
    std::fs::write(&path, bytes).unwrap();
    TwoTracks(path)
}

#[test]
fn midi_writes_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, own) = (fx.seq, fx.own_midi);
    let many: Vec<String> = (0..4097).map(|i| format!("{i}:60:1:100")).collect();
    let many = many.join(";");
    let points: Vec<String> = (0..4097).map(|i| format!("{i}:1")).collect();
    let points = points.join(";");
    let mut tempo = import(&fx, own, 0);
    tempo[0].args.push(flag("use_tempo", true));
    let mut map = import(&fx, own, 0);
    map[0].args.push(text("channel_map", "[]"));
    let mut split = import(&fx, own, 0);
    split[0].args.push(flag("split_channels", false));
    // The file's E4 starts a quarter in: from the last tick it is past the
    // end of the timeline.
    let mut late = import(&fx, own, 0);
    late[0].args.retain(|a| a.name != "tick");
    late[0].args.push(int("tick", 1 << 40));
    let two = two_tracks();
    let mut several = import(&fx, own, 0);
    for a in &mut several[0].args {
        if a.name == "path" {
            *a = text("path", two.0.to_str().unwrap());
        }
    }
    let mut bad_pitches = delete_notes(seq, own, 0, Q);
    bad_pitches[0].args.push(text("pitches", "60,200"));
    let before = s.debug_document_json();
    let cases: Vec<(Vec<PlannedRow>, &str)> = vec![
        (write_notes(seq, own, "0:200:10:100"), "`notes`"),
        (write_notes(seq, own, "0:60:0:100"), "`notes`"),
        (write_notes(seq, own, "0:60:10:0"), "`notes`"),
        (write_notes(seq, own, "0:60:10:128"), "`notes`"),
        (write_notes(seq, own, "x"), "`notes`"),
        (write_notes(seq, own, ""), "`notes`"),
        (write_notes(seq, own, "-1:60:10:100"), "`notes`"),
        (write_notes(seq, own, &many), "`notes`"),
        (write_notes(seq, fx.own_audio, "0:60:10:100"), "`lane`"),
        (write_notes(seq, 999_999, "0:60:10:100"), "`lane`"),
        (write_notes(999_999, own, "0:60:10:100"), "`seq`"),
        (delete_notes(seq, own, Q, 0), "`end`"),
        (delete_notes(seq, own, Q, Q), "`end`"),
        (bad_pitches, "`pitches`"),
        (move_notes(seq, fx.own_audio, 0, Q, 960), "`lane`"),
        (set_notes(seq, own, 0, Q, vec![]), "`length`"),
        (
            set_notes(seq, own, 0, Q, vec![int("channel", 17)]),
            "`channel`",
        ),
        (controller(seq, own, "cc", Some(128), "0:1"), "`number`"),
        (controller(seq, own, "cc", None, "0:1"), "`number`"),
        (controller(seq, own, "bend", Some(1), "0:1"), "`number`"),
        (controller(seq, own, "cc", Some(1), "0:128"), "`points`"),
        (controller(seq, own, "bend", None, "0:8192"), "`points`"),
        (controller(seq, own, "cc", Some(1), "960:1;0:2"), "`points`"),
        (controller(seq, own, "cc", Some(1), &points), "`points`"),
        (
            controller(seq, fx.own_audio, "cc", Some(1), "0:1"),
            "`lane`",
        ),
        (tempo, "`use_tempo`"),
        (map, "`channel_map`"),
        (split, "`split_channels`"),
        (late, "past the end of the timeline"),
        (several, "several tracks"),
        (import(&fx, fx.own_audio, 0), "`lane`"),
    ];
    for (plan, words) in cases {
        let row = plan.into_iter().next().unwrap();
        match s.run_translated(row.id.clone(), row.args.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(words), "{}: {message}", row.id)
            }
            other => panic!("{} {:?}: {other:?}", row.id, row.args),
        }
        assert_eq!(
            s.debug_document_json(),
            before,
            "{} changed the song",
            row.id
        );
    }
}

/// Task 16: Co-Producer's import lands as MIDI regions, the file's notes
/// each in the region that covers them.
#[test]
fn co_producer_import_midi_makes_regions() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = events(&s, fx.seq, fx.own_midi, EventKindRow::MidiRegion).len();
    run(&s, import(&fx, fx.own_midi, 40 * Q));
    let all = s.lane_events(fx.seq, fx.own_midi).unwrap().events;
    let regions: Vec<&EventRow> = all
        .iter()
        .filter(|e| e.kind == EventKindRow::MidiRegion && e.tick >= (40 * Q) as i64)
        .collect();
    assert_eq!(
        events(&s, fx.seq, fx.own_midi, EventKindRow::MidiRegion).len(),
        before + regions.len()
    );
    assert_eq!(regions.len(), 1, "the file's two notes are one group");
    let r = regions[0];
    let covered: Vec<i64> = notes(&s, fx.seq, fx.own_midi)
        .iter()
        .filter(|n| n.tick >= (40 * Q) as i64)
        .map(|n| n.tick)
        .collect();
    assert_eq!(covered.len(), 2);
    assert!(
        covered
            .iter()
            .all(|t| r.tick <= *t && *t < r.tick + r.duration)
    );
}

/// The notes a trimmed region hides are not moved, so none comes back.
#[test]
fn move_notes_leaves_hidden_notes_hidden() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane) = (fx.seq, fx.own_midi);
    let region = events(&s, seq, lane, EventKindRow::MidiRegion)[0].clone();
    // Only the first note (tick 100) is left.
    run(
        &s,
        planned(
            "region.trim",
            vec![
                int("event", region.id),
                int("tick", 0),
                int("length_ticks", Q),
            ],
        ),
    );
    let before = notes(&s, seq, lane);
    let owned = before.iter().filter(|n| n.region == Some(region.id));
    assert!(owned.count() > 1, "{before:?}");
    run(&s, move_notes(seq, lane, 0, 16 * Q, 50));
    let after = notes(&s, seq, lane);
    for (b, a) in before.iter().zip(&after) {
        let moved = if b.region == Some(region.id) && b.tick >= Q as i64 {
            0
        } else {
            50
        };
        assert_eq!(a.tick, b.tick + moved, "{b:?}");
    }
}
