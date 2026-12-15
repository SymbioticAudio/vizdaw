//! The one ask rule (gap slice spec §5.3), one test per row, on the
//! fixture song (`vizdaw_ffi::co_producer_fixture`): what an approval
//! sheet item changes, and who owns it, decides whether it needs the
//! composer's yes. Offline, with the test plug-ins in the catalog, so the
//! fixture's inserts run.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, int, text};
use vizdaw_ffi::{Session, TrackKindRow};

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

fn planned(id: &str, args: Vec<vizdaw_ffi::control::ControlArg>) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: id.into(),
        args,
    }]
}

fn preview(s: &Session, plan: Vec<PlannedRow>) -> PreviewRow {
    s.co_producer_preview(plan).expect("the preview")
}

fn transpose(seq: u64, lane: u64, semitones: u64) -> Vec<PlannedRow> {
    planned(
        "modify.transpose_notes",
        vec![
            int("seq", seq),
            text("lanes", &lane.to_string()),
            int("semitones", semitones),
        ],
    )
}

fn quantize(seq: u64, lane: u64) -> Vec<PlannedRow> {
    planned(
        "modify.quantize_notes",
        vec![
            int("seq", seq),
            text("lanes", &lane.to_string()),
            text("grid", "1/16"),
        ],
    )
}

fn velocity(seq: u64, lane: u64) -> Vec<PlannedRow> {
    planned(
        "modify.velocity_notes",
        vec![
            int("seq", seq),
            text("lanes", &lane.to_string()),
            text("op", "set"),
            int("amount", 90),
        ],
    )
}

fn delete(seq: u64, lane: u64) -> Vec<PlannedRow> {
    planned("track.delete", vec![int("seq", seq), int("lane", lane)])
}

fn asks_all(p: &PreviewRow) -> bool {
    p.needs_yes && !p.items.is_empty() && p.items.iter().all(|i| i.composers_work)
}

#[test]
fn adding_moving_and_changing_notes_on_an_own_track_needs_no_yes() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(&s, transpose(fx.seq, fx.own_midi, 2));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert_eq!(p.items[0].change, "4 notes changed (pitch)");
    assert!(!p.items[0].composers_work);
    for plan in [quantize(fx.seq, fx.own_midi), velocity(fx.seq, fx.own_midi)] {
        let p = preview(&s, plan);
        assert!(!p.needs_yes, "{p:?}");
        assert_eq!(p.items.len(), 1, "{p:?}");
        assert!(p.items[0].change.starts_with("4 notes changed"), "{p:?}");
        assert!(!p.items[0].composers_work, "{p:?}");
    }
}

#[test]
fn the_same_note_change_on_a_composers_track_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    for plan in [
        transpose(fx.seq, fx.composers_midi, 2),
        quantize(fx.seq, fx.composers_midi),
        velocity(fx.seq, fx.composers_midi),
    ] {
        let p = preview(&s, plan);
        assert!(asks_all(&p), "{p:?}");
    }
}

#[test]
fn deleting_a_filled_own_track_asks_and_an_empty_one_does_not() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(&s, delete(fx.seq, fx.own_midi));
    assert!(asks_all(&p), "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert!(
        p.items[0].change.starts_with("deleted, with 4 notes"),
        "{p:?}"
    );
    // An empty track Co-Producer made goes without a yes.
    let before: Vec<u64> = s.lanes(fx.seq).unwrap().iter().map(|l| l.id).collect();
    s.co_producer_begin("an empty track".into()).unwrap();
    s.co_producer_enter("2026-12-14 13-00".into()).unwrap();
    s.new_track(fx.seq, TrackKindRow::Midi, None).unwrap();
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    let empty = s
        .lanes(fx.seq)
        .unwrap()
        .into_iter()
        .find(|l| !before.contains(&l.id))
        .expect("the new track");
    assert!(empty.co_producer);
    let p = preview(&s, delete(fx.seq, empty.id));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert_eq!(p.items[0].change, "deleted");
    assert!(!p.items[0].composers_work);
}

#[test]
fn song_wide_items_always_ask() {
    let _g = serial();
    let (s, fx) = fixture();
    let seq = int("seq", fx.seq);
    for plan in [
        planned(
            "marker.rename",
            vec![seq.clone(), int("index", 1), text("name", "Chorus")],
        ),
        planned(
            "transport.set_loop_range",
            vec![seq.clone(), int("start", 0), int("end", 16 * Q)],
        ),
        planned(
            "transport.insert_tempo",
            vec![seq.clone(), int("tick", 8 * Q), text("bpm", "100")],
        ),
    ] {
        let p = preview(&s, plan);
        assert!(asks_all(&p), "{p:?}");
    }
}

#[test]
fn the_named_rules_are_carried_over() {
    let names: Vec<&str> = vizdaw_ffi::co_producer_ask::RULES
        .iter()
        .map(|(n, _)| *n)
        .collect();
    assert_eq!(
        names,
        [
            "solo",
            "bus_cut",
            "feeds_composers_bus",
            "into_composers_strip",
            "synth_sound"
        ]
    );
}

#[test]
fn editing_a_copy_of_the_composers_track_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let before: Vec<u64> = s.lanes(fx.seq).unwrap().iter().map(|l| l.id).collect();
    s.co_producer_begin("a copy".into()).unwrap();
    s.co_producer_enter("2026-12-14 13-00".into()).unwrap();
    s.duplicate_track(fx.seq, fx.composers_midi).unwrap();
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    let copy = s
        .lanes(fx.seq)
        .unwrap()
        .into_iter()
        .find(|l| !before.contains(&l.id))
        .expect("the copy");
    assert!(
        !copy.co_producer,
        "a copy of the composer's track stays theirs"
    );
    let p = preview(&s, transpose(fx.seq, copy.id, 2));
    assert!(asks_all(&p), "{p:?}");
}
