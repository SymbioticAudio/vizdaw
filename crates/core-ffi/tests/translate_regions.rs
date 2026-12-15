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
        (delete(note), "`event` must be an audio region"),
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
