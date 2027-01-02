//! Co-Producer's pattern commands (step sequencer plan Task 7) on the
//! fixture song: what `pattern.get` shows, that every edit is previewed in
//! plain words and changes nothing before it runs, what a preview warns
//! of, and that a pattern is never read or edited as an empty range.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{ChangeItemRow, PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, flag, int, text};
use vizdaw_ffi::control::{ControlArg, ControlResult, ControlValue};
use vizdaw_ffi::pattern::PatternReadRow;
use vizdaw_ffi::{Session, StepSizeRow, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// A quarter note in ticks.
const Q: u64 = 15_360;
const BAR: u64 = 4 * Q;

const IT_IS_A_PATTERN: &str =
    "This is a pattern. Use pattern.set_steps, or pattern.to_notes first.";
const LEFT: &str = "Patterns were left as they are. Convert them to notes to change them.";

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

fn preview(s: &Session, id: &str, args: Vec<ControlArg>) -> PreviewRow {
    let p = s.co_producer_preview(planned(id, args));
    p.unwrap_or_else(|e| panic!("{id}: {e:?}"))
}

fn message(e: VizError) -> String {
    match e {
        VizError::Model { message } => message,
        other => panic!("{other:?}"),
    }
}

/// What each line says, its thing first.
fn lines(p: &PreviewRow) -> Vec<String> {
    let line = |i: &ChangeItemRow| format!("{}: {}", i.thing, i.change);
    p.items.iter().map(line).collect()
}

fn run(s: &Session, id: &str, args: Vec<ControlArg>) -> Vec<String> {
    let ran = s.run_translated(id.into(), args);
    ran.unwrap_or_else(|e| panic!("{id}: {e:?}")).edit_notes
}

fn read(s: &Session, region: u64) -> PatternReadRow {
    s.pattern_read(region).expect("a pattern")
}

/// Row `row` of the fixture's own pattern.
fn own(fx: &Fixture, row: usize) -> Vec<ControlArg> {
    vec![
        int("region", fx.own_pattern),
        int("row", fx.own_pattern_rows[row]),
    ]
}

fn with(mut args: Vec<ControlArg>, more: Vec<ControlArg>) -> Vec<ControlArg> {
    args.extend(more);
    args
}

/// A pattern of the composer's own, two bars at bar `bar` (0 the first) of
/// track `lane`: its region, and its kick's row with four hits.
fn composers(s: &Session, lane: u64, bar: u64) -> (u64, u64) {
    let old: Vec<u64> = events_of(s, lane);
    let place = vec![
        int("track", lane),
        int("tick", bar * BAR),
        int("length", 2 * BAR),
        text("name", "Mine"),
    ];
    run(s, "pattern.create", place);
    let new = events_of(s, lane).into_iter().find(|e| !old.contains(e));
    let region = new.expect("its region");
    let row = read(s, region).rows[0].id;
    run(
        s,
        "pattern.set_steps",
        vec![int("region", region), int("row", row), text("steps", FOUR)],
    );
    (region, row)
}

const FOUR: &str = "100 . . . 100 . . . 100 . . . 100 . . .";

fn events_of(s: &Session, lane: u64) -> Vec<u64> {
    let snapshot = s.snapshot().unwrap();
    let mut seqs = snapshot.sequences.iter().map(|q| q.id);
    let seq = seqs.find(|q| s.lanes(*q).unwrap().iter().any(|l| l.id == lane));
    let all = s.regions(seq.expect("its sequence"), Some(lane)).unwrap();
    all.iter().map(|r| r.event).collect()
}

fn range(fx: &Fixture, lane: u64, start: u64, end: u64) -> Vec<ControlArg> {
    vec![
        int("seq", fx.seq),
        int("lane", lane),
        int("start", start),
        int("end", end),
    ]
}

fn chore(fx: &Fixture, lanes: &str, start: u64, end: u64) -> Vec<ControlArg> {
    vec![
        int("seq", fx.seq),
        text("lanes", lanes),
        int("start", start),
        int("end", end),
    ]
}

/// Every command that edits the notes of a range, on `lane`.
fn note_edits(
    fx: &Fixture,
    lane: u64,
    start: u64,
    end: u64,
) -> Vec<(&'static str, Vec<ControlArg>)> {
    let midi = |more| with(range(fx, lane, start, end), more);
    let modify = |more| with(chore(fx, &lane.to_string(), start, end), more);
    vec![
        ("midi.set_notes", midi(vec![int("velocity", 90)])),
        ("midi.move_notes", midi(vec![int("ticks", 240)])),
        ("midi.delete_notes", midi(vec![])),
        ("modify.quantize_notes", modify(vec![text("grid", "1/4")])),
        ("modify.transpose_notes", modify(vec![int("semitones", 3)])),
        (
            "modify.velocity_notes",
            modify(vec![text("op", "set"), int("amount", 90)]),
        ),
        ("modify.move_notes", modify(vec![int("ticks", 240)])),
        (
            "modify.length_notes",
            modify(vec![text("op", "scale"), int("amount", 50)]),
        ),
        (
            "modify.humanize_notes",
            modify(vec![
                int("timing_ticks", 30),
                int("velocity", 8),
                int("seed", 5),
            ]),
        ),
        ("modify.thin_notes", modify(vec![int("keep_every", 2)])),
    ]
}

/// Runs `id` as the app does: a chore through its own call.
fn run_edit(s: &Session, id: &str, args: Vec<ControlArg>) -> Result<Vec<String>, VizError> {
    let ran = if id.starts_with("modify.") {
        s.run_chore(id.into(), args)
    } else {
        s.run_translated(id.into(), args)
    };
    ran.map(|d| d.edit_notes)
}

#[test]
fn pattern_get_shows_rows_steps_and_meeting() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = read(&s, fx.own_pattern);
    assert_eq!((p.region, p.lane), (fx.own_pattern, fx.own_pattern_track));
    assert_eq!(p.seq, fx.seq);
    assert_eq!(p.name, "Fixture Beat");
    assert_eq!((p.tick, p.length, p.swing), (0, 2 * BAR as i64, 50));
    assert_eq!(p.hits, 8);
    let names: Vec<(&str, u8)> = p.rows.iter().map(|r| (r.name.as_str(), r.note)).collect();
    assert_eq!(names, [("Kick", 36), ("Snare", 38), ("Closed Hi-Hat", 42)]);
    assert_eq!(p.rows[0].steps, FOUR);
    assert_eq!(p.rows[1].steps, vec!["."; 16].join(" "));
    assert_eq!(
        (p.rows[0].size, p.rows[0].hit_length),
        (StepSizeRow::Sixteenth, 50)
    );
    assert!(!p.rows[0].mute);
    // Sixteen sixteenths each.
    assert_eq!(p.rows_meet_every, Some(4.0));

    run(
        &s,
        "pattern.set_steps",
        with(
            own(&fx, 0),
            vec![text("steps", "100x3 . . . 1 . . . 127 . . . 100 . . .")],
        ),
    );
    run(
        &s,
        "pattern.set_row",
        with(own(&fx, 1), vec![int("steps", 12)]),
    );
    run(
        &s,
        "pattern.set_row",
        with(own(&fx, 2), vec![int("steps", 1), text("size", "1/32")]),
    );
    run(
        &s,
        "pattern.set_swing",
        vec![int("region", fx.own_pattern), int("swing", 58)],
    );
    let p = read(&s, fx.own_pattern);
    assert_eq!(p.rows[0].steps, "100x3 . . . 1 . . . 127 . . . 100 . . .");
    assert_eq!(p.swing, 58);
    assert_eq!(p.hits, 12);
    assert_eq!(p.rows_meet_every, Some(12.0), "3 beats and 4 meet at 12");
    let j = vizdaw_ffi::pattern::pattern_read_json(&p);
    assert_eq!(j["rows"][0]["steps"], p.rows[0].steps);
    assert_eq!(j["rows"][2]["size"], "1/32");
    assert_eq!(j["rows_meet_every"], 12.0);

    // 61, 59 and 53 steps meet far past 64 bars.
    for (row, steps) in [(0, 61), (1, 59), (2, 53)] {
        run(
            &s,
            "pattern.set_row",
            with(own(&fx, row), vec![int("steps", steps)]),
        );
    }
    let p = read(&s, fx.own_pattern);
    assert_eq!(p.rows_meet_every, None);
    assert!(vizdaw_ffi::pattern::pattern_read_json(&p)["rows_meet_every"].is_null());

    let e = s.pattern_read(fx.own_midi_region).unwrap_err();
    assert!(message(e).contains("This is not a pattern"));
    assert!(s.pattern_read(999_999).is_err());
}

/// Each pattern command the assistant has, with what its preview says.
fn edits(fx: &Fixture) -> Vec<(&'static str, Vec<ControlArg>, &'static str)> {
    let region = || vec![int("region", fx.own_pattern)];
    let steps = "100 . . . . . . 90 100 . . . 100 . . .";
    let new = vec![
        int("track", fx.own_synth_midi),
        int("tick", 0),
        int("length", BAR),
    ];
    vec![
        (
            "pattern.create",
            new,
            "pattern \"MIDI 2 (Co-Producer)\" added at 1.1.0",
        ),
        (
            "pattern.set_steps",
            with(own(fx, 0), vec![text("steps", steps)]),
            "region \"Fixture Beat\": 1 step on, 1 off in Kick",
        ),
        (
            "pattern.set_row",
            with(own(fx, 1), vec![text("name", "Rim")]),
            "Snare",
        ),
        ("pattern.add_row", region(), "Open Hat"),
        ("pattern.remove_row", own(fx, 2), "Closed Hi-Hat"),
        ("pattern.row_up", own(fx, 1), "order"),
        ("pattern.row_down", own(fx, 1), "order"),
        (
            "pattern.spread",
            with(own(fx, 1), vec![int("hits", 5)]),
            "5 steps on in Snare",
        ),
        (
            "pattern.turn",
            with(
                own(fx, 0),
                vec![ControlArg {
                    name: "by".into(),
                    value: ControlValue::Int { value: -1 },
                }],
            ),
            "Kick",
        ),
        (
            "pattern.set_swing",
            with(region(), vec![int("swing", 58)]),
            "Swing is now 58",
        ),
        ("pattern.to_notes", region(), "converted to notes"),
        (
            "pattern.from_notes",
            vec![int("region", fx.own_midi_region)],
            "made a pattern",
        ),
    ]
}

/// The words are the core's (Task 6); nothing changes until it runs.
#[test]
fn each_pattern_edit_is_previewed() {
    let _g = serial();
    let (s, fx) = fixture();
    let edits = edits(&fx);
    let ids: Vec<&str> = edits.iter().map(|e| e.0).collect();
    let all = core_control::pattern::IDS.iter().copied();
    let want: Vec<&str> = all
        .filter(|id| core_control::co_producer::TRANSLATED.contains(id))
        .collect();
    assert_eq!(ids, want);
    let before = s.debug_document_json();
    for (id, args, words) in edits {
        let p = preview(&s, id, args.clone());
        let said = lines(&p).join("\n");
        assert!(said.contains(words), "{id}: {said}");
        assert_eq!(
            s.debug_document_json(),
            before,
            "{id}: a preview changes nothing"
        );
        run(&s, id, args);
        assert_ne!(s.debug_document_json(), before, "{id} runs");
        s.undo().unwrap();
        assert_eq!(s.debug_document_json(), before, "{id}: one step");
    }
}

/// Turns flag `name` of track `lane` on, as the composer.
fn set_flag(s: &Session, fx: &Fixture, lane: u64, name: &str) {
    let args = vec![int("seq", fx.seq), int("lane", lane), flag(name, true)];
    run(s, "track.set_flags", args);
}

/// On a locked track neither the preview nor the run goes through, with the
/// lock's own sentence. Hidden is no reason.
#[test]
fn a_locked_track_refuses_each_pattern_edit() {
    let _g = serial();
    let (s, fx) = fixture();
    let lanes = [fx.own_synth_midi, fx.own_pattern_track, fx.own_midi];
    for lane in lanes {
        set_flag(&s, &fx, lane, "hidden");
    }
    for (id, args, _) in edits(&fx) {
        preview(&s, id, args);
    }
    for lane in lanes {
        set_flag(&s, &fx, lane, "locked");
    }
    let before = s.debug_document_json();
    for (id, args, _) in edits(&fx) {
        let p = s.co_producer_preview(planned(id, args.clone()));
        let said = message(p.map(|_| ()).unwrap_err());
        assert!(
            said.ends_with(" is locked. Nothing was changed."),
            "{id}: {said}"
        );
        assert_eq!(message(run_edit(&s, id, args).unwrap_err()), said, "{id}");
    }
    assert_eq!(s.debug_document_json(), before);
}

#[test]
fn removing_steps_on_the_users_track_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let (region, row) = composers(&s, fx.composers_midi, 8);
    let fewer = "100 . . . . . . . 100 . . . 100 . . .";
    let mine = vec![int("region", region), int("row", row), text("steps", fewer)];
    assert!(preview(&s, "pattern.set_steps", mine).needs_yes);
    let gone = vec![int("region", region), int("row", row)];
    assert!(preview(&s, "pattern.remove_row", gone).needs_yes);
}

#[test]
fn row_edits_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();
    let rows = |s: &Session| read(s, fx.own_pattern).rows;
    let names = |s: &Session| -> Vec<String> { rows(s).into_iter().map(|r| r.name).collect() };
    // Up past the top changes nothing, and makes no step.
    let before = s.debug_document_json();
    run(&s, "pattern.row_up", own(&fx, 0));
    run(&s, "pattern.row_down", own(&fx, 2));
    run(
        &s,
        "pattern.set_steps",
        with(own(&fx, 0), vec![text("steps", FOUR)]),
    );
    assert_eq!(s.debug_document_json(), before);
    run(&s, "pattern.row_down", own(&fx, 0));
    assert_eq!(names(&s), ["Snare", "Kick", "Closed Hi-Hat"]);
    run(&s, "pattern.row_up", own(&fx, 0));
    assert_eq!(names(&s), ["Kick", "Snare", "Closed Hi-Hat"]);

    // A name that only said the note follows it; a given one stays.
    run(
        &s,
        "pattern.add_row",
        vec![int("region", fx.own_pattern), int("note", 60)],
    );
    let id = rows(&s)[3].id;
    let row = || vec![int("region", fx.own_pattern), int("row", id)];
    let old = rows(&s)[3].name.clone();
    run(&s, "pattern.set_row", with(row(), vec![int("note", 62)]));
    let now = rows(&s)[3].clone();
    assert_eq!(now.note, 62);
    assert_ne!(now.name, old);
    run(
        &s,
        "pattern.set_row",
        with(
            row(),
            vec![
                text("name", "Bell"),
                int("hit_length", 80),
                flag("mute", true),
            ],
        ),
    );
    run(&s, "pattern.set_row", with(row(), vec![int("note", 64)]));
    let now = rows(&s)[3].clone();
    assert_eq!(
        (now.name.as_str(), now.note, now.hit_length),
        ("Bell", 64, 80)
    );
    assert!(now.mute);

    // The whole row is given at once.
    let args = with(own(&fx, 0), vec![text("steps", "100 .")]);
    let e = message(
        s.run_translated("pattern.set_steps".into(), args)
            .unwrap_err(),
    );
    assert!(e.contains("16") && e.contains("2"), "{e}");
    // A row, a region or a name that cannot be.
    for (id, args) in [
        (
            "pattern.turn",
            vec![
                int("region", fx.own_pattern),
                int("row", 9_999),
                int("by", 1),
            ],
        ),
        (
            "pattern.turn",
            vec![
                int("region", fx.own_midi_region),
                int("row", id),
                int("by", 1),
            ],
        ),
        ("pattern.turn", vec![int("row", id), int("by", 1)]),
        (
            "pattern.set_row",
            with(own(&fx, 0), vec![text("name", " ")]),
        ),
        ("pattern.to_notes", vec![int("region", fx.own_midi_region)]),
        ("pattern.from_notes", vec![int("region", fx.own_pattern)]),
    ] {
        let before = s.debug_document_json();
        assert!(!message(s.run_translated(id.into(), args).unwrap_err()).is_empty());
        assert_eq!(s.debug_document_json(), before, "{id}");
    }
}

/// A step given as it was keeps its exact velocity.
#[test]
fn a_step_that_stays_keeps_its_velocity() {
    let _g = serial();
    let (s, fx) = fixture();
    run(
        &s,
        "pattern.from_notes",
        vec![int("region", fx.own_midi_region)],
    );
    let first = |s: &Session| {
        let row = s.pattern(fx.own_midi_region).unwrap().unwrap().rows[0].clone();
        (
            row.id,
            row.steps.iter().map(|c| c.velocity).collect::<Vec<_>>(),
        )
    };
    let (id, before) = first(&s);
    let on = before.iter().position(|v| *v > 0).unwrap();
    assert_ne!(before[on] % 512, 0, "finer than the text says");
    let steps = read(&s, fx.own_midi_region).rows[0].steps.clone();
    let mut entries: Vec<&str> = steps.split(' ').collect();
    entries[on + 1] = "70";
    run(
        &s,
        "pattern.set_steps",
        vec![
            int("region", fx.own_midi_region),
            int("row", id),
            text("steps", &entries.join(" ")),
        ],
    );
    let (_, after) = first(&s);
    assert_eq!(after[on], before[on]);
    assert_eq!(after[on + 1], 70 << 9);
}

/// The preview shows what the command's report warns of, and so does the
/// reply of the run.
#[test]
fn a_preview_shows_the_warnings() {
    let _g = serial();
    let (s, fx) = fixture();
    let args = vec![int("region", fx.own_midi_region)];
    let p = preview(&s, "pattern.from_notes", args.clone());
    let warned: Vec<&ChangeItemRow> = p
        .items
        .iter()
        .filter(|i| i.thing == "Make Pattern")
        .collect();
    assert!(
        warned.iter().any(|i| i.change == "4 hits moved onto steps"),
        "{:?}",
        p.items
    );
    assert!(warned.iter().all(|i| !i.composers_work));
    let notes = run(&s, "pattern.from_notes", args);
    let said: Vec<&str> = warned.iter().map(|i| i.change.as_str()).collect();
    assert_eq!(notes, said);

    let quantize = vec![
        int("seq", fx.seq),
        int("lane", fx.own_pattern_track),
        text("grid", "1/4"),
    ];
    run(&s, "lane.set_play_quantize", quantize);
    run(&s, "pattern.turn", with(own(&fx, 0), vec![int("by", 1)]));
    let args = vec![int("region", fx.own_pattern)];
    let p = preview(&s, "pattern.to_notes", args.clone());
    let quantize = "This track's play quantize now moves these notes";
    assert!(
        lines(&p).contains(&format!("Convert to Notes: {quantize}")),
        "{:?}",
        p.items
    );
    assert_eq!(run(&s, "pattern.to_notes", args), [quantize]);
}

#[test]
fn note_commands_say_it_is_a_pattern() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    for (id, args) in note_edits(&fx, fx.own_pattern_track, 0, BAR) {
        let e = s
            .co_producer_preview(planned(id, args.clone()))
            .unwrap_err();
        assert_eq!(message(e), IT_IS_A_PATTERN, "{id}");
        let e = run_edit(&s, id, args).unwrap_err();
        assert_eq!(message(e), IT_IS_A_PATTERN, "{id}");
    }
    assert_eq!(s.debug_document_json(), before);
    // Without a range, too.
    let args = vec![
        int("seq", fx.seq),
        text("lanes", &fx.own_pattern_track.to_string()),
        int("semitones", 1),
    ];
    let e = run_edit(&s, "modify.transpose_notes", args).unwrap_err();
    assert_eq!(message(e), IT_IS_A_PATTERN);
    // Where it plays nothing, it is not in the way.
    let none = range(&fx, fx.own_pattern_track, 1, Q);
    let p = preview(&s, "midi.delete_notes", none);
    assert!(p.items.is_empty());
    let pitches = with(
        range(&fx, fx.own_pattern_track, 0, BAR),
        vec![text("pitches", "60")],
    );
    assert!(preview(&s, "midi.delete_notes", pitches).items.is_empty());
    // A later pass of its loop is the pattern too.
    let later = range(&fx, fx.own_pattern_track, 2 * BAR, 3 * BAR);
    assert!(
        preview(&s, "midi.delete_notes", later.clone())
            .items
            .is_empty()
    );
    let twice = vec![int("event", fx.own_pattern), text("loop", "2")];
    run(&s, "region.loop", twice);
    let e = s.co_producer_preview(planned("midi.delete_notes", later));
    assert_eq!(message(e.unwrap_err()), IT_IS_A_PATTERN);
}

#[test]
fn notes_beside_a_pattern_change_and_it_is_said() {
    let _g = serial();
    let (s, fx) = fixture();
    // `composers_midi` has 4 notes in bar 1; its pattern starts in bar 3.
    let (region, _) = composers(&s, fx.composers_midi, 2);
    let pattern = s.pattern(region).unwrap();
    for (id, args) in note_edits(&fx, fx.composers_midi, 0, 4 * BAR) {
        let before = s.debug_document_json();
        let p = preview(&s, id, args.clone());
        let title = core_control::registry::find(id).unwrap().title;
        assert!(
            lines(&p).contains(&format!("{title}: {LEFT}")),
            "{id}: {:?}",
            p.items
        );
        assert!(p.items.len() > 1, "{id}: the notes change");
        assert_eq!(run_edit(&s, id, args).unwrap(), [LEFT], "{id}");
        assert_ne!(s.debug_document_json(), before, "{id}");
        assert_eq!(s.pattern(region).unwrap(), pattern, "{id}");
        s.undo().unwrap();
    }
    // Only the notes' bar: nothing to say.
    for (id, args) in note_edits(&fx, fx.composers_midi, 0, BAR) {
        assert!(
            !lines(&preview(&s, id, args)).join("\n").contains(LEFT),
            "{id}"
        );
    }
    // One track of notes and one with only a pattern.
    let lanes = format!("{},{}", fx.own_midi, fx.own_pattern_track);
    let both = with(chore(&fx, &lanes, 0, BAR), vec![int("semitones", 2)]);
    let said = lines(&preview(&s, "modify.transpose_notes", both.clone()));
    assert!(said.iter().any(|l| l.ends_with(LEFT)), "{said:?}");
    assert_eq!(
        run_edit(&s, "modify.transpose_notes", both).unwrap(),
        [LEFT]
    );
}

#[test]
fn a_pattern_is_not_read_as_empty() {
    let _g = serial();
    let (s, fx) = fixture();
    let rows = s.regions(fx.seq, Some(fx.own_pattern_track)).unwrap();
    let row = rows.iter().find(|r| r.event == fx.own_pattern).unwrap();
    assert_eq!((row.kind.as_str(), row.events), ("pattern", 8));
    let midi = s.regions(fx.seq, Some(fx.own_midi)).unwrap();
    assert_eq!((midi[0].kind.as_str(), midi[0].events), ("midi", 4));

    s.co_producer_begin("read".into()).unwrap();
    let get = |start, end| {
        s.co_producer_midi_notes(fx.seq, fx.own_pattern_track, start, end)
            .unwrap()
    };
    let all = get(None, None);
    assert!(all.notes.is_empty());
    let p = &all.patterns[0];
    assert_eq!(
        (p.region, p.name.as_str()),
        (fx.own_pattern, "Fixture Beat")
    );
    assert_eq!((p.tick, p.length, p.hits), (0, 2 * BAR, 8));
    assert_eq!(get(Some(BAR), Some(2 * BAR)).patterns.len(), 1);
    assert!(get(Some(2 * BAR), Some(3 * BAR)).patterns.is_empty());
    let notes = s
        .co_producer_midi_notes(fx.seq, fx.own_midi, None, None)
        .unwrap();
    assert!(notes.patterns.is_empty());

    let lanes = s.lanes(fx.seq).unwrap();
    let lane = lanes.iter().find(|l| l.id == fx.own_pattern_track).unwrap();
    assert_eq!((lane.midi_event_count, lane.midi_region_count), (8, 1));
    let take = lane.takes.iter().find(|t| t.id == lane.active_take_id);
    assert_eq!(take.unwrap().midi_event_count, 8);
}

#[test]
fn a_song_knows_whether_it_has_a_pattern() {
    let _g = serial();
    let (s, fx) = fixture();
    assert!(s.has_pattern());
    run(&s, "pattern.to_notes", vec![int("region", fx.own_pattern)]);
    assert!(!s.has_pattern());
    let create = |track, length| {
        let args = vec![int("track", track), int("tick", BAR), int("length", length)];
        s.run_translated("pattern.create".into(), args)
    };
    let e = message(create(fx.composers_audio, BAR).unwrap_err());
    assert!(e.contains("must be a MIDI or instrument track"), "{e}");
    assert!(create(999_999, BAR).is_err());
    assert!(create(fx.own_midi, 0).is_err());
    create(fx.own_synth_midi, BAR).unwrap();
    assert!(s.has_pattern());
}

/// The registry's sizes are the core's.
#[test]
fn the_step_sizes_are_the_cores() {
    let core: Vec<&str> = core_model::pattern::StepSize::ALL
        .iter()
        .map(|s| s.label())
        .collect();
    assert_eq!(core_control::pattern::SIZES, core);
}

/// A new region ends a loop "until next region": on the user's track it is
/// theirs to allow, as for `region.create`.
#[test]
fn a_new_pattern_on_the_users_track_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let on = |track| {
        vec![
            int("track", track),
            int("tick", 8 * BAR),
            int("length", BAR),
        ]
    };
    assert!(preview(&s, "pattern.create", on(fx.composers_midi)).needs_yes);
    assert!(!preview(&s, "pattern.create", on(fx.own_midi)).needs_yes);
}

/// A name that cannot be is refused, never dropped.
#[test]
fn a_new_pattern_refuses_a_bad_name() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    for name in ["  ", "a\u{200b}b", "a\nb"] {
        let track = fx.own_synth_midi;
        let e = s.run_translated(
            "pattern.create".into(),
            vec![
                int("track", track),
                int("tick", 0),
                int("length", BAR),
                text("name", name),
            ],
        );
        assert!(message(e.unwrap_err()).contains("`name`"), "{name:?}");
    }
    assert_eq!(s.debug_document_json(), before);
}

/// Two rows cannot play the same note on the same destination.
#[test]
fn a_note_has_one_row() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    let snare = || int("note", 38);
    for (id, args) in [
        ("pattern.set_row", with(own(&fx, 0), vec![snare()])),
        (
            "pattern.add_row",
            vec![int("region", fx.own_pattern), snare()],
        ),
    ] {
        let e = message(s.run_translated(id.into(), args).unwrap_err());
        let why = "a row for that note and destination exists";
        assert!(e.contains(why), "{id}: {e}");
    }
    assert_eq!(s.debug_document_json(), before);
}

/// Every pass of a loop is the pattern, for the read as for an edit.
#[test]
fn a_later_pass_is_not_read_as_empty() {
    let _g = serial();
    let (s, fx) = fixture();
    let four = vec![int("event", fx.own_pattern), text("loop", "4")];
    run(&s, "region.loop", four);
    s.co_producer_begin("read".into()).unwrap();
    let found = |start, end| {
        let (start, end) = (Some(start * BAR), Some(end * BAR));
        let read = s.co_producer_midi_notes(fx.seq, fx.own_pattern_track, start, end);
        let rows = read.unwrap().patterns;
        rows.iter().map(|p| p.region).collect::<Vec<_>>()
    };
    assert_eq!(found(2, 4), [fx.own_pattern]);
    assert_eq!(found(7, 8), [fx.own_pattern]);
    assert!(found(8, 9).is_empty(), "after the last pass");
}

/// A pattern on a take that does not play is in the song all the same.
#[test]
fn a_pattern_on_another_take_counts() {
    let _g = serial();
    let (s, fx) = fixture();
    composers(&s, fx.own_takes, 8);
    run(&s, "pattern.to_notes", vec![int("region", fx.own_pattern)]);
    let hits = || s.pattern_hits(fx.seq, fx.own_takes).unwrap().len();
    assert_eq!(hits(), 8);
    run(
        &s,
        "track.choose_take",
        vec![
            int("seq", fx.seq),
            int("lane", fx.own_takes),
            int("take", fx.own_first_take),
        ],
    );
    assert_eq!(hits(), 0, "the take that plays has none");
    assert!(s.has_pattern());
}

/// Nothing runs into a drag's open edit.
#[test]
fn pattern_edits_wait_for_an_open_edit() {
    let _g = serial();
    let (s, fx) = fixture();
    s.begin_edit("Drag".into()).unwrap();
    let new = vec![
        int("track", fx.own_synth_midi),
        int("tick", 0),
        int("length", BAR),
    ];
    let turn = with(own(&fx, 0), vec![int("by", 1)]);
    for (id, args) in [("pattern.create", new), ("pattern.turn", turn)] {
        let ran = s.run_translated(id.into(), args);
        assert!(matches!(ran, Err(VizError::Busy { .. })), "{id}: {ran:?}");
    }
}

/// Other repeats leave the hit exactly as loud.
#[test]
fn a_step_with_other_repeats_keeps_its_velocity() {
    let _g = serial();
    let (s, fx) = fixture();
    let region = fx.own_midi_region;
    run(&s, "pattern.from_notes", vec![int("region", region)]);
    let first = || s.pattern(region).unwrap().unwrap().rows[0].clone();
    let was = first();
    let on = was.steps.iter().position(|c| c.velocity > 0).unwrap();
    assert_ne!(was.steps[on].velocity % 512, 0, "finer than the text says");
    let steps = read(&s, region).rows[0].steps.clone();
    let mut entries: Vec<String> = steps.split(' ').map(str::to_owned).collect();
    entries[on].push_str("x3");
    run(
        &s,
        "pattern.set_steps",
        vec![
            int("region", region),
            int("row", was.id),
            text("steps", &entries.join(" ")),
        ],
    );
    let now = first().steps[on];
    assert_eq!((now.velocity, now.repeats), (was.steps[on].velocity, 3));
}

/// The channel's answer names patterns only where there are some.
#[test]
fn an_answer_without_patterns_does_not_name_them() {
    let _g = serial();
    let (s, fx) = fixture();
    s.co_producer_begin("read".into()).unwrap();
    let json = |lane| {
        let row = s.co_producer_midi_notes(fx.seq, lane, None, None).unwrap();
        let doc = "d1".into();
        vizdaw_ffi::control::result_json(&ControlResult::CoProducerMidiNotes { doc, row })
    };
    assert!(json(fx.own_midi).get("patterns").is_none());
    assert_eq!(json(fx.own_pattern_track)["patterns"][0]["hits"], 8);
}

/// The preview says what the yes allows: the pattern, its place, and the
/// loop "until next region" it ends.
#[test]
fn a_new_pattern_over_a_loop_says_that_it_ends_it() {
    let _g = serial();
    let (s, fx) = fixture();
    let (beat, _) = composers(&s, fx.composers_midi, 20);
    let (_, _) = composers(&s, fx.composers_midi, 40);
    run(
        &s,
        "region.loop",
        vec![int("event", beat), text("loop", "until_next")],
    );
    let args = || {
        vec![
            int("track", fx.composers_midi),
            int("tick", 30 * BAR),
            int("length", BAR),
            text("name", "Fill"),
        ]
    };
    for (id, what) in [("pattern.create", "pattern"), ("region.create", "region")] {
        let args = if id == "pattern.create" {
            args()
        } else {
            vec![
                int("seq", fx.seq),
                int("lane", fx.composers_midi),
                int("bar", 31),
                text("name", "Fill"),
            ]
        };
        let p = preview(&s, id, args);
        assert!(p.needs_yes, "{id}: {p:?}");
        let change = &p.items[0].change;
        assert!(
            change.contains(&format!("{what} \"Fill\" added at 31.1.0")),
            "{id}: {change}"
        );
        assert!(
            change.contains("now loops only until 31.1.0"),
            "{id}: {change}"
        );
    }
}
