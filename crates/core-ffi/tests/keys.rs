//! The transport keys' reads and edits (plan 4f Task 3): what Play
//! Selection plays, marker steps, record-arm moves.

use vizdaw_ffi::{
    DocSnapshot, EditCommand, LaneEdit, MarkerRow, SelectionRow, SequenceEdit, Session, TickRange,
    VizError,
};

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;

fn id_of(s: &DocSnapshot, name: &str) -> u64 {
    s.sequences.iter().find(|r| r.name == name).unwrap().id
}

fn song() -> (std::sync::Arc<Session>, u64) {
    let s = Session::new_demo().unwrap();
    let song = id_of(&s.snapshot().unwrap(), "Song");
    (s, song)
}

fn select(s: &Session, range: Option<TickRange>, events: Vec<u64>) {
    s.set_selection(SelectionRow {
        time_range: range,
        lanes: vec![],
        events,
    })
    .unwrap();
}

#[test]
fn play_selection_plays_the_range_else_the_selected_events() {
    let (s, song) = song();
    assert_eq!(s.selection_span(song).unwrap(), None, "nothing selected");
    let range = TickRange {
        start: BAR,
        end: 2 * BAR,
    };
    select(&s, Some(range), vec![]);
    assert_eq!(s.selection_span(song).unwrap(), Some(range));
    let chords = s.lanes(song).unwrap()[1].id;
    let notes = s.lane_events(song, chords).unwrap().events;
    let (a, b) = (&notes[0], &notes[notes.len() - 1]);
    select(&s, None, vec![b.id, a.id]);
    let end = notes
        .iter()
        .filter(|e| e.id == a.id || e.id == b.id)
        .map(|e| e.tick + e.duration.max(1))
        .max()
        .unwrap();
    assert_eq!(
        s.selection_span(song).unwrap(),
        Some(TickRange { start: a.tick, end }),
        "from the first start to the last end"
    );
    // Events of another sequence do not count.
    let beat = id_of(&s.snapshot().unwrap(), "Beat");
    assert_eq!(s.selection_span(beat).unwrap(), None);
    assert!(matches!(
        s.selection_span(9_999),
        Err(VizError::Model { .. })
    ));
}

#[test]
fn markers_step_from_a_position() {
    let (s, song) = song();
    s.edit(
        EditCommand::Sequence {
            edit: SequenceEdit::SetMarkers {
                seq: song,
                markers: vec![
                    MarkerRow {
                        tick: 4 * BAR,
                        name: "Verse".into(),
                    },
                    MarkerRow {
                        tick: BAR,
                        name: "Intro".into(),
                    },
                ],
            },
        },
        None,
    )
    .unwrap();
    assert_eq!(s.marker_step(song, 0, true).unwrap(), Some(BAR));
    assert_eq!(s.marker_step(song, BAR, true).unwrap(), Some(4 * BAR));
    assert_eq!(s.marker_step(song, 4 * BAR, true).unwrap(), None);
    assert_eq!(s.marker_step(song, 4 * BAR, false).unwrap(), Some(BAR));
    assert_eq!(s.marker_step(song, BAR, false).unwrap(), None);
    assert!(s.marker_step(9_999, 0, true).is_err());
}

#[test]
fn record_arm_moves_between_lanes_as_one_undo_step() {
    let (s, song) = song();
    let lanes =
        |s: &Session| -> Vec<bool> { s.lanes(song).unwrap().iter().map(|l| l.arm).collect() };
    assert!(lanes(&s).len() >= 2, "the demo song has lanes");
    assert!(lanes(&s).iter().all(|a| !a));
    let snap = s.move_record_arm(song, true).unwrap();
    assert_eq!(snap.undo_label.as_deref(), Some("Move Record Arm"));
    assert!(lanes(&s)[0], "none armed: the first lane");
    s.move_record_arm(song, true).unwrap();
    let after = lanes(&s);
    assert!(!after[0] && after[1], "one lane on, the old one off");
    s.move_record_arm(song, false).unwrap();
    assert!(lanes(&s)[0]);
    let e = s.move_record_arm(song, false).unwrap_err();
    assert!(matches!(e, VizError::Model { .. }), "{e:?}");
    s.undo().unwrap();
    let back = lanes(&s);
    assert!(!back[0] && back[1], "one undo step per move");
    // Two armed lanes, a third after them: moving arms the third alone.
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::Add {
                seq: song,
                name: "Third".into(),
                index: Some(2),
            },
        },
        None,
    )
    .unwrap();
    let first = s.lanes(song).unwrap()[0].id;
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::SetFlags {
                seq: song,
                lane: first,
                mute: None,
                solo: None,
                arm: Some(true),
            },
        },
        None,
    )
    .unwrap();
    assert_eq!(&lanes(&s)[..3], &[true, true, false]);
    s.move_record_arm(song, true).unwrap();
    assert_eq!(&lanes(&s)[..3], &[false, false, true]);
}

fn cmd() -> vizdaw_ffi::ModifiersRow {
    vizdaw_ffi::ModifiersRow {
        command: true,
        ..Default::default()
    }
}

fn entering() -> vizdaw_ffi::KeyPlaceRow {
    vizdaw_ffi::KeyPlaceRow {
        step_entry: true,
        step_editor: false,
    }
}

/// The Step Editor's keys are its own: Return is Return to Start outside.
#[test]
fn a_key_runs_what_its_place_says() {
    let k = vizdaw_ffi::Keymap::new();
    let editing = vizdaw_ffi::KeyPlaceRow {
        step_entry: false,
        step_editor: true,
    };
    let ret = |place| k.lookup(36, Default::default(), place, false);
    assert_eq!(ret(editing).as_deref(), Some("pattern.toggle_step"));
    let global = Some("transport.return_to_start");
    assert_eq!(ret(Default::default()).as_deref(), global);
    assert_eq!(ret(entering()).as_deref(), global);
    let rows = k.rows();
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap();
    assert!(row("pattern.toggle_step").step_editor);
    assert!(!row("pattern.toggle_step").step_entry);
    assert!(!row("step.rest").step_editor && !row("pattern.step_1").step_editor);
    assert_eq!(
        k.slot_clash("left".into(), 0).as_deref(),
        Some("pattern.previous_step")
    );
    // Each place has its own user of a key.
    let taken = |id: &str| k.taken_by(id.into(), "Return".into());
    assert_eq!(
        taken("pattern.velocity_up").as_deref(),
        Some("pattern.toggle_step")
    );
    assert_eq!(taken("file.save").as_deref(), global);
}

#[test]
fn the_keymap_lists_every_command_with_its_keys() {
    let k = vizdaw_ffi::Keymap::new();
    let rows = k.rows();
    assert_eq!(rows.len(), core_control::registry::COMMANDS.len());
    let save = rows.iter().find(|r| r.id == "file.save").unwrap();
    assert_eq!(save.keys, vec!["⌘S"]);
    assert_eq!(save.defaults, save.keys);
    assert_eq!(save.menu_key.as_deref(), Some("s"));
    assert_eq!(save.menu_modifiers, cmd());
    assert!(save.menu_item && !save.step_entry);
    let close = rows
        .iter()
        .find(|r| r.id == "editors.close_detail")
        .unwrap();
    assert!(close.keys.is_empty() && close.menu_key.is_none());
    assert_eq!(
        k.lookup(
            49,
            Default::default(),
            vizdaw_ffi::KeyPlaceRow::default(),
            false
        )
        .as_deref(),
        Some("transport.play_stop"),
        "Space"
    );
    assert_eq!(
        k.lookup(1, cmd(), entering(), true).as_deref(),
        Some("file.save")
    );
    assert_eq!(
        k.lookup(0xFFFF, cmd(), vizdaw_ffi::KeyPlaceRow::default(), false),
        None,
        "no such key"
    );
    assert_eq!(k.slot_clash("s".into(), 8).as_deref(), Some("file.save"));
    assert_eq!(k.slot_clash("q".into(), 2), None);
    assert_eq!(
        k.slot_clash("nope".into(), 0),
        None,
        "not a key: never pressed"
    );
    // Plan 7d controller ruling I3: only the new defaults give way, and
    // a keys file binding one makes it the user's.
    let row = |k: &vizdaw_ffi::Keymap, id: &str| k.rows().into_iter().find(|r| r.id == id).unwrap();
    let ff = row(&k, "transport.fast_forward");
    assert!(ff.yields && !ff.customised);
    assert_eq!(ff.keys, vec!["⇧.", "Keypad+"]);
    assert!(row(&k, "transport.rewind").yields);
    // Plan tracks Task 2: the three New Track keys yield too.
    let yielding = [
        "edit.loop_regions",
        "edit.repeat",
        "transport.rewind",
        "transport.fast_forward",
        "track.new_audio",
        "track.new_instrument",
        "track.new_midi",
        "help.search",
        "editors.step_editor",
        "editors.step_editor_window",
    ];
    for id in &yielding[2..] {
        assert!(row(&k, id).yields, "{id}");
    }
    assert!(
        rows.iter()
            .filter(|r| !yielding.contains(&r.id.as_str()))
            .all(|r| !r.yields && !r.customised)
    );
    k.load_json(r#"{"vizdaw_keys": 1, "bindings": {"transport.fast_forward": ["F5"]}}"#.into())
        .unwrap();
    let ff = row(&k, "transport.fast_forward");
    assert!(ff.yields && ff.customised);
    assert_eq!(ff.keys, vec!["F5"]);
}

#[test]
fn bindings_change_save_load_and_reset() {
    let k = vizdaw_ffi::Keymap::new();
    k.bind("file.save".into(), vec!["⌘J".into()], false)
        .unwrap();
    let e = k
        .bind("edit.undo".into(), vec!["⌘J".into()], false)
        .unwrap_err();
    assert_eq!(
        e,
        VizError::Model {
            message: "⌘J is the key of “Save”".into()
        }
    );
    assert!(matches!(
        k.bind("file.save".into(), vec!["⌘⌘".into()], false),
        Err(VizError::Model { .. })
    ));
    assert_eq!(
        k.lookup(38, cmd(), vizdaw_ffi::KeyPlaceRow::default(), false)
            .as_deref(),
        Some("file.save")
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("mine.vizkeys")
        .to_string_lossy()
        .into_owned();
    k.save_file(path.clone()).unwrap();
    k.reset();
    assert_eq!(
        k.lookup(38, cmd(), vizdaw_ffi::KeyPlaceRow::default(), false),
        None
    );
    assert!(k.load_file(path).unwrap().is_empty());
    assert_eq!(
        k.lookup(38, cmd(), vizdaw_ffi::KeyPlaceRow::default(), false)
            .as_deref(),
        Some("file.save")
    );
    k.reset_one("file.save".into());
    assert_eq!(
        k.lookup(1, cmd(), vizdaw_ffi::KeyPlaceRow::default(), false)
            .as_deref(),
        Some("file.save")
    );
    // Damaged and hostile files: refused whole, the bindings unchanged.
    let before = k.to_json();
    let big = dir.path().join("big.vizkeys");
    std::fs::write(&big, vec![b' '; 300 * 1024]).unwrap();
    assert!(matches!(
        k.load_file(big.to_string_lossy().into_owned()),
        Err(VizError::Model { .. })
    ));
    assert!(matches!(
        k.load_file(dir.path().join("none").to_string_lossy().into_owned()),
        Err(VizError::Io { .. })
    ));
    assert!(matches!(
        k.load_json("garbage".into()),
        Err(VizError::Model { .. })
    ));
    assert!(matches!(
        k.save_file("/nonexistent/dir/k.vizkeys".into()),
        Err(VizError::Io { .. })
    ));
    assert_eq!(k.to_json(), before);
    let skipped = k
        .load_json(r#"{"vizdaw_keys": 1, "bindings": {"no.such": ["F1"]}}"#.into())
        .unwrap();
    assert_eq!(skipped, vec!["no command \"no.such\"".to_string()]);
}

#[test]
fn a_slots_key_name_gives_its_key_code() {
    assert_eq!(vizdaw_ffi::key_code_for("a".into()), Some(0));
    assert_eq!(vizdaw_ffi::key_code_for("F5".into()), Some(96));
    assert_eq!(vizdaw_ffi::key_code_for("space".into()), Some(49));
    assert_eq!(
        vizdaw_ffi::key_code_for("⌘A".into()),
        None,
        "a slot's modifiers are apart"
    );
    assert_eq!(vizdaw_ffi::key_code_for("nope".into()), None);
}

#[test]
fn a_key_press_reads_as_its_chord() {
    let m = |shift, option, command| vizdaw_ffi::ModifiersRow {
        shift,
        control: false,
        option,
        command,
    };
    assert_eq!(
        vizdaw_ffi::chord_text(40, m(true, false, true)).as_deref(),
        Some("⇧⌘K")
    );
    assert_eq!(
        vizdaw_ffi::chord_text(83, m(false, true, false)).as_deref(),
        Some("⌥Keypad1")
    );
    assert_eq!(vizdaw_ffi::chord_text(0xFFFF, m(false, false, false)), None);
}

/// `keys.load` of a device or a FIFO is refused at once; it neither hangs
/// nor reads without bound (final review, Task 5 M4).
#[test]
#[cfg_attr(windows, ignore = "makes a FIFO with mkfifo; Windows has no FIFOs")]
fn loading_a_device_or_a_fifo_is_refused_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe.vizkeys");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let fifo = fifo.to_string_lossy().into_owned();
    std::thread::spawn(move || {
        let k = vizdaw_ffi::Keymap::new();
        let fifo = k.load_file(fifo);
        let zero = k.load_file("/dev/zero".into());
        let _ = tx.send((
            fifo,
            zero,
            k.to_json() == vizdaw_ffi::Keymap::new().to_json(),
        ));
    });
    let (fifo, zero, unchanged) = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("loading a FIFO or /dev/zero hangs");
    assert!(matches!(fifo, Err(VizError::Model { .. })), "{fifo:?}");
    assert!(matches!(zero, Err(VizError::Model { .. })), "{zero:?}");
    assert!(unchanged);
}

/// Which other command has a key (the Keys page offers Replace only for
/// such a key; final review, Task 10 M3).
#[test]
fn taken_by_names_the_other_command_of_the_context() {
    let k = vizdaw_ffi::Keymap::new();
    assert_eq!(
        k.taken_by("transport.stop".into(), "Space".into())
            .as_deref(),
        Some("transport.play_stop")
    );
    assert_eq!(
        k.taken_by("transport.play_stop".into(), "Space".into()),
        None,
        "its own"
    );
    assert_eq!(
        k.taken_by("transport.stop".into(), "F13".into()),
        None,
        "a free key"
    );
    assert_eq!(
        k.taken_by("transport.stop".into(), "⌘⌘".into()),
        None,
        "not a key"
    );
    assert_eq!(
        k.taken_by("no.such".into(), "Space".into()),
        None,
        "no command"
    );
    assert_eq!(
        k.taken_by("step.rest".into(), "Space".into()),
        None,
        "another context's key is no clash"
    );
}

/// Plan 5f-1 Task 11 (Ruling 8): Settings › Keys "Learn MIDI" is enabled
/// only for the commands a key can run, as `learn_command` checks: no
/// required parameter, no dialog that always opens, not a surface command.
#[test]
fn rows_say_which_commands_can_be_learned_to_midi() {
    let rows = vizdaw_ffi::Keymap::new().rows();
    let learnable = |id: &str| rows.iter().find(|r| r.id == id).unwrap().learnable;
    assert!(learnable("edit.undo") && learnable("transport.play"));
    assert!(!learnable("automation.gesture"), "a required parameter");
    assert!(!learnable("file.open"), "a dialog that always opens");
    assert!(!learnable("surface.add"), "a surface command");
}

/// Plan 7d controller ruling (customised, after B2): a row is customised
/// when the user set its bindings — a keys file entry for it (any keys,
/// its defaults or a subset included) or a change to its own row in
/// Settings › Keys. Losing a default to another command's binding (a keys
/// file, its saved copy reloaded, Settings' Replace) does not; the flag
/// survives a save and a reload.
#[test]
fn a_row_is_customised_when_the_user_set_it() {
    let ff = |k: &vizdaw_ffi::Keymap| {
        k.rows()
            .into_iter()
            .find(|r| r.id == "transport.fast_forward")
            .unwrap()
    };
    let reloaded = |k: &vizdaw_ffi::Keymap| {
        let again = vizdaw_ffi::Keymap::new();
        assert!(again.load_json(k.to_json()).unwrap().is_empty());
        again
    };
    // b: a keys file gives Keypad+ to Loop.
    let k = vizdaw_ffi::Keymap::new();
    k.load_json(r#"{"vizdaw_keys": 1, "bindings": {"transport.loop": ["Keypad+"]}}"#.into())
        .unwrap();
    let row = ff(&k);
    assert_eq!(row.keys, vec!["⇧."]);
    assert!(row.yields && !row.customised, "b");
    // c: saved and read back.
    let again = reloaded(&k);
    let row = ff(&again);
    assert_eq!(row.keys, vec!["⇧."]);
    assert!(!row.customised, "c");
    // g: Settings' Replace takes Keypad+ for Loop, also after a reload.
    let k = vizdaw_ffi::Keymap::new();
    k.bind("transport.loop".into(), vec!["Keypad+".into()], true)
        .unwrap();
    assert!(!ff(&k).customised, "g");
    assert!(!ff(&reloaded(&k)).customised, "g reloaded");
    // M3: a file listing exactly the defaults is the user's, and stays so.
    let k = vizdaw_ffi::Keymap::new();
    k.load_json(
        r#"{"vizdaw_keys": 1, "bindings": {"transport.fast_forward": ["⇧.", "Keypad+"]}}"#.into(),
    )
    .unwrap();
    assert_eq!(ff(&k).keys, vec!["⇧.", "Keypad+"]);
    assert!(ff(&k).customised, "M3");
    assert!(ff(&reloaded(&k)).customised, "M3 reloaded");
    // A file binding a subset of the defaults (Keypad+ only).
    let k = vizdaw_ffi::Keymap::new();
    k.load_json(
        r#"{"vizdaw_keys": 1, "bindings": {"transport.fast_forward": ["Keypad+"]}}"#.into(),
    )
    .unwrap();
    assert_eq!(ff(&k).keys, vec!["Keypad+"]);
    assert!(ff(&k).customised, "a subset");
    assert!(ff(&reloaded(&k)).customised, "a subset reloaded");
    // Settings › Keys on its own row, even to its defaults; a reset
    // gives it back.
    let k = vizdaw_ffi::Keymap::new();
    k.bind(
        "transport.fast_forward".into(),
        vec!["⇧.".into(), "Keypad+".into()],
        false,
    )
    .unwrap();
    assert!(ff(&k).customised, "its own row");
    assert!(ff(&reloaded(&k)).customised, "its own row reloaded");
    k.reset_one("transport.fast_forward".into());
    assert!(!ff(&k).customised, "reset");
    k.bind("transport.fast_forward".into(), vec!["F6".into()], false)
        .unwrap();
    k.reset();
    assert!(!ff(&k).customised, "reset all");
    assert!(!ff(&reloaded(&k)).customised);
}
