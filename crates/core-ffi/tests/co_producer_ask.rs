//! The one ask rule (gap slice spec §5.3), one test per row, on the
//! fixture song (`vizdaw_ffi::co_producer_fixture`): what an approval
//! sheet item changes, and who owns it, decides whether it needs the
//! composer's yes. Offline, with the test plug-ins in the catalog, so the
//! fixture's inserts run.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, flag, int, text};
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

fn explicit(
    id: &str,
    seq: u64,
    lane: u64,
    more: Vec<vizdaw_ffi::control::ControlArg>,
) -> Vec<PlannedRow> {
    let mut args = vec![int("seq", seq), text("lanes", &lane.to_string())];
    args.extend(more);
    planned(id, args)
}

fn delete(seq: u64, lane: u64) -> Vec<PlannedRow> {
    planned("track.delete", vec![int("seq", seq), int("lane", lane)])
}

fn flags(seq: u64, lane: u64, mute: Option<bool>, solo: Option<bool>) -> Vec<PlannedRow> {
    let mut args = vec![int("seq", seq), int("lane", lane)];
    args.extend(mute.map(|m| flag("mute", m)));
    args.extend(solo.map(|s| flag("solo", s)));
    planned("track.set_flags", args)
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
        p.items[0]
            .change
            .starts_with("deleted, with 1 region and 4 notes"),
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
        planned("transport.clear_loop_range", vec![seq.clone()]),
        planned(
            "transport.insert_meter",
            vec![seq.clone(), int("tick", 8 * Q), text("meter", "3/4")],
        ),
        // Gap slice Task 11.
        planned(
            "transport.set_tempo",
            vec![seq.clone(), int("index", 1), text("shape", "s_curve")],
        ),
        planned(
            "transport.set_meter",
            vec![seq.clone(), int("index", 1), text("meter", "3/4")],
        ),
        planned("transport.remove_tempo", vec![seq.clone(), int("index", 1)]),
        planned("transport.remove_meter", vec![seq.clone(), int("index", 1)]),
        planned(
            "marker.move",
            vec![seq.clone(), int("index", 1), int("tick", 32 * Q)],
        ),
    ] {
        let p = preview(&s, plan);
        assert!(!p.items.is_empty() && asks_all(&p), "{p:?}");
    }
}

/// Gap slice Task 11 (Task 3 review carry): a marker item asks in its own
/// right, alone on the sheet (spec §12 C4); `base_rule`'s unit tests
/// cover one the diff pairs as added.
#[test]
fn a_marker_item_asks_on_its_own() {
    let _g = serial();
    let (s, fx) = fixture();
    let seq = int("seq", fx.seq);
    let p = preview(
        &s,
        planned(
            "marker.move",
            vec![seq.clone(), int("index", 1), int("tick", 32 * Q)],
        ),
    );
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert_eq!(p.items[0].thing, "Marker 1, Verse");
    assert_eq!(p.items[0].change, "moved to 9.1.0");
    assert!(p.items[0].composers_work, "{p:?}");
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
            "synth_sound",
            "loop_layers",
            "loop_output",
            "unlock"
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

#[test]
fn soloing_any_track_asks_and_muting_an_own_track_does_not() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(&s, flags(fx.seq, fx.own_midi, None, Some(true)));
    assert!(p.needs_yes);
    assert!(
        p.items
            .iter()
            .any(|i| i.change == "soloed: other tracks are silent while it's on"),
        "{p:?}"
    );
    let p = preview(&s, flags(fx.seq, fx.own_midi, Some(true), None));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items[0].change, "muted");
    let p = preview(&s, flags(fx.seq, fx.composers_midi, Some(true), None));
    assert!(asks_all(&p), "{p:?}");
}

#[test]
fn renaming_a_composers_strip_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let rename = |strip: u64| {
        planned(
            "mixer.rename_strip",
            vec![int("strip", strip), text("name", "Room")],
        )
    };
    let p = preview(&s, rename(fx.composers_strip));
    assert!(asks_all(&p), "{p:?}");
    assert!(p.items[0].change.contains("Room"), "{p:?}");
    let p = preview(&s, rename(fx.own_bus));
    assert!(!p.needs_yes, "{p:?}");
}

#[test]
fn lane_settings_on_an_own_track_need_no_yes_and_on_a_composers_track_ask() {
    let _g = serial();
    let (s, fx) = fixture();
    let shift = |lane: u64| {
        planned(
            "lane.set_play_shift",
            vec![int("seq", fx.seq), int("lane", lane), int("ticks", 120)],
        )
    };
    let quantize = |lane: u64| {
        planned(
            "lane.set_play_quantize",
            vec![int("seq", fx.seq), int("lane", lane), text("grid", "1/16")],
        )
    };
    let p = preview(&s, shift(fx.own_midi));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items[0].change, "play shift 0 → 120 ticks");
    let p = preview(&s, quantize(fx.own_midi));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items[0].change, "play quantize off → 1/16");
    for plan in [shift(fx.composers_midi), quantize(fx.composers_midi)] {
        let p = preview(&s, plan);
        assert!(asks_all(&p), "{p:?}");
    }
}

#[test]
fn moving_own_notes_by_modify_needs_no_yes() {
    let _g = serial();
    let (s, fx) = fixture();
    let plans = [
        explicit(
            "modify.move_notes",
            fx.seq,
            fx.own_midi,
            vec![int("ticks", 240)],
        ),
        explicit(
            "modify.length_notes",
            fx.seq,
            fx.own_midi,
            vec![text("op", "scale"), int("amount", 50)],
        ),
        explicit(
            "modify.humanize_notes",
            fx.seq,
            fx.own_midi,
            vec![int("timing_ticks", 40), int("velocity", 10), int("seed", 3)],
        ),
        explicit(
            "modify.velocity_notes",
            fx.seq,
            fx.own_midi,
            vec![flag("release", true), text("op", "set"), int("amount", 40)],
        ),
        explicit(
            "modify.quantize_notes",
            fx.seq,
            fx.own_midi,
            vec![text("grid", "1/16"), text("groove", "0,30")],
        ),
        explicit(
            "modify.velocity_notes",
            fx.seq,
            fx.own_midi,
            vec![text("limit", "5,20")],
        ),
        explicit(
            "modify.velocity_notes",
            fx.seq,
            fx.own_midi,
            vec![text("compress", "10,30")],
        ),
    ];
    for plan in plans {
        let id = plan[0].id.clone();
        let p = preview(&s, plan);
        assert!(!p.needs_yes, "{id}: {p:?}");
        assert_eq!(p.items.len(), 1, "{id}: {p:?}");
        assert!(p.items[0].change.contains("changed"), "{id}: {p:?}");
        assert!(!p.items[0].composers_work, "{id}: {p:?}");
    }
    // The release velocity change is named.
    let p = preview(
        &s,
        explicit(
            "modify.velocity_notes",
            fx.seq,
            fx.own_midi,
            vec![flag("release", true), text("op", "set"), int("amount", 40)],
        ),
    );
    assert!(p.items[0].change.contains("release velocity"), "{p:?}");
    // The same moves on the composer's track ask.
    let p = preview(
        &s,
        explicit(
            "modify.move_notes",
            fx.seq,
            fx.composers_midi,
            vec![int("ticks", 240)],
        ),
    );
    assert!(asks_all(&p), "{p:?}");
}

#[test]
fn thinning_own_notes_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(
        &s,
        explicit(
            "modify.thin_notes",
            fx.seq,
            fx.own_midi,
            vec![int("keep_every", 2)],
        ),
    );
    assert!(asks_all(&p), "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert_eq!(p.items[0].change, "4 notes → 2 notes");
    let p = preview(
        &s,
        explicit("modify.thin_notes", fx.seq, fx.composers_midi, vec![]),
    );
    assert!(asks_all(&p), "{p:?}");
}

#[test]
fn a_same_tracks_copy_of_the_composers_tracks_is_the_composers() {
    let _g = serial();
    let (s, fx) = fixture();
    let source = s.lanes(fx.seq).unwrap();
    let before: Vec<u64> = s
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .map(|q| q.id)
        .collect();
    s.co_producer_begin("same tracks".into()).unwrap();
    s.co_producer_enter("2026-12-14 13-00".into()).unwrap();
    s.new_sequence_from_template(
        "Verse".into(),
        vizdaw_ffi::SequenceTemplate::SameLanesAs { seq: fx.seq },
    )
    .unwrap();
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    let made = s
        .snapshot()
        .unwrap()
        .sequences
        .into_iter()
        .find(|q| !before.contains(&q.id))
        .expect("the new sequence");
    let copies = s.lanes(made.id).unwrap();
    assert_eq!(copies.len(), source.len());
    // The copies are in the source's order, each with its source's name
    // and owner.
    for (src, copy) in source.iter().zip(&copies) {
        assert_eq!(copy.name, src.name, "{copy:?}");
        assert_eq!(copy.co_producer, src.co_producer, "{copy:?}");
    }
    let at = |lane: u64| source.iter().position(|l| l.id == lane).unwrap();
    let composers = &copies[at(fx.composers_midi)];
    assert!(!composers.co_producer, "{composers:?}");
    assert!(!composers.name.ends_with(" (Co-Producer)"), "{composers:?}");
    // Lane 0 (the new sequence's own first track) follows its source too.
    assert!(!copies[0].co_producer, "{:?}", copies[0]);
    let own = &copies[at(fx.own_midi)];
    assert!(own.co_producer, "{own:?}");
    assert!(own.name.ends_with(" (Co-Producer)"), "{own:?}");
    // Editing the copy of the composer's track asks; the own copy does not.
    let p = preview(&s, flags(made.id, composers.id, Some(true), None));
    assert!(asks_all(&p), "{p:?}");
    let p = preview(&s, flags(made.id, own.id, Some(true), None));
    assert!(!p.needs_yes, "{p:?}");
}

/// Gap slice Task 12: adding, renaming and choosing on Co-Producer's own
/// drum rows and takes need no yes; removing a row or a take asks, and so
/// does splitting a row (accepted, pre-flight F8: the row leaves the
/// drum track, which reads as a removal; backlog: own to own moves need no
/// yes). The composer's own tracks always ask.
#[test]
fn own_rows_and_takes_change_freely_and_removals_ask() {
    let _g = serial();
    let (s, fx) = fixture();
    let row = vec![int("row", fx.own_drum_row)];
    let on_drum = |more: Vec<vizdaw_ffi::control::ControlArg>| {
        let mut args = vec![int("seq", fx.seq), int("lane", fx.own_drum)];
        args.extend(more);
        args
    };
    let on_takes = |take: u64, more: Vec<vizdaw_ffi::control::ControlArg>| {
        let mut args = vec![
            int("seq", fx.seq),
            int("lane", fx.own_takes),
            int("take", take),
        ];
        args.extend(more);
        args
    };
    for (id, args) in [
        (
            "drum.add_row",
            on_drum(vec![text("name", "Hat"), int("pitch", 42)]),
        ),
        ("drum.rename_row", {
            let mut a = row.clone();
            a.push(text("name", "Kick 2"));
            on_drum(a)
        }),
        ("track.choose_take", on_takes(fx.own_first_take, vec![])),
        (
            "track.rename_take",
            on_takes(fx.own_take, vec![text("name", "Best")]),
        ),
    ] {
        let p = preview(&s, planned(id, args));
        assert!(!p.needs_yes, "{id}: {p:?}");
        assert!(p.items.iter().all(|i| !i.composers_work), "{id}: {p:?}");
    }
    for (id, args) in [
        ("drum.remove_row", on_drum(row.clone())),
        ("track.delete_take", on_takes(fx.own_take, vec![])),
        // Accepted (F8): the row leaves the drum track.
        ("drum.split_row", on_drum(row.clone())),
    ] {
        let p = preview(&s, planned(id, args));
        assert!(p.needs_yes, "{id}: {p:?}");
    }
    // On the composer's tracks they ask: choosing a take there.
    let lane = fx.composers_midi;
    s.edit(
        vizdaw_ffi::edit::EditCommand::Lane {
            edit: vizdaw_ffi::edit::LaneEdit::AddTake {
                seq: fx.seq,
                lane,
                name: "Take 2".into(),
            },
        },
        None,
    )
    .unwrap();
    let t = s
        .lanes(fx.seq)
        .unwrap()
        .into_iter()
        .find(|l| l.id == lane)
        .unwrap()
        .takes;
    let first = t.first().unwrap().id;
    let p = preview(
        &s,
        planned(
            "track.choose_take",
            vec![int("seq", fx.seq), int("lane", lane), int("take", first)],
        ),
    );
    assert!(asks_all(&p), "{p:?}");
}

/// Lists the fake synth's MIDI port for a test, and takes it away again.
struct FakeSynth;

impl FakeSynth {
    fn listed() -> Self {
        vizdaw_ffi::host::set_fake_synth(Some(0.0));
        FakeSynth
    }
}

impl Drop for FakeSynth {
    fn drop(&mut self) {
        vizdaw_ffi::host::set_fake_synth(None);
    }
}

/// Gap slice Task 13: a destination is song-wide, so every one of its
/// items asks in its own right, a new one ("added") included.
#[test]
fn destination_edits_always_ask() {
    let _g = serial();
    let _synth = FakeSynth::listed();
    let (s, fx) = fixture();
    let ext = || int("dest", fx.ext_dest);
    let port = core_engine::offline::FAKE_SYNTH_PORT;
    let thing = "Destination \"Hardware Synth\"";
    for (id, args, change) in [
        (
            "destination.set_return_latency",
            vec![ext(), text("ms", "12")],
            "return latency 0 ms → 12 ms",
        ),
        (
            "destination.set_midi_mix",
            vec![ext(), int("volume", 90)],
            "MIDI mix volume none → 90",
        ),
        (
            "destination.set_midi_mix",
            vec![ext(), int("pan", 20), flag("mute", true)],
            "MIDI mix pan none → 20, MIDI mix mute off → on",
        ),
        (
            "destination.set_mpe",
            vec![ext(), text("zone", "lower")],
            "MPE changed",
        ),
        (
            "destination.edit_midi",
            vec![
                ext(),
                text("name", "Hardware Synth"),
                text("port", port),
                int("channel", 4),
            ],
            "edited",
        ),
    ] {
        let p = preview(&s, planned(id, args));
        assert!(asks_all(&p), "{id}: {p:?}");
        assert_eq!(p.items.len(), 1, "{id}: {p:?}");
        assert_eq!(
            (p.items[0].thing.as_str(), p.items[0].change.as_str()),
            (thing, change),
            "{id}"
        );
    }
    // A new destination is an add, and still asks.
    let p = preview(
        &s,
        planned(
            "destination.add_midi",
            vec![text("name", "Second Synth"), text("port", port)],
        ),
    );
    assert!(asks_all(&p), "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert_eq!(
        (p.items[0].thing.as_str(), p.items[0].change.as_str()),
        ("Destination \"Second Synth\"", "added")
    );
}

/// Gap slice Task 13: a track's input, monitor, input effects, MPE and
/// Track Synth follow the track's owner: Co-Producer's own need no yes,
/// the composer's ask.
#[test]
fn own_lane_input_settings_need_no_yes() {
    let _g = serial();
    let (s, fx) = fixture();
    let chain = r#"[{"kind": {"transpose": {"semitones": 12}}}]"#;
    let on = |lane: u64, id: &'static str, more: Vec<vizdaw_ffi::control::ControlArg>| {
        let mut args = vec![int("seq", fx.seq), int("lane", lane)];
        args.extend(more);
        planned(id, args)
    };
    let settings = |lane: u64| {
        vec![
            on(
                lane,
                "lane.set_input",
                vec![text("kind", "audio"), int("channel", 2)],
            ),
            on(lane, "lane.set_monitor", vec![text("mode", "off")]),
            on(lane, "lane.set_input_fx", vec![text("chain", chain)]),
            on(lane, "lane.set_mpe", vec![text("zone", "lower")]),
        ]
    };
    let words = [
        "input In 1 → In 2",
        "monitor auto → off",
        "input effects changed",
        "MPE on",
    ];
    // The audio track takes an audio input; the MIDI ones the others.
    let own_audio = on(
        fx.own_audio,
        "lane.set_input",
        vec![text("kind", "audio"), int("channel", 2)],
    );
    let p = preview(&s, own_audio);
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items[0].change, words[0]);
    for (i, plan) in settings(fx.own_midi).into_iter().enumerate().skip(1) {
        let p = preview(&s, plan);
        assert!(!p.needs_yes, "{p:?}");
        assert_eq!(p.items.len(), 1, "{p:?}");
        assert_eq!(p.items[0].change, words[i]);
        assert!(!p.items[0].composers_work);
    }
    for plan in settings(fx.composers_midi)
        .into_iter()
        .chain(settings(fx.composers_audio))
    {
        let p = preview(&s, plan);
        assert!(asks_all(&p), "{p:?}");
    }
    // Track Synth on Co-Producer's own MIDI track sets up an audio track
    // of its own; no yes.
    let p = preview(&s, on(fx.own_synth_midi, "lane.track_synth", vec![]));
    assert!(!p.needs_yes, "{p:?}");
    assert!(
        p.items
            .iter()
            .any(|i| i.change.contains("tracks its synth")),
        "{p:?}"
    );
}

/// Gap slice Task 14: fades are not content, so removing an own region's
/// fades, or setting or removing an own crossfade, needs no yes; on the
/// composer's region it asks.
#[test]
fn removing_own_fades_needs_no_yes() {
    let _g = serial();
    let (s, fx) = fixture();
    let remove = |event: u64| {
        planned(
            "region.remove_fades",
            vec![text("events", &event.to_string())],
        )
    };
    let p = preview(&s, remove(fx.own_region));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    let later = vec![
        int("seq", fx.seq),
        int("lane", fx.own_crossfade_audio),
        int("event", fx.own_crossfade_region),
    ];
    let mut set = later.clone();
    set.push(text("length_ms", "20"));
    for plan in [
        planned("region.crossfade", set),
        planned("region.remove_crossfade", later),
    ] {
        let id = plan[0].id.clone();
        let p = preview(&s, plan);
        assert!(!p.needs_yes, "{id}: {p:?}");
        assert!(!p.items.is_empty(), "{id}: {p:?}");
    }
    let p = preview(&s, remove(fx.composers_region));
    assert!(asks_all(&p), "{p:?}");
}

/// Gap slice Task 15: removing media asks even when only Co-Producer's
/// own track uses it, and the sheet counts the regions that go with it.
#[test]
fn removing_media_used_on_own_tracks_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(
        &s,
        planned("media.remove", vec![int("media", fx.own_media)]),
    );
    assert!(p.needs_yes, "{p:?}");
    assert!(
        p.items
            .iter()
            .any(|i| i.thing == "Media \"loop\"" && i.change == "removed, with 1 region"),
        "{p:?}"
    );
    // Every item asks in its own right, the own track's region included.
    assert!(p.items.iter().all(|i| i.composers_work), "{p:?}");
}

/// Gap slice Task 15: the song's own settings and the media pool are
/// song-wide: each asks, whoever asked for it.
#[test]
fn song_wide_settings_always_ask() {
    let _g = serial();
    let (s, fx) = fixture();
    for plan in [
        planned("file.set_song_info", vec![text("title", "Night Drive")]),
        planned("transport.set_click", vec![flag("on", true)]),
        planned(
            "media.rename",
            vec![int("media", fx.own_media), text("name", "Lead")],
        ),
    ] {
        let id = plan[0].id.clone();
        let p = preview(&s, plan);
        assert!(asks_all(&p), "{id}: {p:?}");
    }
}

/// Runs `id` through the translator table inside one Co-Producer request
/// (begin, enter, run, leave, end): the step is Co-Producer's.
fn as_co_producer(s: &Session, id: &str, args: Vec<vizdaw_ffi::control::ControlArg>) {
    s.co_producer_begin("final review".into()).unwrap();
    s.co_producer_enter("2026-12-15 10-00".into()).unwrap();
    let r = s.run_translated(id.into(), args);
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    r.unwrap_or_else(|e| panic!("{id}: {e:?}"));
}

/// The tracks of `seq` not in `before`.
fn new_tracks(s: &Session, seq: u64, before: &[u64]) -> Vec<vizdaw_ffi::LaneRow> {
    s.lanes(seq)
        .unwrap()
        .into_iter()
        .filter(|l| !before.contains(&l.id))
        .collect()
}

fn track_ids(s: &Session, seq: u64) -> Vec<u64> {
    s.lanes(seq).unwrap().iter().map(|l| l.id).collect()
}

/// Final review I1: a row Co-Producer splits off the composer's drum
/// track makes a track that holds the composer's notes, so it is the
/// composer's: moving its notes asks. A split of Co-Producer's own row
/// stays Co-Producer's.
#[test]
fn a_split_of_the_composers_drum_row_stays_the_composers() {
    use vizdaw_ffi::drum::DrumEdit;
    use vizdaw_ffi::edit::EditCommand;
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane) = (fx.seq, fx.composers_midi);
    // The composer's MIDI track becomes a drum track: a row for each of
    // its notes, C4 the first.
    s.edit(
        EditCommand::Drum {
            edit: DrumEdit::MarkLane {
                seq,
                lane,
                drum: true,
            },
        },
        None,
    )
    .unwrap();
    let row = s
        .drum_lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.lane == lane)
        .and_then(|l| l.rows.into_iter().find(|r| r.note == 60))
        .expect("the composer's row")
        .id;
    let split = |lane: u64, row: u64| {
        let before = track_ids(&s, seq);
        as_co_producer(
            &s,
            "drum.split_row",
            vec![int("seq", seq), int("lane", lane), int("row", row)],
        );
        let mut made = new_tracks(&s, seq, &before);
        assert_eq!(made.len(), 1, "{made:?}");
        made.remove(0)
    };
    let theirs = split(lane, row);
    assert!(!theirs.co_producer, "{theirs:?}");
    let moved = planned(
        "midi.move_notes",
        vec![
            int("seq", seq),
            int("lane", theirs.id),
            int("start", 0),
            int("end", 4 * Q),
            int("ticks", 120),
        ],
    );
    let p = preview(&s, moved);
    assert!(asks_all(&p), "{p:?}");

    let own = split(fx.own_drum, fx.own_drum_row);
    assert!(own.co_producer, "{own:?}");
    let p = preview(
        &s,
        planned(
            "midi.write_notes",
            vec![
                int("seq", seq),
                int("lane", own.id),
                text("notes", "0:36:960:100"),
            ],
        ),
    );
    assert!(!p.needs_yes, "{p:?}");
}

/// Final review I3: deleting a track of Co-Producer's that holds only
/// controller points takes them away, so it asks and says what goes. An
/// empty own track still goes without a yes.
#[test]
fn deleting_an_own_track_of_controller_points_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let seq = fx.seq;
    let before = track_ids(&s, seq);
    s.co_producer_begin("a controller track".into()).unwrap();
    s.co_producer_enter("2026-12-14 13-00".into()).unwrap();
    s.new_track(seq, TrackKindRow::Midi, None).unwrap();
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    let made = new_tracks(&s, seq, &before);
    let lane = made[0].id;
    assert!(made[0].co_producer);
    let p = preview(&s, delete(seq, lane));
    assert!(!p.needs_yes, "an empty own track: {p:?}");

    as_co_producer(
        &s,
        "midi.write_controller",
        vec![
            int("seq", seq),
            int("lane", lane),
            text("kind", "cc"),
            int("number", 1),
            text("points", "0:0;960:64;1920:127"),
        ],
    );
    let p = preview(&s, delete(seq, lane));
    assert!(asks_all(&p), "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    // The points are in a region of their own (MIDI regions Task 17
    // counts it).
    assert_eq!(
        p.items[0].change,
        "deleted, with 1 region and 3 controller points"
    );
}

/// Final review I4: pointing Co-Producer's own MIDI track at a MIDI
/// destination that is not Co-Producer's instrument asks (the composer's
/// instrument, an external destination, the Built-in Synth); at
/// Co-Producer's own instrument it does not.
#[test]
fn pointing_an_own_track_at_the_composers_instrument_asks() {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let _g = serial();
    let (s, fx) = fixture();
    let seq = fx.seq;
    // A new MIDI track with nothing to play, then an instrument of the
    // test synth on it: the composer's, or inside a request Co-Producer's.
    let instrument = |s: &Session| -> u64 {
        let before = track_ids(s, seq);
        s.new_track(seq, TrackKindRow::Midi, None).unwrap();
        let lane = new_tracks(s, seq, &before)[0].id;
        s.edit(
            EditCommand::Lane {
                edit: LaneEdit::SetDest {
                    seq,
                    lane,
                    dest: None,
                },
            },
            None,
        )
        .unwrap();
        let dests: Vec<u64> = s.destinations().unwrap().iter().map(|d| d.id).collect();
        s.run_mixer(
            "track.set_instrument".into(),
            vec![
                int("seq", seq),
                int("lane", lane),
                text("plugin", "clap:vizdaw.test.synth4"),
            ],
        )
        .unwrap();
        s.destinations()
            .unwrap()
            .into_iter()
            .find(|d| !dests.contains(&d.id))
            .expect("the new instrument")
            .id
    };
    let composers = instrument(&s);
    s.co_producer_begin("an instrument".into()).unwrap();
    s.co_producer_enter("2026-12-15 10-00".into()).unwrap();
    let own = instrument(&s);
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    // Co-Producer's track plays nothing first (a new MIDI track plays the
    // external destination).
    as_co_producer(
        &s,
        "lane.set_destination",
        vec![
            int("seq", seq),
            int("lane", fx.own_synth_midi),
            text("destination", "none"),
        ],
    );

    let point = |dest: u64| {
        planned(
            "lane.set_destination",
            vec![
                int("seq", seq),
                int("lane", fx.own_synth_midi),
                int("destination", dest),
            ],
        )
    };
    for dest in [composers, fx.ext_dest, fx.synth_dest] {
        let p = preview(&s, point(dest));
        assert!(asks_all(&p), "destination {dest}: {p:?}");
    }
    let p = preview(&s, point(own));
    assert!(!p.needs_yes, "{p:?}");
    assert!(p.items.iter().all(|i| !i.composers_work), "{p:?}");
}

/// MIDI regions Task 17: every region edit on MIDI region `r` (on its
/// track `lane`), with `to` another track of the region's kind for the
/// move; the delete last.
fn midi_region_edits(r: u64, seq: u64, lane: u64) -> Vec<Vec<PlannedRow>> {
    vec![
        planned("region.rename", vec![int("event", r), text("name", "Hook")]),
        planned("region.move", vec![int("event", r), int("tick", 8 * Q)]),
        planned(
            "region.trim",
            vec![int("event", r), int("tick", 0), int("length_ticks", 2 * Q)],
        ),
        planned("region.split", vec![int("event", r), int("tick", 2 * Q)]),
        planned("region.mute", vec![int("event", r), flag("mute", true)]),
        planned("region.loop", vec![int("event", r), text("loop", "4")]),
        planned(
            "region.create",
            vec![int("seq", seq), int("lane", lane), int("bar", 5)],
        ),
        planned("region.delete", vec![int("event", r)]),
    ]
}

#[test]
fn region_edits_on_the_composers_track_ask() {
    let _g = serial();
    let (s, fx) = fixture();
    for plan in midi_region_edits(fx.composers_midi_region, fx.seq, fx.composers_midi) {
        let p = preview(&s, plan.clone());
        assert!(asks_all(&p), "{plan:?}: {p:?}");
    }
}

#[test]
fn region_edits_on_its_own_track_are_free() {
    let _g = serial();
    let (s, fx) = fixture();
    let mut plans = midi_region_edits(fx.own_midi_region, fx.seq, fx.own_midi);
    let delete = plans.pop().unwrap();
    for plan in plans {
        let p = preview(&s, plan.clone());
        assert!(!p.needs_yes, "{plan:?}: {p:?}");
        assert!(!p.items.is_empty(), "{plan:?}: {p:?}");
        assert!(p.items.iter().all(|i| !i.composers_work), "{plan:?}: {p:?}");
    }
    // Deleting takes its notes away: that asks.
    let p = preview(&s, delete);
    assert!(p.needs_yes, "{p:?}");
    assert!(p.items[0].change.contains("deleted"), "{p:?}");
    // A move onto the composer's track asks.
    let p = preview(
        &s,
        planned(
            "region.move",
            vec![
                int("event", fx.own_midi_region),
                int("tick", 8 * Q),
                int("lane", fx.composers_midi),
            ],
        ),
    );
    assert!(p.needs_yes, "{p:?}");
}

/// MIDI regions Task 19: joining Co-Producer's own regions takes nothing
/// away, so it needs no yes; joining the composer's asks.
#[test]
fn a_join_is_free_on_its_own_track_and_asks_on_the_composers() {
    let _g = serial();
    let (s, fx) = fixture();
    let [a, b] = fx.own_take_regions;
    let p = preview(
        &s,
        planned("region.join", vec![text("events", &format!("{a},{b}"))]),
    );
    assert!(!p.needs_yes, "{p:?}");
    assert!(p.items.iter().all(|i| !i.composers_work), "{p:?}");
    assert!(p.items[0].change.contains("joined with"), "{p:?}");
    // A second region on the composer's track, made by the composer.
    s.edit(
        vizdaw_ffi::edit::EditCommand::Region {
            edit: vizdaw_ffi::edit::RegionEdit::Insert {
                seq: fx.seq,
                lane: fx.composers_midi,
                tick: 16 * Q as i64,
                length: 4 * Q as i64,
                name: None,
                events: vec![],
            },
        },
        None,
    )
    .unwrap();
    let second = s
        .lane_events(fx.seq, fx.composers_midi)
        .unwrap()
        .events
        .into_iter()
        .find(|e| {
            e.kind == vizdaw_ffi::events::EventKindRow::MidiRegion
                && e.id != fx.composers_midi_region
        })
        .unwrap()
        .id;
    let p = preview(
        &s,
        planned(
            "region.join",
            vec![text(
                "events",
                &format!("{},{second}", fx.composers_midi_region),
            )],
        ),
    );
    assert!(asks_all(&p), "{p:?}");
}

/// `track.set_flags` with one flag.
fn set_flag(seq: u64, lane: u64, name: &str, on: bool) -> Vec<PlannedRow> {
    let args = vec![int("seq", seq), int("lane", lane), flag(name, on)];
    planned("track.set_flags", args)
}

/// Runs `plan` as the composer's own commands.
fn by_hand(s: &Session, plan: Vec<PlannedRow>) {
    for p in plan {
        s.run_translated(p.id, p.args).unwrap();
    }
}

/// Hide and Lock Tracks, Task 7: unlocking needs the composer's yes,
/// whoever's track it is, and no standing yes answers for it.
#[test]
fn unlocking_always_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, own, theirs) = (fx.seq, fx.own_midi, fx.composers_midi);
    // Locking and hiding are changes like any other: its own track's need
    // no yes.
    for name in ["locked", "hidden"] {
        let p = preview(&s, set_flag(seq, own, name, true));
        assert!(!p.needs_yes && !p.always_asks, "{p:?}");
        assert_eq!(p.items.len(), 1, "{p:?}");
        assert_eq!(p.items[0].change, name);
        let p = preview(&s, set_flag(seq, theirs, name, true));
        assert!(asks_all(&p) && !p.always_asks, "{p:?}");
    }
    by_hand(&s, set_flag(seq, own, "locked", true));
    by_hand(&s, set_flag(seq, theirs, "locked", true));
    for lane in [own, theirs] {
        let p = preview(&s, set_flag(seq, lane, "locked", false));
        assert!(asks_all(&p) && p.always_asks, "{p:?}");
        assert_eq!(p.items.len(), 1, "{p:?}");
        assert_eq!(p.items[0].change, "unlocked");
    }
    // Unlock, edit and lock again in one request.
    let mut plan = set_flag(seq, own, "locked", false);
    plan.extend(transpose(seq, own, 2));
    plan.extend(set_flag(seq, own, "locked", true));
    let p = preview(&s, plan);
    assert!(p.needs_yes && p.always_asks, "{p:?}");
    let asks: Vec<bool> = p.items.iter().map(|i| i.composers_work).collect();
    assert_eq!(asks, [true, false, false], "{p:?}");
    // With another flag in the same command.
    let mut plan = set_flag(seq, own, "locked", false);
    plan[0].args.push(flag("mute", true));
    let p = preview(&s, plan);
    assert!(asks_all(&p) && p.always_asks, "{p:?}");
    // A lock that stays asks for nothing.
    let p = preview(&s, flags(seq, own, Some(true), None));
    assert!(!p.needs_yes && !p.always_asks, "{p:?}");
}

/// Undoing its own step gives the composer's song back and needs no yes,
/// unless it unlocks a track.
#[test]
fn an_undo_that_unlocks_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    s.co_producer_begin("lock it".into()).unwrap();
    s.co_producer_enter("2026-12-30 13-00".into()).unwrap();
    by_hand(&s, set_flag(fx.seq, fx.own_midi, "locked", true));
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    let p = preview(&s, planned("edit.undo", vec![]));
    assert!(p.needs_yes && p.always_asks, "{p:?}");
    s.undo().unwrap();
    let p = preview(&s, planned("edit.redo", vec![]));
    assert!(!p.always_asks, "it locks: {p:?}");
}

/// A name that reads like the word unlocks nothing.
#[test]
fn a_track_named_unlocked_asks_as_any_other() {
    let _g = serial();
    let (s, fx) = fixture();
    let mut args = vec![int("seq", fx.seq), int("lane", fx.own_midi)];
    args.push(text("name", "a, unlocked, b"));
    let p = preview(&s, planned("track.rename", args));
    assert!(!p.needs_yes, "{p:?}");
    assert!(!p.always_asks, "{p:?}");
}

/// The lock's own words reach Co-Producer.
#[test]
fn co_producer_is_told_a_track_is_locked() {
    let _g = serial();
    let (s, fx) = fixture();
    let lane = fx.composers_midi;
    let name = {
        let rows = s.lanes(fx.seq).unwrap();
        rows.into_iter().find(|l| l.id == lane).unwrap().name
    };
    by_hand(&s, set_flag(fx.seq, lane, "locked", true));
    let before = s.debug_document_json();
    let args = vec![
        int("seq", fx.seq),
        int("lane", lane),
        text("notes", &format!("0:60:{Q}:100")),
    ];
    let told = format!("{name} is locked. Nothing was changed.");
    for plan in [
        planned("midi.write_notes", args),
        transpose(fx.seq, lane, 2),
        delete(fx.seq, lane),
    ] {
        let p = plan[0].clone();
        for r in [
            s.co_producer_preview(plan).map(|_| ()),
            s.run_translated(p.id.clone(), p.args).map(|_| ()),
        ] {
            match r {
                Err(vizdaw_ffi::VizError::Model { message }) => {
                    assert_eq!(message, told, "{}", p.id)
                }
                other => panic!("{}: {other:?}", p.id),
            }
        }
    }
    assert_eq!(s.debug_document_json(), before);
}

/// One request of Co-Producer's that runs `plan`: one undo step.
fn request(s: &Session, plan: Vec<PlannedRow>) {
    s.co_producer_begin("work on it".into()).unwrap();
    s.co_producer_enter("2026-12-30 14-00".into()).unwrap();
    by_hand(s, plan);
    s.co_producer_leave();
    s.co_producer_end().unwrap();
}

/// `p` asks every time, and its first line says `words` of the track.
fn asks_first(p: &PreviewRow, words: &str) {
    assert!(p.needs_yes && p.always_asks, "{p:?}");
    let first = &p.items[0];
    assert!(first.thing.starts_with("Track "), "{p:?}");
    assert_eq!(first.change, words, "{p:?}");
    assert!(first.composers_work, "{p:?}");
}

/// Task 7 fix round 1: a request is one step, so an unlock inside it does
/// not show in its Undo or Redo. What is on a track locked now asks every
/// time, on anyone's track.
#[test]
fn undo_and_redo_of_a_locked_tracks_content_always_ask() {
    let _g = serial();
    let undo = || planned("edit.undo", vec![]);
    let redo = || planned("edit.redo", vec![]);
    for own in [false, true] {
        let (s, fx) = fixture();
        let lane = if own { fx.own_midi } else { fx.composers_midi };
        by_hand(&s, set_flag(fx.seq, lane, "locked", true));
        let around = |work: Vec<PlannedRow>, lock: bool| {
            let mut plan = set_flag(fx.seq, lane, "locked", false);
            plan.extend(work);
            if lock {
                plan.extend(set_flag(fx.seq, lane, "locked", true));
            }
            plan
        };
        request(&s, around(transpose(fx.seq, lane, 2), true));
        asks_first(&preview(&s, undo()), "changed, though it is locked");
        s.undo().unwrap();
        asks_first(&preview(&s, redo()), "changed, though it is locked");
        request(&s, around(delete(fx.seq, lane), false));
        s.undo().unwrap();
        asks_first(&preview(&s, redo()), "deleted, though it is locked");
    }
}

/// A sequence that goes takes its locked tracks with it.
#[test]
fn a_redo_that_deletes_a_locked_tracks_sequence_always_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let seq = fx.referenced_seq;
    assert_ne!(seq, fx.seq);
    let lane = s.lanes(seq).unwrap()[0].id;
    by_hand(&s, set_flag(seq, lane, "locked", true));
    let mut plan = set_flag(seq, lane, "locked", false);
    plan.extend(planned("sequence.delete", vec![int("seq", seq)]));
    request(&s, plan);
    s.undo().unwrap();
    let p = preview(&s, planned("edit.redo", vec![]));
    asks_first(&p, "deleted, though it is locked");
}

/// Two tracks of the same name and place, in two sequences: each has its
/// own line, which names its sequence.
#[test]
fn a_locked_tracks_line_names_its_sequence_when_another_has_its_name() {
    let _g = serial();
    let (s, fx) = fixture();
    let (seq, lane) = (fx.seq, fx.composers_midi);
    let ids = || -> Vec<u64> {
        let all = s.snapshot().unwrap().sequences;
        all.iter().map(|q| q.id).collect()
    };
    let at = s.lanes(seq).unwrap().iter().position(|l| l.id == lane);
    let at = at.unwrap();
    let was = ids();
    let edit = vizdaw_ffi::edit::SequenceEdit::Duplicate { seq };
    s.edit(vizdaw_ffi::EditCommand::Sequence { edit }, None)
        .unwrap();
    let copy = ids().into_iter().find(|q| !was.contains(q)).unwrap();
    let copy_lane = s.lanes(copy).unwrap()[at].id;
    let both = [(seq, lane), (copy, copy_lane)];
    for (q, l) in both {
        by_hand(&s, set_flag(q, l, "locked", true));
    }
    let named = |p: &PreviewRow, words: &str| {
        assert!(p.needs_yes && p.always_asks, "{p:?}");
        let [a, b] = &p.items[..2] else {
            panic!("{p:?}")
        };
        assert_eq!([&a.change, &b.change], [words, words], "{p:?}");
        assert!(a.composers_work && b.composers_work, "{p:?}");
        assert_ne!(a.thing, b.thing, "{p:?}");
        for r in [a, b] {
            assert!(r.thing.starts_with("Track "), "{p:?}");
            assert!(r.thing.contains(" (Sequence "), "{p:?}");
        }
        let more = p.items[2..].iter().any(|r| r.change == words);
        assert!(!more, "each is said once: {p:?}");
    };
    // In one request of two commands.
    let unlock = both.map(|(q, l)| set_flag(q, l, "locked", false)).concat();
    named(&preview(&s, unlock.clone()), "unlocked");
    // As one step, undone and redone.
    let mut plan = unlock.clone();
    for (q, l) in both {
        plan.extend(transpose(q, l, 2));
        plan.extend(set_flag(q, l, "locked", true));
    }
    request(&s, plan);
    let changed = "changed, though it is locked";
    named(&preview(&s, planned("edit.undo", vec![])), changed);
    s.undo().unwrap();
    named(&preview(&s, planned("edit.redo", vec![])), changed);
    // A step that unlocks both: the diff says it of each, and only once.
    request(&s, unlock);
    s.undo().unwrap();
    named(&preview(&s, planned("edit.redo", vec![])), "unlocked");
}

/// With a locked track in the song, an Undo or Redo that leaves it alone
/// asks no more than before.
#[test]
fn undo_beside_a_locked_track_asks_no_more_than_before() {
    let _g = serial();
    let (s, fx) = fixture();
    by_hand(&s, set_flag(fx.seq, fx.composers_midi, "locked", true));
    request(&s, transpose(fx.seq, fx.own_midi, 2));
    let p = preview(&s, planned("edit.undo", vec![]));
    assert!(!p.needs_yes && !p.always_asks, "{p:?}");
    s.undo().unwrap();
    let p = preview(&s, planned("edit.redo", vec![]));
    assert!(p.needs_yes && !p.always_asks, "{p:?}");
    // What a lock leaves free is free here too.
    request(&s, flags(fx.seq, fx.composers_midi, Some(true), None));
    let p = preview(&s, planned("edit.undo", vec![]));
    assert!(!p.needs_yes && !p.always_asks, "{p:?}");
}

/// The unlocks come first, however many lines the request has.
#[test]
fn unlocks_come_first_in_a_long_list() {
    let _g = serial();
    let (s, fx) = fixture();
    let locked = [fx.composers_midi, fx.own_midi, fx.own_synth_midi];
    for lane in locked {
        by_hand(&s, set_flag(fx.seq, lane, "locked", true));
    }
    let mut plan = Vec::new();
    for (i, lane) in locked.into_iter().enumerate() {
        for n in 0..8 {
            plan.extend(set_flag(fx.seq, fx.composers_audio, "solo", n % 2 == 0));
        }
        plan.extend(set_flag(fx.seq, lane, "locked", false));
        assert_eq!(plan.len(), 9 * (i + 1));
    }
    let p = preview(&s, plan);
    assert!(p.items.len() > 40 && p.always_asks, "{p:?}");
    let unlocks = |i: &vizdaw_ffi::ChangeItemRow| i.change == "unlocked";
    assert!(p.items[..3].iter().all(unlocks), "{p:?}");
    assert!(!p.items[3..].iter().any(unlocks), "{p:?}");
}

/// The session refuses a standing approval for what asks every time.
#[test]
fn a_take_that_unlocks_needs_the_sheet() {
    use vizdaw_ffi::co_producer::{CoProducerApproval as By, NEEDS_APPROVAL};
    let _g = serial();
    let (s, fx) = fixture();
    by_hand(&s, set_flag(fx.seq, fx.composers_midi, "locked", true));
    s.co_producer_begin("unlock it".into()).unwrap();
    let unlock = set_flag(fx.seq, fx.composers_midi, "locked", false);
    let hide = set_flag(fx.seq, fx.composers_midi, "hidden", true);
    let take = |plan: &Vec<PlannedRow>, by: By| {
        let p = preview(&s, plan.clone());
        assert!(p.needs_yes, "{p:?}");
        s.co_producer_enter("2026-12-30 15-00".into()).unwrap();
        let r = s.co_producer_take(p.token, plan.clone(), by);
        s.co_producer_leave();
        r
    };
    for by in [By::None, By::Standing] {
        match take(&unlock, by) {
            Err(vizdaw_ffi::VizError::Model { message }) => assert_eq!(message, NEEDS_APPROVAL),
            other => panic!("{by:?}: {other:?}"),
        }
    }
    take(&unlock, By::Sheet).unwrap();
    // Hiding is a change like any other.
    take(&hide, By::Standing).unwrap();
    s.co_producer_end().unwrap();
}

/// Trimmed notes beside locks: a growth that removes what a trim hid is
/// previewed and asked for, changes nothing until it runs, and leaves the
/// locked track alone. On a locked track it is refused, as it is without
/// hidden notes.
#[test]
fn a_growth_over_hidden_notes_beside_a_lock() {
    let _g = serial();
    let (s, fx) = fixture();
    let trim = |event: u64, length: u64| {
        let args = vec![
            int("event", event),
            int("tick", 0),
            int("length_ticks", length),
        ];
        planned("region.trim", args)
    };
    let track = |lane: u64| {
        let json = s.debug_document_json();
        let doc = core_model::file::from_json(&json).unwrap();
        let seq = core_model::ids::SeqId(fx.seq);
        let lane = core_model::ids::LaneId(lane);
        doc.lane(seq, lane).unwrap().clone()
    };
    let stored = |lane: u64| track(lane).active().unwrap().events.len();
    let (own, theirs) = (fx.own_midi, fx.composers_midi);
    for r in [fx.own_midi_region, fx.composers_midi_region] {
        by_hand(&s, trim(r, 2 * Q));
    }
    by_hand(&s, set_flag(fx.seq, theirs, "locked", true));
    let (locked, before) = (track(theirs), s.debug_document_json());
    let all = stored(own);

    let p = preview(&s, trim(fx.own_midi_region, 4 * Q));
    assert!(p.needs_yes && !p.always_asks, "{p:?}");
    let refused = s.co_producer_preview(trim(fx.composers_midi_region, 4 * Q));
    let Err(vizdaw_ffi::VizError::Model { message }) = refused else {
        panic!("{refused:?}");
    };
    assert!(message.ends_with("is locked. Nothing was changed."));
    assert_eq!(s.debug_document_json(), before, "a preview changes nothing");

    by_hand(&s, trim(fx.own_midi_region, 4 * Q));
    assert_eq!(stored(own), all - 2, "the two hidden notes are gone");
    assert_eq!(track(theirs), locked);
}
