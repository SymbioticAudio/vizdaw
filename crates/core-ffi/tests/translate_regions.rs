//! The region edits of the gap slice (Task 7, H2), by the region's event
//! id, on the fixture song: each does what it says through the translator
//! table (`Session::run_translated`), the ask rule (spec §5.3) lets
//! Co-Producer edit its own regions without a yes but asks for deleting
//! and for anything on the composer's tracks, and hostile input is a
//! `Model` error that changes nothing.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, int, text};
use vizdaw_ffi::control::ControlArg;
use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow};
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

fn gain(event: u64, db: &str) -> Vec<PlannedRow> {
    planned(
        "region.set_gain",
        vec![int("event", event), text("gain_db", db)],
    )
}

fn rename(event: u64, name: &str) -> Vec<PlannedRow> {
    planned(
        "region.rename",
        vec![int("event", event), text("name", name)],
    )
}

fn move_to(event: u64, tick: u64) -> Vec<PlannedRow> {
    planned("region.move", vec![int("event", event), int("tick", tick)])
}

fn move_to_lane(event: u64, tick: u64, lane: u64) -> Vec<PlannedRow> {
    planned(
        "region.move",
        vec![int("event", event), int("tick", tick), int("lane", lane)],
    )
}

fn copy_to(event: u64, tick: u64) -> Vec<PlannedRow> {
    planned("region.copy", vec![int("event", event), int("tick", tick)])
}

fn trim(event: u64, start: u64, length: u64) -> Vec<PlannedRow> {
    planned(
        "region.trim",
        vec![
            int("event", event),
            int("start_frames", start),
            int("length_frames", length),
        ],
    )
}

fn split(event: u64, tick: u64) -> Vec<PlannedRow> {
    planned("region.split", vec![int("event", event), int("tick", tick)])
}

fn fades(event: u64, fade_in: u64, fade_out: u64) -> Vec<PlannedRow> {
    planned(
        "region.set_fades",
        vec![
            int("event", event),
            int("fade_in_ms", fade_in),
            int("fade_out_ms", fade_out),
        ],
    )
}

fn delete(event: u64) -> Vec<PlannedRow> {
    planned("region.delete", vec![int("event", event)])
}

/// The seven edits on region `event`.
fn all_seven(event: u64) -> Vec<Vec<PlannedRow>> {
    vec![
        gain(event, "-3"),
        rename(event, "Lead"),
        move_to(event, 4 * Q),
        trim(event, 0, 2_400),
        split(event, 2 * Q),
        fades(event, 10, 0),
        delete(event),
    ]
}

/// The audio regions on `lane`.
fn regions(s: &Session, seq: u64, lane: u64) -> Vec<EventRow> {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.kind == EventKindRow::AudioRegion)
        .collect()
}

fn the_region(s: &Session, seq: u64, lane: u64, event: u64) -> EventRow {
    regions(s, seq, lane)
        .into_iter()
        .find(|e| e.id == event)
        .expect("the region")
}

/// Runs `plan`'s one command for real.
fn run(s: &Session, plan: Vec<PlannedRow>) {
    let row = plan.into_iter().next().unwrap();
    s.run_translated(row.id.clone(), row.args.clone())
        .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
}

#[test]
fn region_edits_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, ev) = (fx.seq, fx.own_audio, fx.own_region);

    run(&s, gain(ev, "-3"));
    assert_eq!(the_region(&s, seq, lane, ev).gain_db, -3.0);
    run(&s, gain(ev, "-inf"));
    assert_eq!(the_region(&s, seq, lane, ev).gain_db, -144.0);

    run(&s, rename(ev, "  Lead "));
    assert_eq!(
        the_region(&s, seq, lane, ev).region_name.as_deref(),
        Some("Lead")
    );
    run(&s, rename(ev, ""));
    assert_eq!(the_region(&s, seq, lane, ev).region_name, None);

    // Fades: lengths in ms at the media's 48 kHz, shapes kept.
    let shape_in = the_region(&s, seq, lane, ev).fade_in.shape;
    run(&s, fades(ev, 10, 0));
    let r = the_region(&s, seq, lane, ev);
    assert_eq!((r.fade_in.length, r.fade_out.length), (480, 0));
    assert_eq!(r.fade_in.shape, shape_in);
    run(
        &s,
        planned(
            "region.set_fades",
            vec![int("event", ev), int("fade_out_ms", 20)],
        ),
    );
    let r = the_region(&s, seq, lane, ev);
    assert_eq!((r.fade_in.length, r.fade_out.length), (480, 960));

    // Trim: absolute in the media; the start moves with the audio.
    run(&s, trim(ev, 24_000, 96_000));
    let r = the_region(&s, seq, lane, ev);
    assert_eq!((r.source_offset, r.frames), (24_000, 96_000));
    assert!(r.tick > 0, "{r:?}");

    // Move: to a tick, then onto the second own track.
    run(&s, move_to(ev, 8 * Q));
    assert_eq!(the_region(&s, seq, lane, ev).tick, (8 * Q) as i64);
    run(&s, move_to_lane(ev, 4 * Q, fx.own_audio_2));
    assert!(regions(&s, seq, lane).is_empty());
    assert_eq!(the_region(&s, seq, fx.own_audio_2, ev).tick, (4 * Q) as i64);

    // Split: the first part keeps the id, the second is new.
    run(&s, split(ev, 5 * Q));
    let parts = regions(&s, seq, fx.own_audio_2);
    assert_eq!(parts.len(), 2, "{parts:?}");
    let second = parts.iter().find(|e| e.id != ev).unwrap();
    assert_eq!(second.tick, (5 * Q) as i64);
    assert_eq!(
        the_region(&s, seq, fx.own_audio_2, ev).frames + second.frames,
        96_000
    );

    run(&s, delete(second.id));
    let left = regions(&s, seq, fx.own_audio_2);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, ev);
}

#[test]
fn own_region_edits_need_no_yes_and_deleting_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    for plan in [
        gain(fx.own_region, "-3"),
        rename(fx.own_region, "Lead"),
        move_to(fx.own_region, 61_440),
        trim(fx.own_region, 0, 2_400),
        split(fx.own_region, 30_720),
        fades(fx.own_region, 10, 0),
    ] {
        let p = preview(&s, plan);
        assert!(!p.needs_yes, "{p:?}");
        assert!(!p.items.is_empty(), "{p:?}");
    }
    let p = preview(&s, delete(fx.own_region));
    assert!(p.needs_yes && p.items[0].composers_work, "{p:?}");
    assert!(p.items[0].change.contains("deleted"), "{p:?}");
}

#[test]
fn moving_an_own_region_onto_a_composers_track_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(&s, move_to_lane(fx.own_region, 0, fx.composers_audio));
    assert!(p.needs_yes, "{p:?}");
    // Accepted (pre-flight F8): a move onto another own track also asks,
    // since the region leaves its source track (`removes`); backlog item.
    let p = preview(&s, move_to_lane(fx.own_region, 0, fx.own_audio_2));
    assert!(p.needs_yes, "{p:?}");
}

#[test]
fn any_region_edit_on_a_composers_track_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    for plan in all_seven(fx.composers_region) {
        let id = plan[0].id.clone();
        let p = preview(&s, plan);
        assert!(p.needs_yes, "{id}: {p:?}");
        assert!(
            !p.items.is_empty() && p.items.iter().all(|i| i.composers_work),
            "{id}: {p:?}"
        );
    }
}

#[test]
fn region_edits_show_their_parts_on_the_sheet() {
    let _g = serial();
    let (s, fx) = fixture();
    let media = s.media().unwrap()[0].name.clone();
    let label = format!("region \"{media}\"");
    let change = |plan| preview(&s, plan).items[0].change.clone();
    assert_eq!(
        change(gain(fx.own_region, "-3")),
        format!("{label} gain 0.0 dB → −3.0 dB")
    );
    assert_eq!(
        change(rename(fx.own_region, "Lead")),
        format!("{label} renamed to \"Lead\"")
    );
    assert_eq!(
        change(move_to(fx.own_region, 4 * Q)),
        format!("{label} moved to 2.1.0")
    );
    assert_eq!(
        change(fades(fx.own_region, 10, 100)),
        format!("{label} fade in 100 ms → 10 ms")
    );
    assert_eq!(
        change(split(fx.own_region, 2 * Q)),
        format!("1 region → 2 regions, {label} split at 1.3.0, {label} fade out 100 ms → 0 ms")
    );
    assert!(
        change(trim(fx.own_region, 0, 2_400)).starts_with(&format!("{label} trimmed")),
        "trim"
    );
    assert_eq!(
        change(delete(fx.own_region)),
        format!("1 region → 0 regions, {label} deleted")
    );
}

#[test]
fn region_edits_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    // A lane of another sequence.
    s.edit(
        EditCommand::Sequence {
            edit: SequenceEdit::New {
                name: "Other".into(),
            },
        },
        None,
    )
    .unwrap();
    let snap = s.snapshot().unwrap();
    let other_seq = snap
        .sequences
        .iter()
        .find(|q| q.name == "Other")
        .expect("the other sequence")
        .id;
    let other_lane = s.lanes(other_seq).unwrap()[0].id;
    let note = s
        .lane_events(fx.seq, fx.own_midi)
        .unwrap()
        .events
        .into_iter()
        .find(|e| e.kind == EventKindRow::Note)
        .expect("a note")
        .id;
    let media = s.media().unwrap()[0].frames;
    let before = s.debug_document_json();
    let ev = fx.own_region;
    let cases: Vec<(Vec<PlannedRow>, &str)> = vec![
        (gain(note, "-3"), "`event` must be an audio region"),
        (delete(note), "`event` must be a MIDI or audio region"),
        (rename(note, "x"), "`event` must be a MIDI or audio region"),
        // MIDI regions have no gain or fades.
        (
            gain(fx.own_midi_region, "-3"),
            "`event` must be an audio region",
        ),
        (
            fades(fx.own_midi_region, 10, 0),
            "`event` must be an audio region",
        ),
        (gain(999_999, "-3"), "`event`"),
        (delete(999_999), "`event`"),
        (split(ev, 999 * Q), "`tick`"),
        (split(ev, 0), "`tick`"),
        (trim(ev, 0, media + 1), "`length_frames`"),
        (trim(ev, media - 1_000, 2_000), "`length_frames`"),
        (move_to_lane(ev, 0, other_lane), "`lane`"),
        (move_to_lane(ev, 0, 999_999), "`lane`"),
        (
            move_to_lane(ev, 0, fx.own_midi),
            "`lane` must be an audio track",
        ),
        (gain(ev, "loud"), "`gain_db`"),
        (gain(ev, "13"), "`gain_db`"),
        (rename(ev, "a\u{200B}b"), "`name`"),
        (
            planned("region.set_fades", vec![int("event", ev)]),
            "`fade_in_ms` and `fade_out_ms`",
        ),
        (fades(ev, 5_000, 0), "`fade_in_ms` and `fade_out_ms`"),
    ];
    for (plan, words) in cases {
        let row = plan.into_iter().next().unwrap();
        match s.run_translated(row.id.clone(), row.args.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(words), "{row:?}: {message}")
            }
            other => panic!("{row:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before, "{row:?} changed the song");
    }
}

fn remove_fades(events: &str) -> Vec<PlannedRow> {
    planned("region.remove_fades", vec![text("events", events)])
}

fn crossfade(seq: u64, lane: u64, event: u64, ms: &str, shape: Option<&str>) -> Vec<PlannedRow> {
    let mut args = vec![
        int("seq", seq),
        int("lane", lane),
        int("event", event),
        text("length_ms", ms),
    ];
    args.extend(shape.map(|s| text("shape", s)));
    planned("region.crossfade", args)
}

fn remove_crossfade(seq: u64, lane: u64, event: u64) -> Vec<PlannedRow> {
    planned(
        "region.remove_crossfade",
        vec![int("seq", seq), int("lane", lane), int("event", event)],
    )
}

/// Gap slice Task 14 (M11): fades and crossfades by region.
#[test]
fn fades_and_crossfades_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, later) = (fx.seq, fx.own_crossfade_audio, fx.own_crossfade_region);
    run(&s, remove_fades(&fx.own_region.to_string()));
    let r = the_region(&s, seq, fx.own_audio, fx.own_region);
    assert_eq!((r.fade_in.length, r.fade_out.length), (0, 0));

    let r = the_region(&s, seq, lane, later);
    assert!(r.crossfade);
    assert_eq!(r.fade_in.length, 480);
    run(&s, crossfade(seq, lane, later, "20", Some("linear")));
    let r = the_region(&s, seq, lane, later);
    assert!(r.crossfade);
    assert_eq!(r.fade_in.length, 960);
    assert_eq!(r.fade_in.shape, vizdaw_ffi::events::FadeShapeRow::Linear);

    run(&s, remove_crossfade(seq, lane, later));
    let r = the_region(&s, seq, lane, later);
    assert!(!r.crossfade, "the start is no longer a crossfade");
    assert_eq!(r.fade_in.length, 960, "its fade in stays a plain one");

    // The default shape is equal power.
    run(&s, crossfade(seq, lane, later, "12.5", None));
    let r = the_region(&s, seq, lane, later);
    assert!(r.crossfade);
    assert_eq!(r.fade_in.length, 600);
    assert_eq!(
        r.fade_in.shape,
        vizdaw_ffi::events::FadeShapeRow::EqualPower
    );
}

#[test]
fn fades_and_crossfades_show_their_parts_on_the_sheet() {
    let _g = serial();
    let (s, fx) = fixture();
    let media = s.media().unwrap()[0].name.clone();
    let label = format!("region \"{media}\"");
    let (seq, lane, later) = (fx.seq, fx.own_crossfade_audio, fx.own_crossfade_region);
    let change = |plan| preview(&s, plan).items[0].change.clone();
    assert_eq!(
        change(remove_fades(&fx.own_region.to_string())),
        format!("fades removed from {label}")
    );
    assert_eq!(
        change(crossfade(seq, lane, later, "20", Some("s_curve"))),
        format!("crossfade on {label} 20 ms s-curve")
    );
    assert_eq!(
        change(remove_crossfade(seq, lane, later)),
        format!("crossfade removed from {label}")
    );
}

#[test]
fn fades_and_crossfades_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    let note = s
        .lane_events(fx.seq, fx.own_midi)
        .unwrap()
        .events
        .into_iter()
        .find(|e| e.kind == EventKindRow::Note)
        .expect("a note")
        .id;
    let before = s.debug_document_json();
    let (seq, lane, later) = (fx.seq, fx.own_crossfade_audio, fx.own_crossfade_region);
    let cases: Vec<(Vec<PlannedRow>, &str)> = vec![
        (remove_fades(&note.to_string()), "`events`"),
        (remove_fades("999999"), "`events`"),
        (remove_fades("1,1"), "`events`"),
        (remove_fades(""), "`events`"),
        (planned("region.remove_fades", vec![]), "give `events`"),
        (crossfade(seq, lane, note, "10", None), "`event`"),
        (crossfade(seq, lane, 999_999, "10", None), "`event`"),
        (crossfade(seq, fx.own_audio, later, "10", None), "`event`"),
        (crossfade(seq, 999_999, later, "10", None), "`lane`"),
        (crossfade(999_999, lane, later, "10", None), "`seq`"),
        (crossfade(seq, lane, later, "0", None), "`length_ms`"),
        (crossfade(seq, lane, later, "-5", None), "`length_ms`"),
        (crossfade(seq, lane, later, "soon", None), "`length_ms`"),
        (crossfade(seq, lane, later, "100000", None), "`length_ms`"),
        (crossfade(seq, lane, later, "10", Some("wobbly")), "`shape`"),
        // The first region starts inside nothing.
        (
            crossfade(seq, fx.own_audio, fx.own_region, "10", None),
            "`event` does not start inside",
        ),
        (
            remove_crossfade(seq, fx.own_audio, fx.own_region),
            "`event` has no crossfade",
        ),
        (remove_crossfade(seq, lane, note), "`event`"),
    ];
    for (plan, words) in cases {
        let row = plan.into_iter().next().unwrap();
        match s.run_translated(row.id.clone(), row.args.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(words), "{row:?}: {message}")
            }
            other => panic!("{row:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before, "{row:?} changed the song");
    }
}

// MIDI regions Task 17: the region edits reach MIDI regions, and
// `region.mute` and `region.create` are new.

/// The MIDI regions on `lane`.
fn midi_regions(s: &Session, seq: u64, lane: u64) -> Vec<EventRow> {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.kind == EventKindRow::MidiRegion)
        .collect()
}

fn the_midi_region(s: &Session, seq: u64, lane: u64, event: u64) -> EventRow {
    midi_regions(s, seq, lane)
        .into_iter()
        .find(|e| e.id == event)
        .expect("the MIDI region")
}

/// The events `region` owns on `lane`, by tick.
fn owned(s: &Session, seq: u64, lane: u64, region: u64) -> Vec<EventRow> {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.region == Some(region))
        .collect()
}

fn ticks(rows: &[EventRow]) -> Vec<i64> {
    rows.iter().map(|e| e.tick).collect()
}

/// A whole number argument that may be negative.
fn signed(name: &str, value: i64) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: vizdaw_ffi::control::ControlValue::Int { value },
    }
}

fn trim_ticks(event: u64, tick: i64, length: i64) -> Vec<PlannedRow> {
    planned(
        "region.trim",
        vec![
            int("event", event),
            signed("tick", tick),
            signed("length_ticks", length),
        ],
    )
}

fn mute(event: u64, on: bool) -> Vec<PlannedRow> {
    planned(
        "region.mute",
        vec![
            int("event", event),
            vizdaw_ffi::co_producer_fixture::flag("mute", on),
        ],
    )
}

fn create(seq: u64, lane: u64, bar: i64, more: Vec<ControlArg>) -> Vec<PlannedRow> {
    let mut args = vec![int("seq", seq), int("lane", lane), signed("bar", bar)];
    args.extend(more);
    planned("region.create", args)
}

/// `plan` is refused with `words` in plain words (no "invalid: "), and
/// the song is as it was.
fn refused(s: &Session, plan: Vec<PlannedRow>, words: &str) {
    let before = s.debug_document_json();
    let row = plan.into_iter().next().unwrap();
    match s.run_translated(row.id.clone(), row.args.clone()) {
        Err(VizError::Model { message }) => {
            assert!(message.contains(words), "{row:?}: {message}");
            assert!(!message.contains("invalid"), "{row:?}: {message}");
        }
        other => panic!("{row:?}: {other:?}"),
    }
    assert_eq!(s.debug_document_json(), before, "{row:?} changed the song");
}

/// How the sheet names an unnamed MIDI region: by its track's name.
fn midi_label(s: &Session, seq: u64, lane: u64, event: u64) -> String {
    let name = the_midi_region(s, seq, lane, event)
        .region_name
        .unwrap_or_else(|| {
            s.lanes(seq)
                .unwrap()
                .into_iter()
                .find(|l| l.id == lane)
                .unwrap()
                .name
        });
    format!("region \"{name}\"")
}

#[test]
fn region_copy_leaves_the_region_and_copies_its_notes() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    let start = the_midi_region(&s, seq, lane, r).tick;
    let before = ticks(&owned(&s, seq, lane, r));
    run(&s, copy_to(r, 32 * Q));
    assert_eq!(the_midi_region(&s, seq, lane, r).tick, start);
    assert_eq!(ticks(&owned(&s, seq, lane, r)), before);
    let regions = midi_regions(&s, seq, lane);
    assert_eq!(regions.len(), 2);
    let copy = regions.iter().find(|x| x.id != r).unwrap();
    assert_eq!(copy.tick, (32 * Q) as i64);
    assert_eq!(
        ticks(&owned(&s, seq, lane, copy.id)),
        before
            .iter()
            .map(|t| t - start + (32 * Q) as i64)
            .collect::<Vec<_>>()
    );
    // One undo step takes the copy and its notes away.
    s.undo().unwrap();
    assert_eq!(midi_regions(&s, seq, lane).len(), 1);
    assert_eq!(ticks(&owned(&s, seq, lane, r)), before);
}

#[test]
fn region_move_moves_a_midi_region_with_its_notes() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    let start = the_midi_region(&s, seq, lane, r).tick;
    let before = ticks(&owned(&s, seq, lane, r));
    assert_eq!(before.len(), 4, "the fixture's notes are the region's");

    // On its own track: free, and worded as an audio region's move.
    let label = midi_label(&s, seq, lane, r);
    let p = preview(&s, move_to(r, 8 * Q));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items[0].change, format!("{label} moved to 3.1.0"));

    run(&s, move_to(r, 8 * Q));
    let delta = (8 * Q) as i64 - start;
    assert_eq!(the_midi_region(&s, seq, lane, r).tick, (8 * Q) as i64);
    assert_eq!(
        ticks(&owned(&s, seq, lane, r)),
        before.iter().map(|t| t + delta).collect::<Vec<_>>()
    );

    // Onto another MIDI track of the sequence, notes and all.
    run(&s, move_to_lane(r, 0, fx.own_synth_midi));
    assert!(midi_regions(&s, seq, lane).is_empty());
    assert!(
        s.lane_events(seq, lane)
            .unwrap()
            .events
            .iter()
            .all(|e| e.kind != EventKindRow::Note),
        "the notes left with their region"
    );
    assert_eq!(the_midi_region(&s, seq, fx.own_synth_midi, r).tick, 0);
    assert_eq!(
        ticks(&owned(&s, seq, fx.own_synth_midi, r)),
        before.iter().map(|t| t - start).collect::<Vec<_>>()
    );

    // One undo step puts it back.
    s.undo().unwrap();
    assert_eq!(the_midi_region(&s, seq, lane, r).tick, (8 * Q) as i64);

    // Never onto an audio track.
    refused(
        &s,
        move_to_lane(r, 0, fx.own_audio),
        "`lane` must be a MIDI or instrument track",
    );
    // An audio region never onto a MIDI track.
    refused(
        &s,
        move_to_lane(fx.own_region, 0, fx.own_midi),
        "`lane` must be an audio track",
    );
}

#[test]
fn region_trim_on_midi_needs_ticks() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    let notes = ticks(&owned(&s, seq, lane, r));
    let midi_words = "region.trim: give `tick` and `length_ticks` for a MIDI region";
    let audio_words = "region.trim: give `start_frames` and `length_frames` for an audio region";
    // Frames on a MIDI region, ticks on an audio one, mixed, or missing.
    refused(&s, trim(r, 0, 2_400), midi_words);
    refused(
        &s,
        planned("region.trim", vec![int("event", r), int("tick", 0)]),
        midi_words,
    );
    refused(
        &s,
        planned("region.trim", vec![int("event", r), int("length_ticks", Q)]),
        midi_words,
    );
    refused(
        &s,
        planned(
            "region.trim",
            vec![
                int("event", r),
                int("tick", 0),
                int("length_ticks", Q),
                int("start_frames", 0),
            ],
        ),
        midi_words,
    );
    refused(
        &s,
        planned("region.trim", vec![int("event", r)]),
        midi_words,
    );
    refused(&s, trim_ticks(fx.own_region, 0, Q as i64), audio_words);
    refused(
        &s,
        planned(
            "region.trim",
            vec![
                int("event", fx.own_region),
                int("start_frames", 0),
                int("length_frames", 2_400),
                int("tick", 0),
            ],
        ),
        audio_words,
    );
    refused(
        &s,
        planned(
            "region.trim",
            vec![int("event", fx.own_region), int("start_frames", 0)],
        ),
        audio_words,
    );
    // Odd values never panic and change nothing.
    refused(&s, trim_ticks(r, -1, Q as i64), "`tick`");
    refused(&s, trim_ticks(r, 0, 0), "`length_ticks`");
    refused(&s, trim_ticks(r, 0, -5), "`length_ticks`");
    refused(&s, trim_ticks(r, i64::MAX, Q as i64), "`tick`");
    refused(&s, trim_ticks(r, 0, i64::MAX), "`length_ticks`");
    refused(&s, trim_ticks(r, i64::MAX / 2, i64::MAX / 2), "`tick`");
    refused(&s, trim_ticks(r, Q as i64, i64::MAX / 2), "`length_ticks`");
    refused(&s, trim_ticks(r, i64::MIN, i64::MIN), "`tick`");

    // A trim to two beats: the notes stay where they are, the later ones
    // hidden but still the region's.
    let p = preview(&s, trim_ticks(r, 0, 2 * Q as i64));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(
        p.items[0].change,
        format!("{} trimmed", midi_label(&s, seq, lane, r))
    );
    run(&s, trim_ticks(r, 0, 2 * Q as i64));
    let region = the_midi_region(&s, seq, lane, r);
    assert_eq!((region.tick, region.duration), (0, 2 * Q as i64));
    assert_eq!(ticks(&owned(&s, seq, lane, r)), notes);
    // The same window again is nothing to do.
    let row = trim_ticks(r, 0, 2 * Q as i64).remove(0);
    let before = s.debug_document_json();
    s.run_translated(row.id, row.args).unwrap();
    assert_eq!(s.debug_document_json(), before);
}

#[test]
fn region_split_on_a_looped_midi_region_is_refused_with_words() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    let region = the_midi_region(&s, seq, lane, r);
    let end = region.tick + region.duration;

    // Only strictly inside.
    refused(&s, split(r, region.tick as u64), "`tick`");
    refused(&s, split(r, end as u64), "`tick`");
    refused(&s, split(r, 999 * Q), "`tick`");

    // A plain split: worded as an audio region's.
    let label = midi_label(&s, seq, lane, r);
    let p = preview(&s, split(r, 2 * Q));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(
        p.items[0].change,
        format!("1 region → 2 regions, {label} split at 1.3.0")
    );

    // Looped, it is refused with the Split tool's words.
    let mut looped = region.clone();
    looped.ref_loops = 2;
    s.edit(
        EditCommand::Event {
            edit: vizdaw_ffi::edit::EventEdit::Replace {
                event: r,
                row: looped,
            },
        },
        None,
    )
    .unwrap();
    refused(
        &s,
        split(r, 2 * Q),
        core_model::command::region::UNLOOP_TO_SPLIT,
    );

    // Unlooped again, it splits: the notes after the cut go with the new
    // region.
    s.undo().unwrap();
    run(&s, split(r, 2 * Q));
    let parts = midi_regions(&s, seq, lane);
    assert_eq!(parts.len(), 2, "{parts:?}");
    let second = parts.iter().find(|e| e.id != r).unwrap();
    assert_eq!(second.tick, (2 * Q) as i64);
    assert_eq!(owned(&s, seq, lane, r).len(), 2);
    assert_eq!(owned(&s, seq, lane, second.id).len(), 2);
}

/// A song of one MIDI track: region A `[0, 4Q)` owning a note at `Q` and
/// a hidden note at `5Q`; region B `[2Q, 6Q)`, overlapping it, owning a
/// note at `3Q`; and a loose note at `Q + 1`. Returns the session and
/// `[seq, lane, a, a's note, a's hidden note, b, b's note, loose]`.
fn overlapping_song() -> (Arc<Session>, [u64; 8]) {
    use core_model::command::{Command, RegionCmd, SequenceCmd, apply};
    use core_model::document::{Document, DocumentRepr};
    use core_model::event::{EventBody, EventSpec};
    use core_model::ids::{AnyId, EventId, LaneId, SeqId};
    use core_model::time::Tick;
    let q = Q as i64;
    let note = |t: i64, p: u8| EventSpec::new(Tick(t), EventBody::note(p, 0x8000, Tick(q / 2)));
    let d = apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc;
    let insert = |d: &Document, tick: i64, len: i64, events: Vec<EventSpec>| {
        let a = apply(
            d,
            &Command::Region(RegionCmd::Insert {
                seq: SeqId(0),
                lane: LaneId(0),
                tick: Tick(tick),
                length: Tick(len),
                name: None,
                events,
            }),
        )
        .unwrap();
        let ids: Vec<u64> = a
            .report
            .created
            .iter()
            .filter_map(|id| match id {
                AnyId::Event(e) => Some(e.0),
                _ => None,
            })
            .collect();
        (a.doc, ids)
    };
    let (d, a_ids) = insert(&d, 0, 4 * q, vec![note(q, 60)]);
    let (d, b_ids) = insert(&d, 2 * q, 4 * q, vec![note(3 * q, 62)]);
    // Placed as they are: no command makes a hidden or a loose note.
    let mut repr = DocumentRepr::from(d);
    let mut place = |t: i64, p: u8, owner: Option<u64>| {
        let id = EventId(repr.counters.event);
        repr.counters.event += 1;
        let lane = &mut repr.sequences[0].lanes[0];
        let active = lane.active_take;
        let take = lane.takes.iter_mut().find(|t| t.id == active).unwrap();
        let mut e = note(t, p).with_id(id);
        e.region = owner.map(EventId);
        take.events.insert(e.key(), e);
        id.0
    };
    let hidden = place(5 * q, 64, Some(a_ids[0]));
    let loose = place(q + 1, 65, None);
    let d = Document::from_parts(repr).unwrap();
    let s = Session::from_document(d).unwrap();
    (
        s,
        [0, 0, a_ids[0], a_ids[1], hidden, b_ids[0], b_ids[1], loose],
    )
}

#[test]
fn region_delete_takes_hidden_notes() {
    let _g = serial();
    let (s, [seq, lane, a, a_note, hidden, b, b_note, loose]) = overlapping_song();
    let all = |s: &Session| -> Vec<u64> {
        s.lane_events(seq, lane)
            .unwrap()
            .events
            .into_iter()
            .map(|e| e.id)
            .collect()
    };
    let owner = |id: u64| {
        s.lane_events(seq, lane)
            .unwrap()
            .events
            .into_iter()
            .find(|e| e.id == id)
            .unwrap()
            .region
    };
    assert_eq!(owner(hidden), Some(a), "the hidden note is a's");
    assert_eq!(owner(b_note), Some(b), "the overlap's note is b's");
    assert_eq!(owner(loose), None, "the loose note is loose");
    assert_eq!(all(&s).len(), 6);
    run(&s, delete(a));
    let left = all(&s);
    for gone in [a, a_note, hidden] {
        assert!(!left.contains(&gone), "{gone} is deleted: {left:?}");
    }
    for kept in [b, b_note, loose] {
        assert!(left.contains(&kept), "{kept} stays: {left:?}");
    }
    assert_eq!(left.len(), 3);
    // One undo step brings all three back.
    s.undo().unwrap();
    assert_eq!(all(&s).len(), 6);
}

#[test]
fn region_mute_and_create_preview_equals_apply() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    let label = midi_label(&s, seq, lane, r);
    let cases: Vec<(Vec<PlannedRow>, String)> = vec![
        (mute(r, true), format!("{label} muted")),
        (mute(fx.own_region, true), "muted".into()),
        (
            create(
                seq,
                fx.own_synth_midi,
                3,
                vec![int("bars", 2), text("name", "Verse")],
            ),
            "0 regions → 1 region".into(),
        ),
        (create(seq, lane, 5, vec![]), "1 region → 2 regions".into()),
    ];
    for (plan, words) in cases {
        let p = preview(&s, plan.clone());
        assert!(!p.needs_yes, "{plan:?}: {p:?}");
        assert!(p.items[0].change.contains(&words), "{plan:?}: {p:?}");
        let previewed = s.debug_preview_document_json(plan.clone()).unwrap();
        run(&s, plan.clone());
        assert_eq!(s.debug_document_json(), previewed, "{plan:?}");
    }
    assert!(the_midi_region(&s, seq, lane, r).mute);
    assert!(the_region(&s, seq, fx.own_audio, fx.own_region).mute);
    // The new region: bar 3 for two bars, named, empty.
    let made = midi_regions(&s, seq, fx.own_synth_midi);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].tick, (8 * Q) as i64);
    assert_eq!(made[0].region_name.as_deref(), Some("Verse"));
    assert!(owned(&s, seq, fx.own_synth_midi, made[0].id).is_empty());
    // Bar 5 on the region's own track: one bar long.
    let fifth = midi_regions(&s, seq, lane)
        .into_iter()
        .find(|e| e.id != r)
        .unwrap();
    assert!(fifth.duration > 0);
    // Unmute.
    run(&s, mute(r, false));
    assert!(!the_midi_region(&s, seq, lane, r).mute);
    // Hostile input.
    refused(&s, mute(999_999, true), "`event`");
    let note = owned(&s, seq, lane, r)[0].id;
    refused(
        &s,
        mute(note, true),
        "`event` must be a MIDI or audio region",
    );
    refused(&s, planned("region.mute", vec![int("event", r)]), "`mute`");
    refused(
        &s,
        create(seq, fx.own_audio, 3, vec![]),
        "`lane` must be a MIDI or instrument track",
    );
    refused(&s, create(seq, 999_999, 3, vec![]), "`lane`");
    refused(&s, create(999_999, lane, 3, vec![]), "`seq`");
    refused(&s, create(seq, lane, 0, vec![]), "`bar`");
    refused(&s, create(seq, lane, -3, vec![]), "`bar`");
    refused(&s, create(seq, lane, i64::MAX, vec![]), "`bar`");
    refused(&s, create(seq, lane, 3, vec![int("bars", 0)]), "`bars`");
    refused(&s, create(seq, lane, 3, vec![int("bars", 65)]), "`bars`");
    refused(&s, create(seq, lane, 3, vec![signed("bars", -1)]), "`bars`");
    refused(
        &s,
        create(seq, lane, 3, vec![text("name", "a\u{200B}b")]),
        "`name`",
    );
}

#[test]
fn state_get_reads_back_midi_regions() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    let region = the_midi_region(&s, seq, lane, r);
    let rows = s.regions(seq, Some(lane)).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.kind, "midi");
    assert_eq!(row.event, r);
    assert_eq!(row.tick, region.tick);
    assert_eq!(row.length, region.duration as u64, "ticks, not frames");
    assert_eq!(row.media, None);
    assert!(!row.mute);
    assert_eq!(row.loop_count, 1);
    assert_eq!(row.events, 4);
    assert_eq!(
        format!("region \"{}\"", row.name),
        midi_label(&s, seq, lane, r)
    );
    // Muted, looped until the next region, and renamed: read back so.
    run(&s, mute(r, true));
    run(&s, rename(r, "Hook"));
    let mut looped = the_midi_region(&s, seq, lane, r);
    looped.ref_loops = 0;
    s.edit(
        EditCommand::Event {
            edit: vizdaw_ffi::edit::EventEdit::Replace {
                event: r,
                row: looped,
            },
        },
        None,
    )
    .unwrap();
    let row = &s.regions(seq, Some(lane)).unwrap()[0];
    assert!(row.mute);
    assert_eq!(row.loop_count, 0, "0 is until the next region");
    assert_eq!(row.name, "Hook");
    // Audio regions and references say their kind.
    let audio = &s.regions(seq, Some(fx.own_audio)).unwrap()[0];
    assert_eq!(
        (audio.kind.as_str(), audio.events, audio.loop_count),
        ("audio", 0, 1)
    );
    let all = s.regions(seq, None).unwrap();
    let reference = all
        .iter()
        .find(|x| x.event == fx.own_reference)
        .expect("the reference");
    assert_eq!(reference.kind, "reference");
}

#[test]
fn write_notes_follow_the_drawing_rule() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane) = (fx.seq, fx.own_synth_midi);
    // On an empty track: the notes get a region of their own.
    run(
        &s,
        planned(
            "midi.write_notes",
            vec![
                int("seq", seq),
                int("lane", lane),
                text(
                    "notes",
                    &format!("{}:72:{Q}:100;{}:74:{Q}:90", 8 * Q, 9 * Q),
                ),
            ],
        ),
    );
    let regions = midi_regions(&s, seq, lane);
    assert_eq!(regions.len(), 1, "{regions:?}");
    let notes: Vec<EventRow> = s
        .lane_events(seq, lane)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.kind == EventKindRow::Note)
        .collect();
    assert_eq!(notes.len(), 2);
    for n in &notes {
        assert_eq!(n.region, Some(regions[0].id), "{n:?}");
        assert!(regions[0].tick <= n.tick && n.tick < regions[0].tick + regions[0].duration);
    }
    // Inside an existing region: they join it.
    let r = fx.own_midi_region;
    run(
        &s,
        planned(
            "midi.write_notes",
            vec![
                int("seq", seq),
                int("lane", fx.own_midi),
                text("notes", &format!("{}:79:{}:100", Q / 2, Q / 4)),
            ],
        ),
    );
    assert_eq!(midi_regions(&s, seq, fx.own_midi).len(), 1);
    assert_eq!(owned(&s, seq, fx.own_midi, r).len(), 5);
}

fn looped(event: u64, choice: &str) -> Vec<PlannedRow> {
    planned(
        "region.loop",
        vec![int("event", event), text("loop", choice)],
    )
}

/// MIDI regions Task 18: `region.loop` previews what it applies, worded
/// as the menu names it, and refuses an audio region in the menu's words.
#[test]
fn region_loop_preview_equals_apply() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    let label = midi_label(&s, seq, lane, r);
    let cases = [
        ("4", 4, format!("{label} loops 4 times")),
        (
            "until_next",
            0,
            format!("{label} loops until the next region"),
        ),
        ("16", 16, format!("{label} loops 16 times")),
        ("off", 1, format!("{label} loop off")),
    ];
    for (choice, loops, words) in cases {
        let plan = looped(r, choice);
        let p = preview(&s, plan.clone());
        assert!(!p.needs_yes, "{choice}: {p:?}");
        assert!(p.items[0].change.contains(&words), "{choice}: {p:?}");
        let previewed = s.debug_preview_document_json(plan.clone()).unwrap();
        run(&s, plan);
        assert_eq!(s.debug_document_json(), previewed, "{choice}");
        assert_eq!(
            the_midi_region(&s, seq, lane, r).ref_loops,
            loops,
            "{choice}"
        );
    }
    // The same loop again changes nothing.
    let before = s.debug_document_json();
    run(&s, looped(r, "off"));
    assert_eq!(s.debug_document_json(), before);
    // An audio region is refused in the menu's words; hostile input too.
    refused(
        &s,
        looped(fx.own_region, "4"),
        "region.loop: Loop works on MIDI regions",
    );
    refused(&s, looped(999_999, "4"), "`event`");
    let note = owned(&s, seq, lane, r)[0].id;
    refused(
        &s,
        looped(note, "4"),
        "`event` must be a MIDI or audio region",
    );
    for bad in ["1", "17", "0", "02", "fill", ""] {
        refused(&s, looped(r, bad), "`loop`");
    }
    refused(&s, planned("region.loop", vec![int("event", r)]), "`loop`");
}

/// MIDI regions Task 18: the lighter copies after a looped region, read
/// through the session, stop at the next region on its track.
#[test]
fn loop_ghosts_read_through_the_session() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    assert!(s.loop_ghosts(seq, lane, r).unwrap().is_empty());
    let region = the_midi_region(&s, seq, lane, r);
    let (start, len) = (region.tick, region.duration);
    run(&s, looped(r, "3"));
    let spans: Vec<(i64, i64)> = s
        .loop_ghosts(seq, lane, r)
        .unwrap()
        .iter()
        .map(|g| (g.start, g.end))
        .collect();
    assert_eq!(
        spans,
        [
            (start + len, start + 2 * len),
            (start + 2 * len, start + 3 * len)
        ]
    );
    // Another track's id, or no region, is refused.
    assert!(s.loop_ghosts(seq, fx.own_synth_midi, r).is_err());
    assert!(s.loop_ghosts(seq, lane, 999_999).is_err());
}

fn join(events: &str) -> Vec<PlannedRow> {
    planned("region.join", vec![text("events", events)])
}

/// MIDI regions Task 19: `region.join` previews what it applies, worded
/// as a join, free on Co-Producer's own track, and refuses in the Edit
/// menu's words.
#[test]
fn region_join_preview_equals_apply() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    run(&s, create(seq, lane, 5, vec![]));
    let fifth = midi_regions(&s, seq, lane)
        .into_iter()
        .find(|e| e.id != r)
        .unwrap();
    let first = the_midi_region(&s, seq, lane, r);
    let notes = owned(&s, seq, lane, r).len();
    let label = midi_label(&s, seq, lane, r);
    let other = midi_label(&s, seq, lane, fifth.id);
    // Named later first: the earliest is still the one kept.
    let plan = join(&format!("{}, {}", fifth.id, r));
    let p = preview(&s, plan.clone());
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(
        p.items[0].change,
        format!("2 regions → 1 region, {label} joined with {other}")
    );
    let previewed = s.debug_preview_document_json(plan.clone()).unwrap();
    run(&s, plan);
    assert_eq!(s.debug_document_json(), previewed);
    let parts = midi_regions(&s, seq, lane);
    assert_eq!(parts.len(), 1, "{parts:?}");
    let joined = the_midi_region(&s, seq, lane, r);
    assert_eq!(joined.tick, first.tick);
    assert_eq!(joined.tick + joined.duration, fifth.tick + fifth.duration);
    assert_eq!(joined.region_name, first.region_name);
    assert_eq!(owned(&s, seq, lane, r).len(), notes);

    // Refusals, in the menu's words where it has them.
    let (s, fx) = fixture();
    let (seq, lane, r) = (fx.seq, fx.own_midi, fx.own_midi_region);
    run(&s, create(seq, lane, 5, vec![]));
    let fifth = midi_regions(&s, seq, lane)
        .into_iter()
        .find(|e| e.id != r)
        .unwrap()
        .id;
    use core_model::command::region::{
        JOIN_MIDI_ONLY, JOIN_NEEDS_TWO, JOIN_ONE_TRACK, JOIN_SAME_MUTE, UNLOOP_BETWEEN_TO_JOIN,
        UNLOOP_TO_JOIN,
    };
    refused(&s, join(&r.to_string()), JOIN_NEEDS_TWO);
    refused(&s, join(&format!("{r},{r}")), "`events`");
    refused(&s, join(&format!("{},{r}", fx.own_region)), JOIN_MIDI_ONLY);
    run(&s, create(seq, fx.own_synth_midi, 3, vec![]));
    let elsewhere = midi_regions(&s, seq, fx.own_synth_midi)[0].id;
    refused(&s, join(&format!("{r},{elsewhere}")), JOIN_ONE_TRACK);
    refused(&s, join(&format!("{r},999999")), "`events`");
    let note = owned(&s, seq, lane, r)[0].id;
    refused(&s, join(&format!("{r},{note}")), "`events`: event");
    refused(&s, join(""), "`events`");
    refused(&s, join("a,b"), "`events`");
    let many: Vec<String> = (1..=65).map(|i| i.to_string()).collect();
    refused(&s, join(&many.join(",")), "`events`");
    refused(&s, planned("region.join", vec![]), "`events`");
    // Fix round 1: mutes that differ, and a looped region in between.
    run(&s, mute(fifth, true));
    refused(&s, join(&format!("{r},{fifth}")), JOIN_SAME_MUTE);
    run(&s, mute(fifth, false));
    run(&s, create(seq, lane, 3, vec![]));
    let third = midi_regions(&s, seq, lane)
        .into_iter()
        .find(|e| e.id != r && e.id != fifth)
        .unwrap()
        .id;
    run(&s, looped(third, "until_next"));
    refused(&s, join(&format!("{r},{fifth}")), UNLOOP_BETWEEN_TO_JOIN);
    run(&s, looped(fifth, "2"));
    refused(&s, join(&format!("{r},{fifth}")), UNLOOP_TO_JOIN);
}
