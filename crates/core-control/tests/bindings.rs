//! Key bindings (plan 4f Task 2): chords, defaults from the registry,
//! contexts, binding and resetting, and the bindings document.

use core_control::bindings::{
    BindError, COMMAND, Chord, KeyPlace, Keymap, MAX_CHORDS, MAX_JSON, SHIFT, default_chords,
};
use core_control::registry::{COMMANDS, Class, CommandSpec, KeyContext};
use proptest::prelude::*;
use serde_json::json;

const ENTERING: KeyPlace = KeyPlace {
    step_entry: true,
    step_editor: false,
};
const EDITING: KeyPlace = KeyPlace {
    step_entry: false,
    step_editor: true,
};
const BOTH: KeyPlace = KeyPlace {
    step_entry: true,
    step_editor: true,
};

fn c(text: &str) -> Chord {
    Chord::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

const fn spec(
    id: &'static str,
    shortcut: Option<&'static str>,
    extra_keys: &'static [&'static str],
    context: KeyContext,
) -> CommandSpec {
    CommandSpec {
        id,
        menu: "Test",
        title: id,
        shortcut,
        extra_keys,
        menu_item: false,
        context,
        document: true,
        params: &[],
        dialogs: &[],
        yields: false,
        class: Class::Refused,
        help: "",
    }
}

/// A global locator and marker key, and step entry keys on the same keys.
static TABLE: &[CommandSpec] = &[
    spec("locator.go_1", Some("1"), &[], KeyContext::Global),
    spec("transport.next", Some("."), &[], KeyContext::Global),
    spec("transport.stop", Some("S"), &[], KeyContext::Global),
    spec("step.whole", Some("1"), &["Keypad1"], KeyContext::StepEntry),
    spec("step.dot", Some("."), &["Keypad."], KeyContext::StepEntry),
    spec("step.rest", None, &[], KeyContext::StepEntry),
];

/// Every chord is held by at most one command per context.
fn no_collisions(k: &Keymap) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    k.table().iter().all(|s| {
        k.chords(s.id)
            .into_iter()
            .all(|ch| seen.insert((s.context, ch)))
    })
}

#[test]
fn chords_read_and_write_as_menus_show_them() {
    let save_as = c("⇧⌘S");
    assert_eq!(
        save_as,
        Chord {
            code: 1,
            mods: SHIFT | COMMAND
        }
    );
    assert_eq!(save_as.text(), "⇧⌘S");
    assert_eq!(c("⌘⇧s"), save_as, "any order, any case");
    assert_eq!(c("⌥⇧1").text(), "⌥⇧1");
    assert_eq!(c("left"), c("←"));
    assert_eq!(c("esc"), c("Escape"));
    assert_eq!(c("Keypad1").code, 83);
    assert_eq!(c("keypad.").code, 65);
    assert_eq!(c("F5").code, 96);
    assert_eq!(c("space").text(), "Space");
    for bad in ["", "⌘", "⌘⌘S", "Hyper", "SS", "⌘ S S", "Keypad", "F13"] {
        assert!(Chord::parse(bad).is_err(), "{bad:?}");
    }
    // Every key VizDAW binds, with every modifier set, round-trips.
    for code in 0..=200u16 {
        for mods in 0..16u8 {
            if let Some(ch) = Chord::new(code, mods) {
                assert_eq!(Chord::parse(&ch.text()), Ok(ch), "{}", ch.text());
            }
        }
    }
    assert_eq!(Chord::new(0xFFFF, 0), None, "a key no US key types");
    assert_eq!(Chord::new(0, 0xFF).map(|x| x.mods), Some(15));
    assert_eq!(c("⌘S").menu_key(), "s");
    assert_eq!(c("Space").menu_key(), " ");
    assert_eq!(c("←").menu_key(), "\u{f702}");
    assert_eq!(c("F5").menu_key(), "\u{f708}");
    assert_eq!(c("F").menu_key(), "f");
    assert_eq!(c("Keypad1").menu_key(), "1");
    assert_eq!(c("Delete").menu_key(), "\u{8}");
    assert_eq!(c("ForwardDelete").menu_key(), "\u{f728}");
    assert_ne!(c("ForwardDelete").menu_key(), c("Delete").menu_key());
    assert_eq!(Chord::of_slot("a", 8), Some(c("⌘A")));
    assert_eq!(Chord::of_slot("F5", 4 | 16), Some(c("⌥F5")));
    assert_eq!(Chord::of_slot("nope", 0), None);
    assert!(c("1").number_row() && c("0").number_row());
    assert!(!c("Keypad1").number_row() && !c("Q").number_row());
}

#[test]
fn the_registrys_defaults_parse_and_never_collide() {
    let k = Keymap::default();
    for s in COMMANDS {
        let n = usize::from(s.shortcut.is_some()) + s.extra_keys.len();
        assert_eq!(
            default_chords(s).len(),
            n,
            "{}: a default does not parse",
            s.id
        );
        for ch in default_chords(s) {
            assert_eq!(
                k.holder(ch, s.context),
                Some(s.id),
                "{} {}",
                s.id,
                ch.text()
            );
        }
    }
    assert!(no_collisions(&k));
    assert_eq!(
        k.lookup(c("Space"), KeyPlace::default(), false),
        Some("transport.play_stop")
    );
    assert_eq!(k.lookup(c("⌘S"), ENTERING, true), Some("file.save"));
    assert_eq!(
        k.lookup(c("⌥⌘1"), KeyPlace::default(), false),
        Some("editors.piano_roll_window")
    );
    assert_eq!(k.lookup(c("X"), KeyPlace::default(), false), None);
}

#[test]
fn step_entry_keys_win_while_it_is_on_unless_the_number_row_is_reserved() {
    let k = Keymap::new(TABLE);
    assert!(no_collisions(&k));
    assert_eq!(
        k.lookup(c("1"), KeyPlace::default(), false),
        Some("locator.go_1")
    );
    assert_eq!(k.lookup(c("1"), ENTERING, false), Some("step.whole"));
    assert_eq!(
        k.lookup(c("1"), ENTERING, true),
        Some("locator.go_1"),
        "the row is the locators'"
    );
    assert_eq!(
        k.lookup(c("Keypad1"), ENTERING, true),
        Some("step.whole"),
        "the keypad still enters"
    );
    assert_eq!(
        k.lookup(c("Keypad1"), KeyPlace::default(), false),
        None,
        "step keys are off outside step entry"
    );
    assert_eq!(
        k.lookup(c("."), ENTERING, true),
        Some("step.dot"),
        "only the number row is reserved"
    );
    assert_eq!(
        k.lookup(c("S"), ENTERING, false),
        Some("transport.stop"),
        "global keys still work"
    );
}

#[test]
fn binding_refuses_a_taken_key_unless_it_replaces() {
    let mut k = Keymap::default();
    k.bind("file.save", &[c("⌘J"), c("⌘J")], false).unwrap();
    assert_eq!(k.chords("file.save"), vec![c("⌘J")], "deduplicated");
    assert_eq!(
        k.lookup(c("⌘S"), KeyPlace::default(), false),
        None,
        "⌘S is free now"
    );
    let e = k.bind("edit.undo", &[c("⌘J")], false).unwrap_err();
    assert_eq!(
        e,
        BindError::Taken {
            chord: c("⌘J"),
            other: "file.save"
        }
    );
    assert_eq!(e.to_string(), "⌘J is the key of “Save”");
    k.bind("edit.undo", &[c("⌘J"), c("⌘Z")], true).unwrap();
    assert_eq!(k.chords("file.save"), Vec::<Chord>::new(), "taken away");
    assert_eq!(
        k.lookup(c("⌘J"), KeyPlace::default(), false),
        Some("edit.undo")
    );
    assert_eq!(
        k.bind("nope.nope", &[], false),
        Err(BindError::UnknownCommand("nope.nope".into()))
    );
    let five: Vec<Chord> = ["F1", "F2", "F3", "F4", "F5"]
        .iter()
        .map(|t| c(t))
        .collect();
    assert_eq!(k.bind("file.save", &five, false), Err(BindError::TooMany));
    assert_eq!(five.len(), MAX_CHORDS + 1);
    // Contexts are separate: a step key may share a global key, not
    // another step key.
    let mut t = Keymap::new(TABLE);
    t.bind("step.rest", &[c("S")], false).unwrap();
    assert_eq!(
        t.bind("step.rest", &[c("1")], false),
        Err(BindError::Taken {
            chord: c("1"),
            other: "step.whole"
        })
    );
    assert!(no_collisions(&k) && no_collisions(&t));
}

#[test]
fn resetting_gives_defaults_back_but_not_ones_taken_since() {
    let mut k = Keymap::default();
    k.bind("edit.undo", &[c("⌘S")], true).unwrap();
    k.reset_one("file.save");
    assert_eq!(
        k.chords("file.save"),
        Vec::<Chord>::new(),
        "⌘S stays with Undo"
    );
    k.reset_one("edit.undo");
    assert_eq!(k.chords("edit.undo"), vec![c("⌘Z")]);
    k.reset_one("file.save");
    assert_eq!(k.chords("file.save"), vec![c("⌘S")]);
    assert!(k.changed().is_empty(), "back to the defaults");
    k.bind("file.save", &[], false).unwrap();
    assert_eq!(k.changed(), vec!["file.save"], "unbound is a change");
    k.reset();
    assert_eq!(k, Keymap::default());
}

#[test]
fn the_document_holds_only_changes_and_reads_back() {
    let mut k = Keymap::default();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&k.to_json()).unwrap(),
        json!({"vizdaw_keys": 1, "bindings": {}})
    );
    k.bind("file.save", &[c("⌘J"), c("F5")], false).unwrap();
    k.bind("edit.redo", &[], false).unwrap();
    let text = k.to_json();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&text).unwrap(),
        json!({"vizdaw_keys": 1, "bindings": {"edit.redo": [], "file.save": ["⌘J", "F5"]}})
    );
    let (back, skipped) = Keymap::from_json(COMMANDS, &text).unwrap();
    assert_eq!(back, k);
    assert!(skipped.is_empty(), "{skipped:?}");
}

#[test]
fn a_damaged_document_loads_what_it_can() {
    let doc = json!({"vizdaw_keys": 1, "bindings": {
        "nope.nope": ["⌘K"],
        "edit.undo": "⌘Z",
        "edit.redo": ["⌘⌘Z", 7, "⇧⌘Z"],
        "file.new": ["F1", "F2", "F3", "F4", "F5", "F6"],
        "transport.play_stop": ["⌘O"],
        "file.save": ["⌘Y"],
        "file.save_as": ["⌘S"],
    }});
    let (k, skipped) = Keymap::from_json(COMMANDS, &doc.to_string()).unwrap();
    assert!(no_collisions(&k));
    assert_eq!(k.chords("edit.redo"), vec![c("⇧⌘Z")]);
    assert_eq!(k.chords("edit.undo"), vec![c("⌘Z")], "unreadable: defaults");
    assert_eq!(k.chords("file.new").len(), MAX_CHORDS);
    assert_eq!(
        k.chords("transport.play_stop"),
        Vec::<Chord>::new(),
        "⌘O is still Open's"
    );
    assert_eq!(k.chords("file.save"), vec![c("⌘Y")]);
    assert_eq!(k.chords("file.save_as"), vec![c("⌘S")], "keys may move");
    let joined = skipped.join("\n");
    for part in [
        "no command \"nope.nope\"",
        "edit.undo: the keys are not a list",
        "edit.redo: \"⌘⌘Z\" repeats a modifier",
        "edit.redo: a key is not text",
        "file.new: more than 4 keys",
        "transport.play_stop: ⌘O is already the key of file.open",
    ] {
        assert!(joined.contains(part), "{part:?} in\n{joined}");
    }
    for bad in [
        "garbage".to_string(),
        json!({"vizdaw_keys": 2, "bindings": {}}).to_string(),
        json!({"vizdaw_keys": 1}).to_string(),
        json!([1, 2]).to_string(),
        format!(
            "{{\"vizdaw_keys\":1,\"bindings\":{{}},\"pad\":\"{}\"}}",
            "x".repeat(MAX_JSON)
        ),
    ] {
        assert!(
            Keymap::from_json(COMMANDS, &bad).is_err(),
            "{}",
            &bad[..bad.len().min(40)]
        );
    }
}

fn any_key_text() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("⌘S".to_string()),
        Just("1".to_string()),
        Just("Space".to_string()),
        Just("Keypad1".to_string()),
        Just("⌥⇧1".to_string()),
        Just("⌘⌘".to_string()),
        "[⌘⌥⇧⌃]{0,3}[A-Za-z0-9.←]{0,2}",
        ".{0,6}",
    ]
}

fn any_id() -> impl Strategy<Value = String> {
    prop_oneof![
        (0..COMMANDS.len()).prop_map(|i| COMMANDS[i].id.to_string()),
        "[a-z._]{0,12}",
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// A hostile document loads or is refused; a loaded keymap never has
    /// a key twice in a context, and writes back to itself.
    #[test]
    fn hostile_documents_never_collide(
        entries in prop::collection::vec((any_id(), prop::collection::vec(any_key_text(), 0..6)), 0..12),
        version in prop_oneof![Just(json!(1)), Just(json!(2)), Just(json!("1")), Just(json!(null))],
    ) {
        let mut b = serde_json::Map::new();
        for (id, keys) in entries {
            b.insert(id, json!(keys));
        }
        let doc = json!({"vizdaw_keys": version, "bindings": b}).to_string();
        if let Ok((k, _)) = Keymap::from_json(COMMANDS, &doc) {
            prop_assert!(no_collisions(&k));
            let (again, skipped) = Keymap::from_json(COMMANDS, &k.to_json()).unwrap();
            prop_assert_eq!(&again, &k);
            prop_assert!(skipped.is_empty());
        }
    }

    /// Any sequence of binds and resets keeps every key in one command
    /// per context.
    #[test]
    fn binds_and_resets_never_collide(
        ops in prop::collection::vec((0..COMMANDS.len(), prop::collection::vec(any_key_text(), 0..5), any::<bool>(), 0..8u8), 0..24),
    ) {
        let mut k = Keymap::default();
        for (i, keys, replace, op) in ops {
            let id = COMMANDS[i].id;
            let chords: Vec<Chord> = keys.iter().filter_map(|t| Chord::parse(t).ok()).collect();
            match op {
                0 => k.reset_one(id),
                1 => k.reset(),
                _ => {
                    let before = k.clone();
                    if k.bind(id, &chords, replace).is_err() {
                        prop_assert_eq!(&k, &before, "a refused bind changes nothing");
                    }
                }
            }
            prop_assert!(no_collisions(&k));
        }
    }
}

#[test]
fn a_slot_clashes_with_a_global_or_a_step_entry_key() {
    let k = Keymap::default();
    assert_eq!(k.slot_clash("s", 8), Some("file.save"), "a global key");
    assert_eq!(k.slot_clash("=", 0), Some("step.tie"), "a step-only key");
    assert_eq!(k.slot_clash("/", 0), Some("step.triplet"));
    assert_eq!(k.slot_clash("4", 0), Some("locator.go_4"), "global first");
    assert_eq!(k.slot_clash("q", 2), None, "a free key");
    assert_eq!(k.slot_clash("nope", 0), None, "not a key");
}

/// The Step Editor's own keys, as Settings › Keys and its manual page list
/// them.
const EDITOR_KEYS: [(&str, &str); 9] = [
    ("←", "pattern.previous_step"),
    ("→", "pattern.next_step"),
    ("↑", "pattern.previous_row"),
    ("↓", "pattern.next_row"),
    ("Return", "pattern.toggle_step"),
    ("⇧↑", "pattern.velocity_up"),
    ("⇧↓", "pattern.velocity_down"),
    ("⇧→", "pattern.repeats_up"),
    ("⇧←", "pattern.repeats_down"),
];

#[test]
fn the_step_editor_has_its_own_keys() {
    let k = Keymap::default();
    for (key, id) in EDITOR_KEYS {
        assert_eq!(k.lookup(c(key), EDITING, false), Some(id), "{key}");
        assert_eq!(k.lookup(c(key), BOTH, false), Some(id), "{key}, entering");
        assert_ne!(
            k.lookup(c(key), KeyPlace::default(), false),
            Some(id),
            "{key} elsewhere"
        );
    }
    let own: Vec<&str> = COMMANDS
        .iter()
        .filter(|s| s.context == KeyContext::StepEditor)
        .map(|s| s.id)
        .collect();
    assert_eq!(own.len(), EDITOR_KEYS.len(), "{own:?}");
    assert_eq!(KeyContext::StepEditor.name(), "step_editor");
}

#[test]
fn return_toggles_only_in_the_step_editor() {
    let k = Keymap::default();
    let ret = |place| k.lookup(c("Return"), place, false);
    assert_eq!(ret(EDITING), Some("pattern.toggle_step"));
    assert_eq!(ret(KeyPlace::default()), Some("transport.return_to_start"));
    assert_eq!(ret(ENTERING), Some("transport.return_to_start"));
}

#[test]
fn space_still_plays() {
    let k = Keymap::default();
    for place in [KeyPlace::default(), EDITING, BOTH] {
        assert_eq!(
            k.lookup(c("Space"), place, false),
            Some("transport.play_stop")
        );
    }
}

#[test]
fn arrows_select_tracks_elsewhere() {
    let k = Keymap::default();
    for (key, id) in [("↑", "track.select_previous"), ("↓", "track.select_next")] {
        assert_eq!(k.lookup(c(key), KeyPlace::default(), false), Some(id));
    }
}

#[test]
fn a_key_can_be_used_once_in_each_place() {
    let mut k = Keymap::default();
    // J in all three.
    for id in ["transport.stop", "step.rest", "pattern.toggle_step"] {
        k.bind(id, &[c("J")], false).unwrap();
    }
    let j = |k: &Keymap, place| k.lookup(c("J"), place, false);
    assert_eq!(j(&k, KeyPlace::default()), Some("transport.stop"));
    assert_eq!(j(&k, EDITING), Some("pattern.toggle_step"));
    assert_eq!(j(&k, ENTERING), Some("step.rest"));
    assert_eq!(j(&k, BOTH), Some("step.rest"), "step entry's first");
    // A second one in the same place is refused.
    assert_eq!(
        k.bind("pattern.velocity_up", &[c("J")], false),
        Err(BindError::Taken {
            chord: c("J"),
            other: "pattern.toggle_step",
        })
    );
    k.bind("pattern.velocity_up", &[c("J")], true).unwrap();
    assert_eq!(j(&k, EDITING), Some("pattern.velocity_up"));
    assert_eq!(j(&k, KeyPlace::default()), Some("transport.stop"));
    let (again, skipped) = Keymap::from_json(COMMANDS, &k.to_json()).unwrap();
    assert_eq!((again, skipped), (k, vec![]));
}

/// The number row kept for locators is kept in the Step Editor too.
#[test]
fn a_reserved_number_row_is_not_the_step_editors() {
    let mut k = Keymap::default();
    k.bind("pattern.toggle_step", &[c("1")], false).unwrap();
    assert_eq!(
        k.lookup(c("1"), EDITING, false),
        Some("pattern.toggle_step")
    );
    assert_eq!(k.lookup(c("1"), EDITING, true), Some("locator.go_1"));
}

/// A keys file from before the Step Editor had keys: nothing in it
/// changes, and it is written back as it was.
#[test]
fn a_keys_file_from_before_opens_unchanged() {
    let old = json!({"vizdaw_keys": 1, "bindings": {
        "file.save": ["Return"],
        "step.rest": ["→"],
        "track.select_next": ["⇧↓", "↓"],
        "transport.return_to_start": ["Home"],
    }})
    .to_string();
    let (k, skipped) = Keymap::from_json(COMMANDS, &old).unwrap();
    assert_eq!(skipped, Vec::<String>::new());
    let at = |key, place| k.lookup(c(key), place, false);
    assert_eq!(at("Return", KeyPlace::default()), Some("file.save"));
    assert_eq!(at("→", ENTERING), Some("step.rest"));
    assert_eq!(at("→", BOTH), Some("step.rest"));
    assert_eq!(at("⇧↓", KeyPlace::default()), Some("track.select_next"));
    assert_eq!(at("Return", EDITING), Some("pattern.toggle_step"));
    let written: serde_json::Value = serde_json::from_str(&k.to_json()).unwrap();
    let read: serde_json::Value = serde_json::from_str(&old).unwrap();
    assert_eq!(written, read);
}

/// A slot would never be pressed in the Step Editor: it says so.
#[test]
fn a_slot_clashes_with_a_step_editor_key() {
    let k = Keymap::default();
    assert_eq!(
        k.slot_clash("left", 0),
        Some("pattern.previous_step"),
        "a key of the Step Editor only"
    );
    assert_eq!(
        k.slot_clash("return", 0),
        Some("transport.return_to_start"),
        "global first"
    );
}

/// A slot cannot take a key macOS or the app menu keeps (final review
/// M-4): the clash names that key's title.
#[test]
fn a_slot_cannot_take_a_system_key() {
    let k = Keymap::default();
    assert_eq!(k.slot_clash("q", 8), Some("Quit VizDAW"));
    assert_eq!(k.slot_clash("h", 8), Some("Hide VizDAW"));
    assert_eq!(k.slot_clash("h", 12), Some("Hide Others"));
    assert_eq!(k.slot_clash("m", 8), Some("Minimize"));
    assert_eq!(k.slot_clash(",", 8), Some("Settings…"));
    assert_eq!(k.slot_clash("tab", 8), Some("Switch Apps"));
    assert_eq!(k.slot_clash("w", 8), Some("file.close"), "a command first");
    let mut k = k;
    k.bind("file.close", &[], false).unwrap();
    assert_eq!(k.slot_clash("w", 8), Some("Close Window"), "kept unbound");
    assert_eq!(k.slot_clash("q", 0), None, "plain Q is free");
    assert_eq!(k.slot_clash("q", 4), None, "⌥Q is free");
}

/// Controller ruling I3 (plan 7d Ruling 4): a key the user's keys file
/// gives another command stays that command's; the new default gives way
/// silently. With nothing bound, or bound to the new command itself, the
/// defaults stand.
#[test]
fn a_keys_file_key_wins_over_a_new_default() {
    let load = |bindings: serde_json::Value| {
        let doc = json!({"vizdaw_keys": 1, "bindings": bindings}).to_string();
        Keymap::from_json(COMMANDS, &doc).unwrap()
    };
    let (k, skipped) = load(json!({"transport.loop": ["Keypad+"]}));
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(
        k.lookup(c("Keypad+"), KeyPlace::default(), false),
        Some("transport.loop")
    );
    assert_eq!(k.chords("transport.loop"), vec![c("Keypad+")]);
    assert_eq!(k.chords("transport.fast_forward"), vec![c("⇧.")]);
    assert_eq!(
        k.chords("transport.rewind"),
        vec![c("⇧,"), c("Keypad-")],
        "untouched"
    );
    assert_eq!(k.lookup(c("Keypad+"), ENTERING, false), Some("step.tie"));

    let (k, skipped) = load(json!({}));
    assert!(skipped.is_empty());
    assert_eq!(
        k.chords("transport.fast_forward"),
        vec![c("⇧."), c("Keypad+")]
    );
    assert_eq!(k.chords("transport.rewind"), vec![c("⇧,"), c("Keypad-")]);

    let (k, skipped) = load(json!({"transport.fast_forward": ["Keypad+"]}));
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(
        k.lookup(c("Keypad+"), KeyPlace::default(), false),
        Some("transport.fast_forward")
    );
    // Bound explicitly, it is a user binding like any other.
    let (k, skipped) = load(json!({
        "transport.fast_forward": ["Keypad+"],
        "transport.loop": ["Keypad+"],
    }));
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(
        k.lookup(c("Keypad+"), KeyPlace::default(), false),
        Some("transport.fast_forward")
    );
}

/// Plan tracks Task 2 (7d controller ruling I3): the Track menu's default
/// keys give way to a key the user's keys file gave another command.
#[test]
fn a_keys_file_key_wins_over_the_track_defaults() {
    let (opt_cmd_a, opt_cmd_s, opt_cmd_x) = (c("⌥⌘A"), c("⌥⌘S"), c("⌥⌘X"));
    let file = json!({"vizdaw_keys": 1, "bindings": {"transport.loop": ["⌥⌘A"]}});
    let (k, skipped) = Keymap::from_json(COMMANDS, &file.to_string()).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(
        k.lookup(opt_cmd_a, KeyPlace::default(), false),
        Some("transport.loop")
    );
    assert!(k.chords("track.new_audio").is_empty());
    assert_eq!(k.chords("track.new_instrument"), vec![opt_cmd_s]);
    let k = Keymap::new(COMMANDS);
    assert_eq!(k.chords("track.new_audio"), vec![opt_cmd_a]);
    assert_eq!(k.chords("track.new_instrument"), vec![opt_cmd_s]);
    assert_eq!(k.chords("track.new_midi"), vec![opt_cmd_x]);
    for s in COMMANDS.iter().filter(|s| !s.id.starts_with("track.new_")) {
        let held = k.chords(s.id);
        for ch in [opt_cmd_a, opt_cmd_s, opt_cmd_x] {
            assert!(!held.contains(&ch), "{} holds a track key", s.id);
        }
    }
}

#[test]
fn help_search_key_is_free() {
    let chord = c("⇧⌘/");
    assert_eq!(
        Keymap::default().holder(chord, KeyContext::Global),
        Some("help.search")
    );
    let holders: Vec<_> = COMMANDS
        .iter()
        .filter(|s| default_chords(s).contains(&chord))
        .map(|s| s.id)
        .collect();
    assert_eq!(holders, ["help.search"]);
    assert!(
        !core_control::bindings::RESERVED
            .iter()
            .any(|(k, m, _)| *k == "/" && *m == SHIFT | COMMAND)
    );
}

#[test]
fn a_users_shift_cmd_slash_wins_over_help_search() {
    let (k, skipped) = Keymap::from_json(
        COMMANDS,
        r#"{"vizdaw_keys":1,"bindings":{"transport.play_stop":["⇧⌘/"]}}"#,
    )
    .unwrap();
    assert_eq!(
        k.holder(c("⇧⌘/"), KeyContext::Global),
        Some("transport.play_stop")
    );
    assert!(k.chords("help.search").is_empty());
    assert!(skipped.is_empty(), "{skipped:?}");
}

/// ⌘L and ⌘K became defaults on 2026-12-23: a key the user had already
/// given another command stays theirs.
#[test]
fn a_saved_key_wins_over_a_new_default() {
    for (key, new) in [("⌘L", "edit.loop_regions"), ("⌘K", "edit.repeat")] {
        assert_eq!(
            Keymap::default().lookup(c(key), KeyPlace::default(), false),
            Some(new)
        );
        let saved = format!(r#"{{"vizdaw_keys":1,"bindings":{{"file.save":["{key}"]}}}}"#);
        let (k, skipped) = Keymap::from_json(core_control::registry::COMMANDS, &saved).unwrap();
        assert_eq!(
            k.lookup(c(key), KeyPlace::default(), false),
            Some("file.save")
        );
        assert_eq!(skipped, Vec::<String>::new());
    }
}
