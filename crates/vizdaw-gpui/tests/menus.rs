//! The menu model and key bindings built from the command registry.

use std::sync::Arc;

use core_control::bindings::{Chord, Keymap};
use core_control::registry;
use gpui::KeyBindingContextPredicate;
use vizdaw_app::DocumentModel;
use vizdaw_app::commands;
use vizdaw_app::testing::demo_fake;
use vizdaw_gpui::menus::{self, ItemSpec, MenuModel, UNMODIFIED_KEYS, keystroke, menu_model};

fn titles(m: &MenuModel) -> Vec<&str> {
    m.menus.iter().map(|s| s.title.as_str()).collect()
}

/// The item titled `title` in menu `menu`: (id, title, keys, enabled).
fn item<'a>(
    m: &'a MenuModel,
    menu: &str,
    title: &str,
) -> (&'a str, &'a str, Option<&'a str>, bool) {
    menu_of(m, menu)
        .iter()
        .find_map(|i| match i {
            ItemSpec::Command {
                id,
                title: t,
                keys,
                enabled,
                ..
            } if t == title => Some((*id, t.as_str(), keys.as_deref(), *enabled)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no item {title} in {menu}"))
}

/// The key bindings but the Select and Modify panel's copies of the
/// document's chords (`the_panel_binds_the_documents_chords_but_no_bare_keys`).
fn window_bindings(keymap: &Keymap) -> Vec<gpui::KeyBinding> {
    let panel = KeyBindingContextPredicate::parse(menus::MODIFY_PANEL_CONTEXT).unwrap();
    menus::bindings(keymap)
        .into_iter()
        .filter(|b| {
            b.predicate().as_deref() != Some(&panel) || b.action().name() == "modify_panel::Apply"
        })
        .collect()
}

fn demo_doc() -> DocumentModel {
    DocumentModel::new(Arc::new(demo_fake())).expect("a document")
}

#[test]
fn the_menu_model_has_its_twelve_menus_in_order() {
    let keymap = Keymap::default();
    let doc = demo_doc();
    for front in [None, Some(&doc)] {
        let m = menu_model(front, &keymap);
        assert_eq!(
            titles(&m),
            [
                "VizDAW",
                "File",
                "Edit",
                "View",
                "Editors",
                "Modify",
                "Track",
                "Audio",
                "MIDI",
                "Transport",
                "Window",
                "Help"
            ]
        );
    }
    let m = menu_model(Some(&doc), &keymap);
    let edit: Vec<Option<&str>> = m.menus[2]
        .items
        .iter()
        .map(|i| match i {
            ItemSpec::Command { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        edit,
        [
            Some("Undo"),
            Some("Redo"),
            None,
            Some("Cut"),
            Some("Copy"),
            Some("Paste"),
            Some("Duplicate"),
            Some("Repeat"),
            Some("Select All"),
            None,
            Some("Split at Playhead"),
            Some("Join"),
            Some("Mute or Unmute Regions"),
            Some("Loop or Unloop Regions"),
            Some("Rename Region"),
        ]
    );
    let track: Vec<Option<&str>> = m.menus[6]
        .items
        .iter()
        .map(|i| match i {
            ItemSpec::Command { id, .. } => Some(*id),
            ItemSpec::Submenu { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    let mut want = vec![
        Some("track.new_audio"),
        Some("track.new_instrument"),
        Some("track.new_midi"),
        None,
        Some("track.duplicate"),
        Some("track.delete"),
        Some("track.rename"),
        Some("track.bounce_in_place"),
        None,
        Some("track.select_previous"),
        Some("track.select_next"),
        None,
        Some("Automation"),
        None,
        Some("track.make_mine"),
    ];
    if core_control::track_flags::OFFERED {
        let ids = core_control::track_flags::IDS.iter().map(|id| Some(*id));
        want.splice(9..9, ids.chain([None]));
    }
    assert_eq!(track, want);

    let ids = |i: usize| -> Vec<Option<&str>> {
        m.menus[i]
            .items
            .iter()
            .map(|i| match i {
                ItemSpec::Command { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        ids(3),
        [
            Some("ui.view_arrange"),
            Some("ui.view_mix"),
            None,
            Some("ui.toggle_left"),
            Some("ui.toggle_bottom"),
            Some("ui.toggle_right"),
            None,
            Some("ui.customize_transport"),
        ]
    );
    // The bar is a preference: its sheet is offered with or without a
    // document.
    for front in [None, Some(&doc)] {
        let m = menu_model(front, &keymap);
        let (id, title, _, enabled) = item(&m, "View", "Customize Transport Bar\u{2026}");
        assert_eq!(
            (id, title),
            ("ui.customize_transport", "Customize Transport Bar\u{2026}")
        );
        assert!(enabled);
    }
    assert_eq!(
        ids(10),
        [
            Some("window.mixer"),
            Some("window.plugin_manager"),
            Some("window.media_pool"),
            Some("window.song_notes"),
        ]
    );
    // The MIDI menu: the editors, then what were three menus.
    let midi = |title: &str| -> Vec<Option<&str>> {
        menu_of(&m, title)
            .iter()
            .map(|i| match i {
                ItemSpec::Command { id, .. } => Some(*id),
                ItemSpec::Submenu { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        midi("MIDI"),
        [
            Some("editors.piano_roll"),
            Some("editors.list"),
            Some("editors.strip_chart"),
            Some("editors.drum_grid"),
            Some("editors.step_editor"),
            None,
            Some("Sequence"),
            Some("Drum"),
            Some("Pattern"),
            Some("Step Entry"),
        ]
    );
    assert_eq!(
        midi("Step Entry"),
        [
            Some("step.entry"),
            None,
            Some("step.whole"),
            Some("step.half"),
            Some("step.quarter"),
            Some("step.eighth"),
            Some("step.sixteenth"),
            Some("step.thirty_second"),
            None,
            Some("step.dot"),
            Some("step.triplet"),
            Some("step.tie"),
            Some("step.rest"),
            Some("step.delete_last"),
        ]
    );
    assert_eq!(
        ids(4),
        [
            Some("editors.piano_roll"),
            Some("editors.list"),
            Some("editors.strip_chart"),
            Some("editors.drum_grid"),
            Some("editors.step_editor"),
            Some("editors.audio_editor"),
            None,
            Some("editors.piano_roll_window"),
            Some("editors.list_window"),
            Some("editors.strip_chart_window"),
            Some("editors.drum_grid_window"),
            Some("editors.step_editor_window"),
            None,
            Some("editors.close_detail"),
            Some("editors.insert_event"),
            None,
            Some("editors.nudge_earlier"),
            Some("editors.nudge_later"),
            Some("editors.nudge_up"),
            Some("editors.nudge_down"),
            None,
            Some("editors.snap"),
            None,
            Some("editors.tool_arrow"),
            Some("editors.tool_pencil"),
            Some("editors.tool_eraser"),
            Some("editors.tool_split"),
        ]
    );
}

/// Swift `AppCommands.swift:461-467`: the nudges, ⌥←→↑↓ from the registry,
/// enabled with selected events in sight and no text being typed in.
/// Their keys are bare chords: they act in the document window only where
/// no text field has the keyboard (there ⌥-arrows move its cursor), and
/// the Select and Modify panel does not take them.
/// The Audio menu after Track and before MIDI: the region commands, with
/// a separator before the external pair, then the Audio Editor; with
/// nothing selected every region item is off.
#[test]
fn the_audio_menu_follows_the_track_menu() {
    let keymap = Keymap::default();
    let doc = demo_doc();
    assert!(doc.selection().events.is_empty());
    let m = menu_model(Some(&doc), &keymap);
    let t = titles(&m);
    let track = t.iter().position(|t| *t == "Track").unwrap();
    assert_eq!(
        &t[track - 1..track + 3],
        ["Modify", "Track", "Audio", "MIDI"]
    );
    let items: Vec<Option<(&str, &str, bool)>> = menu_of(&m, "Audio")
        .iter()
        .map(|i| match i {
            ItemSpec::Command {
                id,
                title,
                enabled,
                checked,
                ..
            } => {
                assert_eq!(*checked, None, "{id} is no toggle");
                Some((*id, title.as_str(), *enabled))
            }
            ItemSpec::Separator => None,
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        items,
        [
            Some(("region.normalize", "Normalize\u{2026}", false)),
            Some(("region.fade_in_to_cursor", "Fade In to Cursor", false)),
            Some(("region.fade_out_from_cursor", "Fade Out from Cursor", false)),
            Some(("region.remove_fades", "Remove Fades", false)),
            Some(("region.crossfade", "Crossfade", false)),
            Some(("region.remove_crossfade", "Remove Crossfade", false)),
            None,
            Some(("region.open_external", "Open in External Editor", false)),
            Some(("region.reload_external", "Reload External Edit", false)),
            None,
            Some(("editors.audio_editor", "Audio Editor", true)),
        ]
    );
    // With no document the menu is there, all off.
    let none = menu_model(None, &keymap);
    assert!(menu_of(&none, "Audio").iter().all(|i| match i {
        ItemSpec::Command { enabled, .. } => !enabled,
        _ => true,
    }));
}

#[test]
fn the_editors_menu_lists_the_four_nudges_with_their_keys() {
    let keymap = Keymap::default();
    let nudges = [
        ("editors.nudge_earlier", "Nudge Earlier", "⌥←"),
        ("editors.nudge_later", "Nudge Later", "⌥→"),
        ("editors.nudge_up", "Nudge Up", "⌥↑"),
        ("editors.nudge_down", "Nudge Down", "⌥↓"),
    ];
    let f = Arc::new(vizdaw_app::testing::roll_fake());
    let mut doc = DocumentModel::new(f).unwrap();
    let enabled = |doc: Option<&DocumentModel>| -> Vec<bool> {
        let m = menu_model(doc, &keymap);
        nudges
            .iter()
            .map(|(_, title, _)| item(&m, "Editors", title).3)
            .collect()
    };
    assert_eq!(enabled(None), [false; 4], "no document");
    assert_eq!(enabled(Some(&doc)), [false; 4], "no selected events");
    doc.set_selection(vizdaw_ffi::selection::SelectionRow {
        time_range: None,
        lanes: vec![vizdaw_ffi::edit::LaneRef { seq: 3, lane: 31 }],
        events: vec![1],
    });
    let m = menu_model(Some(&doc), &keymap);
    for (id, title, key) in nudges {
        let (got, _, keys, on) = item(&m, "Editors", title);
        assert_eq!((got, keys, on), (id, Some(key), true), "{id}");
        assert_eq!(registry::find(id).unwrap().shortcut, Some(key), "{id}");
    }
    doc.begin_text_editing("field");
    assert_eq!(enabled(Some(&doc)), [false; 4], "a field types");
    doc.end_text_editing("field");
    doc.update_layout(|l| {
        l.views.main = vizdaw_app::editor::MainView::Mix;
        l.views.mix.bottom.shown = false;
    });
    assert_eq!(enabled(Some(&doc)), [false; 4], "the Mix view hides them");

    let all = menus::bindings(&keymap);
    let bare = KeyBindingContextPredicate::parse(UNMODIFIED_KEYS).unwrap();
    for (id, _, key) in nudges {
        let bound: Vec<_> = all
            .iter()
            .filter(|b| b.action().partial_eq(&menus::RunCommand::new(id)))
            .collect();
        assert_eq!(bound.len(), 1, "{id}");
        assert_eq!(bound[0].predicate().as_deref(), Some(&bare), "{id}");
        let os = if cfg!(target_os = "macos") {
            gpui::OperatingSystem::Mac
        } else {
            gpui::OperatingSystem::Linux
        };
        let stroke = keystroke(&Chord::parse(key).unwrap()).unwrap();
        let want = gpui::Keystroke::parse_with_os(&stroke, os).unwrap();
        assert_eq!(bound[0].keystrokes()[0].inner(), &want, "{id}");
    }
}

#[test]
fn track_items_take_their_titles_and_keys_from_the_registry() {
    let keymap = Keymap::default();
    let doc = demo_doc();
    let m = menu_model(Some(&doc), &keymap);
    for id in [
        "track.new_audio",
        "track.new_instrument",
        "track.new_midi",
        "track.duplicate",
        "track.delete",
        "track.rename",
        "track.bounce_in_place",
    ] {
        let spec = registry::find(id).unwrap();
        let (got, _, keys, _) = item(&m, "Track", spec.title);
        assert_eq!(got, id);
        let want = spec.shortcut.map(|s| Chord::parse(s).unwrap().text());
        assert_eq!(keys.map(String::from), want, "{id}");
    }
    let shortcut = registry::find("track.new_audio").unwrap().shortcut.unwrap();
    let chord = Chord::parse(shortcut).unwrap();
    let bound: Vec<gpui::Keystroke> = window_bindings(&keymap)
        .iter()
        .filter(|b| {
            b.action()
                .partial_eq(&menus::RunCommand::new("track.new_audio"))
        })
        .flat_map(|b| b.keystrokes().iter().map(|k| k.inner().clone()))
        .collect();
    let os = if cfg!(target_os = "macos") {
        gpui::OperatingSystem::Mac
    } else {
        gpui::OperatingSystem::Linux
    };
    let want = gpui::Keystroke::parse_with_os(&keystroke(&chord).unwrap(), os).unwrap();
    assert_eq!(bound, vec![want]);
}

#[test]
fn undo_shows_its_label_and_disables_without_one() {
    let keymap = Keymap::default();
    let fake = Arc::new(demo_fake());
    let mut doc = DocumentModel::new(fake.clone()).unwrap();
    let m = menu_model(Some(&doc), &keymap);
    let (_, _, keys, enabled) = item(&m, "Edit", "Undo");
    assert!(!enabled);
    assert_eq!(keys, Some("⌘Z"));
    assert!(!item(&m, "Edit", "Redo").3);
    // With no document: the registry's titles, disabled.
    let none = menu_model(None, &keymap);
    assert!(!item(&none, "Edit", "Undo").3);

    let mut next = fake.snap();
    next.undo_label = Some("New Track".into());
    fake.bump(next);
    commands::run("track.new_audio", &[], &mut doc).unwrap();
    let m = menu_model(Some(&doc), &keymap);
    let (id, _, _, enabled) = item(&m, "Edit", "Undo New Track");
    assert_eq!(id, "edit.undo");
    assert!(enabled);
}

#[test]
fn track_items_need_a_selected_track() {
    let keymap = Keymap::default();
    let mut doc = demo_doc();
    let m = menu_model(Some(&doc), &keymap);
    assert!(item(&m, "Track", "New Audio Track").3);
    let on_a_track = [
        "Duplicate Track",
        "Delete Track",
        "Rename Track",
        "Bounce in Place",
    ];
    for t in on_a_track {
        assert!(!item(&m, "Track", t).3, "{t}");
    }
    doc.select_track(30, false);
    let m = menu_model(Some(&doc), &keymap);
    for t in on_a_track {
        assert!(item(&m, "Track", t).3, "{t}");
    }
    // No document: nothing in Track runs.
    let none = menu_model(None, &keymap);
    assert!(!item(&none, "Track", "New Audio Track").3);
}

/// Track › Make Mine (`S/AppCommands.swift:273-274`): after a separator,
/// enabled only while the selection's first track is Co-Producer's.
#[test]
fn the_track_menu_ends_with_make_mine() {
    let keymap = Keymap::default();
    let mut doc = demo_doc();
    let m = menu_model(Some(&doc), &keymap);
    let track = m.menus.iter().find(|s| s.title == "Track").unwrap();
    let titles: Vec<Option<&str>> = track
        .items
        .iter()
        .map(|i| match i {
            ItemSpec::Command { title, .. } | ItemSpec::Submenu { title, .. } => {
                Some(title.as_str())
            }
            _ => None,
        })
        .collect();
    let mut want = vec![
        Some("New Audio Track"),
        Some("New Instrument Track"),
        Some("New MIDI Track"),
        None,
        Some("Duplicate Track"),
        Some("Delete Track"),
        Some("Rename Track"),
        Some("Bounce in Place"),
        None,
        Some("Select Previous Track"),
        Some("Select Next Track"),
        None,
        Some("Automation"),
        None,
        Some("Make Mine"),
    ];
    if core_control::track_flags::OFFERED {
        let hiding = ["Hide Track", "Show All Hidden Tracks", "Lock Track"];
        want.splice(9..9, hiding.map(Some).into_iter().chain([None]));
    }
    assert_eq!(titles, want);
    doc.select_track(31, false);
    let m = menu_model(Some(&doc), &keymap);
    assert_eq!(item(&m, "Track", "Make Mine").0, "track.make_mine");
    assert!(!item(&m, "Track", "Make Mine").3, "Chords is unmarked");
    let fake = demo_fake();
    fake.set_co_producer(3, 31, true);
    let mut marked = DocumentModel::new(Arc::new(fake)).unwrap();
    marked.select_track(31, false);
    let m = menu_model(Some(&marked), &keymap);
    assert!(item(&m, "Track", "Make Mine").3, "Chords is marked");
}

#[test]
fn single_keys_are_off_in_text_fields() {
    let want = KeyBindingContextPredicate::parse(UNMODIFIED_KEYS).unwrap();
    let all = window_bindings(&Keymap::default());
    let mut checked = 0;
    for b in &all {
        // A text field's own editing keys act only inside it, the List
        // table's only inside the table, the roll's only in its canvas.
        if b.action().name().starts_with("text_input::") {
            continue;
        }
        if b.action().name().starts_with("list_editor::") {
            let table =
                KeyBindingContextPredicate::parse(vizdaw_gpui::list_editor::CONTEXT).unwrap();
            assert_eq!(b.predicate().as_deref(), Some(&table));
            continue;
        }
        // The Piano Roll's Delete keys act only inside its canvas.
        if b.action().name().starts_with("piano_roll::") {
            let roll = KeyBindingContextPredicate::parse(vizdaw_gpui::piano_roll::CONTEXT).unwrap();
            assert_eq!(b.predicate().as_deref(), Some(&roll));
            continue;
        }
        // The arrangement's Delete keys act only inside its canvas.
        if b.action().name().starts_with("arrangement::") {
            let canvas =
                KeyBindingContextPredicate::parse(vizdaw_gpui::arrangement::CONTEXT).unwrap();
            assert_eq!(b.predicate().as_deref(), Some(&canvas));
            continue;
        }
        // The Manual window's up and down (its results) act only in it,
        // its search field included.
        if matches!(
            b.action().name(),
            "vizdaw::ManualNextResult" | "vizdaw::ManualPreviousResult"
        ) {
            let manual =
                KeyBindingContextPredicate::parse(vizdaw_gpui::manual_window::MANUAL_CONTEXT)
                    .unwrap();
            assert_eq!(b.predicate().as_deref(), Some(&manual));
            continue;
        }
        // The Select and Modify panel's Return (Apply) acts only in it.
        if b.action().name().starts_with("modify_panel::") {
            let panel = KeyBindingContextPredicate::parse(menus::MODIFY_PANEL_CONTEXT).unwrap();
            assert_eq!(b.predicate().as_deref(), Some(&panel));
            continue;
        }
        if b.keystrokes().iter().any(|k| k.modifiers().modified()) {
            continue;
        }
        // Step entry's keys act only while it is on, the Step Editor's only
        // while it has the keyboard, and never in a text field; Delete over
        // the roll and the List too.
        if b.action().name() == "vizdaw::StepKey" && b.predicate().as_deref() != Some(&want) {
            let step = [
                menus::STEP_KEYS.to_owned(),
                menus::STEP_NUMBER_KEYS.to_owned(),
                menus::STEP_EDITOR_KEYS.to_owned(),
                format!(
                    "StepEntry > {} && !TextInput",
                    vizdaw_gpui::piano_roll::CONTEXT
                ),
                format!(
                    "StepEntry > {} && !TextInput",
                    vizdaw_gpui::list_editor::CONTEXT
                ),
                format!(
                    "StepEntry > {} && !TextInput",
                    vizdaw_gpui::arrangement::CONTEXT
                ),
            ]
            .map(|c| KeyBindingContextPredicate::parse(&c).unwrap());
            let p = b.predicate();
            assert!(step.iter().any(|c| p.as_deref() == Some(c)), "{p:?}");
            continue;
        }
        // Up and Down step the track only in the Arrange window.
        let keys = b.keystrokes();
        if keys.len() == 1 && matches!(keys[0].key(), "up" | "down") {
            let arrange = KeyBindingContextPredicate::parse(menus::ARRANGE_KEYS).unwrap();
            assert_eq!(b.predicate().as_deref(), Some(&arrange));
            continue;
        }
        checked += 1;
        assert_eq!(
            b.predicate().as_deref(),
            Some(&want),
            "{} has context {:?}",
            b.action().name(),
            b.predicate()
        );
    }
    // Space and S at least.
    assert!(checked >= 2);
    // Every document command's chords are bound.
    for id in commands::DOCUMENT_COMMANDS {
        // Cut, Copy, Paste and Select All are bound with the text fields'
        // own actions, so a field takes them first.
        let window = KeyBindingContextPredicate::parse(menus::WINDOW_CONTEXT).unwrap();
        let action = menus::action_for(id);
        let n = all
            .iter()
            .filter(|b| b.action().partial_eq(action.as_ref()))
            .filter(|b| {
                matches!(action.name(), n if n.contains("RunCommand"))
                    || b.predicate().as_deref() == Some(&window)
            })
            .count();
        assert_eq!(n, Keymap::default().chords(id).len(), "{id}");
    }
}

#[test]
fn keystroke_spells_modifiers_for_gpui() {
    let chord = Chord::parse("⌥⌘A").unwrap();
    let want = if cfg!(target_os = "macos") {
        "cmd-alt-a"
    } else {
        "ctrl-alt-a"
    };
    assert_eq!(keystroke(&chord).as_deref(), Some(want));
    assert_eq!(
        keystroke(&Chord::parse("Space").unwrap()).as_deref(),
        Some("space")
    );
    assert_eq!(
        keystroke(&Chord::parse("⇧⌘Z").unwrap()).as_deref(),
        Some(if cfg!(target_os = "macos") {
            "cmd-shift-z"
        } else {
            "ctrl-shift-z"
        })
    );
    assert_eq!(
        keystroke(&Chord::parse("F5").unwrap()).as_deref(),
        Some("f5")
    );
}

#[test]
fn the_transport_menu_lists_every_transport_command() {
    let keymap = Keymap::default();
    let doc = demo_doc();
    let m = menu_model(Some(&doc), &keymap);
    let transport = m.menus.iter().find(|s| s.title == "Transport").unwrap();
    let ids: Vec<&str> = transport
        .items
        .iter()
        .filter_map(|i| match i {
            ItemSpec::Command { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    // Every transport command with a menu item, in registry order.
    let want: Vec<&str> = registry::COMMANDS
        .iter()
        .filter(|c| c.id.starts_with("transport.") && c.menu_item)
        .map(|c| c.id)
        .collect();
    assert_eq!(ids, want);
    for c in registry::COMMANDS
        .iter()
        .filter(|c| c.id.starts_with("transport.") && c.menu_item)
    {
        let (id, _, keys, enabled) = item(&m, "Transport", c.title);
        assert_eq!(id, c.id);
        let want = c.shortcut.map(|s| Chord::parse(s).unwrap().text());
        assert_eq!(keys.map(String::from), want, "{id}");
        assert_eq!(enabled, commands::enabled(id, &doc), "{id}");
    }
    // Stopped, with a sequence: these run.
    for t in [
        "Play / Stop",
        "Rewind",
        "Fast Forward",
        "Return to Start",
        "Loop",
        "Go to Position Field",
        "Go to Edit-In Field",
        "Overdub",
        "Punch",
        "Go to Punch Fields",
        "Record",
        "Click",
        "Arm Previous Track",
        "Arm Next Track",
    ] {
        assert!(item(&m, "Transport", t).3, "{t}");
    }
    // Nothing is playing: Stop does not run; scrubbing is not here yet.
    assert!(!item(&m, "Transport", "Stop").3);
    assert!(!item(&m, "Transport", "Scrub").3);
    // Every transport command's keys are bound, but the held keys (the
    // bar's shuttle handles them) and the keypad twins (GPUI cannot tell
    // the keypad from the main keys).
    let all = menus::bindings(&keymap);
    for &id in commands::TRANSPORT_COMMANDS {
        if matches!(
            id,
            "transport.rewind"
                | "transport.fast_forward"
                | "transport.play_stop"
                | "transport.stop"
        ) {
            continue;
        }
        let n = all
            .iter()
            .filter(|b| b.action().partial_eq(&menus::RunCommand::new(id)))
            .count();
        // ⇧`digit` is bound twice: as named and as the platforms deliver
        // it (the shifted character, `alt-@`).
        let shifted_digits = keymap
            .chords(id)
            .iter()
            .filter(|c| c.mods & core_control::bindings::SHIFT != 0 && c.number_row())
            .count();
        assert_eq!(n, keymap.chords(id).len() + shifted_digits, "{id}");
    }
}

/// `item`'s check mark.
fn checked(m: &MenuModel, menu: &str, title: &str) -> Option<bool> {
    menu_of(m, menu)
        .iter()
        .find_map(|i| match i {
            ItemSpec::Command {
                title: t, checked, ..
            } if t == title => Some(*checked),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no item {title} in {menu}"))
}

#[test]
fn the_view_menu_checks_the_main_view_and_the_shown_panes() {
    let keymap = Keymap::default();
    let mut doc = demo_doc();
    let m = menu_model(Some(&doc), &keymap);
    // Off macOS ⌘1 and ⌘2 own Ctrl+1 and Ctrl+2: the views show no key.
    let mac = cfg!(target_os = "macos");
    assert_eq!(item(&m, "View", "Arrange View").2, mac.then_some("⌃1"));
    assert_eq!(item(&m, "View", "Mix View").2, mac.then_some("⌃2"));
    assert_eq!(item(&m, "View", "Left Pane").2, Some("⌃⌘←"));
    assert_eq!(item(&m, "View", "Right Pane").2, Some("⌃⌘→"));
    assert_eq!(checked(&m, "View", "Arrange View"), Some(true));
    assert_eq!(checked(&m, "View", "Mix View"), Some(false));
    assert_eq!(checked(&m, "View", "Left Pane"), Some(true));
    assert_eq!(checked(&m, "View", "Bottom Pane"), Some(true));
    assert_eq!(checked(&m, "View", "Right Pane"), Some(false));
    for title in [
        "Arrange View",
        "Mix View",
        "Left Pane",
        "Bottom Pane",
        "Right Pane",
    ] {
        assert!(item(&m, "View", title).3, "{title}");
    }
    commands::run("ui.view_mix", &[], &mut doc).unwrap();
    let m = menu_model(Some(&doc), &keymap);
    assert_eq!(checked(&m, "View", "Arrange View"), Some(false));
    assert_eq!(checked(&m, "View", "Mix View"), Some(true));
    // The mix view's own panes: all hidden at first.
    assert_eq!(checked(&m, "View", "Left Pane"), Some(false));
    assert_eq!(checked(&m, "View", "Bottom Pane"), Some(false));
    // The Mixer window: enabled with a document, with its key.
    let (id, _, keys, enabled) = item(&m, "Window", "Mixer");
    assert_eq!((id, keys, enabled), ("window.mixer", Some("⌥⌘M"), true));
    let none = menu_model(None, &keymap);
    assert!(!item(&none, "Window", "Mixer").3);
    assert!(!item(&none, "View", "Mix View").3);
}

/// The main views' ⌃ keys and the editors' ⌘ keys never land on one
/// keystroke: off macOS, where both are Ctrl, the ⌘ key keeps it.
#[test]
fn main_view_keys_do_not_collide_with_the_editor_keys() {
    let keymap = Keymap::default();
    let all = window_bindings(&keymap);
    let strokes = |id: &str| -> Vec<String> {
        all.iter()
            .filter(|b| {
                b.action()
                    .partial_eq(&menus::RunCommand::new(id.to_owned()))
            })
            .flat_map(|b| b.keystrokes().iter().map(|k| format!("{:?}", k.inner())))
            .collect()
    };
    let roll = strokes("editors.piano_roll");
    let arrange = strokes("ui.view_arrange");
    assert_eq!(roll.len(), 1, "{roll:?}");
    assert!(
        arrange.iter().all(|k| !roll.contains(k)),
        "{arrange:?} {roll:?}"
    );
    if cfg!(target_os = "macos") {
        assert_eq!(arrange.len(), 1, "{arrange:?}");
        assert_eq!(strokes("ui.view_mix").len(), 1);
    }
    // No keystroke runs two of the routed commands in one context.
    let routed: Vec<&gpui::KeyBinding> = all
        .iter()
        .filter(|b| b.action().as_any().is::<menus::RunCommand>())
        .collect();
    for (n, a) in routed.iter().enumerate() {
        for b in &routed[..n] {
            let same_keys = format!("{:?}", a.keystrokes()) == format!("{:?}", b.keystrokes());
            let same_context = format!("{:?}", a.predicate()) == format!("{:?}", b.predicate());
            assert!(
                !(same_keys && same_context) || a.action().partial_eq(b.action()),
                "{:?} runs two commands",
                a.keystrokes()
            );
        }
    }
    for id in commands::VIEW_COMMANDS
        .iter()
        .chain(commands::MIXER_COMMANDS)
    {
        let bound = strokes(id).len();
        let chords = keymap.chords(id).len();
        assert!(bound <= chords, "{id}");
        if cfg!(target_os = "macos") {
            assert_eq!(bound, chords, "{id}");
        }
    }
}

/// Off macOS (`mac` false; run on every platform) ⌃1 and ⌃2 belong to ⌘1
/// and ⌘2: the View menu shows no key for the main views, and the
/// channel's ⌃1 runs what the keyboard's Ctrl+1 runs. On macOS nothing
/// changes.
#[test]
fn off_macos_the_command_keys_own_the_control_keys() {
    let keymap = Keymap::default();
    let c = |s: &str| Chord::parse(s).unwrap();
    assert_eq!(menus::owner(&c("⌃1"), &keymap, false), Some(c("⌘1")));
    assert_eq!(menus::owner(&c("⌃2"), &keymap, false), Some(c("⌘2")));
    assert_eq!(menus::owner(&c("⌃1"), &keymap, true), None);
    // A ⌘ chord, or a ⌃ chord no ⌘ chord shares, is its own.
    assert_eq!(menus::owner(&c("⌘1"), &keymap, false), None);
    assert_eq!(menus::owner(&c("⌃⌘←"), &keymap, false), None);
    assert_eq!(menus::owner(&c("⌃9"), &keymap, false), None);
    assert_eq!(menus::key_text("ui.view_arrange", &keymap, false), None);
    assert_eq!(menus::key_text("ui.view_mix", &keymap, false), None);
    assert_eq!(
        menus::key_text("ui.view_arrange", &keymap, true).as_deref(),
        Some("⌃1")
    );
    assert_eq!(
        menus::key_text("editors.piano_roll", &keymap, false).as_deref(),
        Some("⌘1")
    );
    // ⌘3 is Ctrl+3 off macOS; no ⌃3 chord exists, so nothing yields.
    assert_eq!(menus::owner(&c("⌃3"), &keymap, false), Some(c("⌘3")));
    assert_eq!(
        menus::key_text("editors.strip_chart", &keymap, false).as_deref(),
        Some("⌘3")
    );
    // ⌘4 is Ctrl+4 off macOS; no ⌃4 chord exists, so nothing yields.
    assert_eq!(menus::owner(&c("⌃4"), &keymap, false), Some(c("⌘4")));
    assert_eq!(
        menus::key_text("editors.drum_grid", &keymap, false).as_deref(),
        Some("⌘4")
    );
    // ⌘5 is Ctrl+5 off macOS; no ⌃5 chord exists, so nothing yields.
    assert_eq!(menus::owner(&c("⌃5"), &keymap, false), Some(c("⌘5")));
    assert_eq!(
        menus::key_text("editors.audio_editor", &keymap, false).as_deref(),
        Some("⌘5")
    );
    assert_eq!(
        menus::key_text("ui.toggle_left", &keymap, false).as_deref(),
        Some("⌃⌘←")
    );
    // This platform's menu follows its rule.
    let m = menu_model(Some(&demo_doc()), &keymap);
    let mac = cfg!(target_os = "macos");
    assert_eq!(
        item(&m, "View", "Arrange View").2,
        menus::key_text("ui.view_arrange", &keymap, mac).as_deref()
    );
}

/// A document over the groups' mixer: Kick (2), Snare (3), Bass (4), Bus 1
/// (5); VCA 1 (9) holds Snare; Kick and Snare are in Drums (7) and
/// selected.
fn groups_doc() -> DocumentModel {
    use vizdaw_app::testing::{group_row, groups_fake, vca_row};
    let f = groups_fake(
        vec![vca_row(9, "VCA 1", &[3], 0.0)],
        vec![group_row(7, "Drums", &[2, 3])],
    );
    let mut d = DocumentModel::new(Arc::new(f)).expect("a document");
    assert!(d.ensure_mixer());
    d.set_selected_strips([2, 3].into());
    d
}

/// The items of menu `title`, or of the submenu of that name.
fn menu_of<'a>(m: &'a MenuModel, title: &str) -> &'a [ItemSpec] {
    let sub = |items: &'a [ItemSpec]| {
        items.iter().find_map(|i| match i {
            ItemSpec::Submenu {
                title: t, items, ..
            } if t == title => Some(items.as_slice()),
            _ => None,
        })
    };
    m.menus
        .iter()
        .find(|s| s.title == title)
        .map(|s| s.items.as_slice())
        .or_else(|| m.menus.iter().find_map(|s| sub(&s.items)))
        .unwrap_or_else(|| panic!("no menu {title}"))
}

/// Track › Automation (owner, 2027-01-01: it was a menu of its own).
#[test]
fn the_automation_submenu_sets_the_selected_strips_and_suspends() {
    let keymap = Keymap::default();
    let mut doc = demo_doc();
    let m = menu_model(Some(&doc), &keymap);
    assert!(titles(&m).iter().all(|t| *t != "Automation"));
    let submenu = |m: &MenuModel| {
        menu_of(m, "Track")
            .iter()
            .find_map(|i| match i {
                ItemSpec::Submenu {
                    title,
                    enabled,
                    items,
                } if title == "Automation" => Some((*enabled, items.clone())),
                _ => None,
            })
            .expect("Track \u{203a} Automation")
    };
    let (opens, items) = submenu(&m);
    assert!(opens, "Suspend needs no selection");
    assert_eq!(items[0], ItemSpec::Heading("Selected Strips".into()));
    let modes: Vec<(&str, &str, bool)> = items[1..7]
        .iter()
        .map(|i| match i {
            ItemSpec::Command {
                id, title, enabled, ..
            } => (*id, title.as_str(), *enabled),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        modes,
        [
            ("automation.mode.off", "Off", false),
            ("automation.mode.read", "Read", false),
            ("automation.mode.touch", "Touch", false),
            ("automation.mode.latch", "Latch", false),
            ("automation.mode.write", "Write", false),
            ("automation.mode.trim", "Trim", false),
        ],
        "off without a strip selection"
    );
    assert_eq!(items[7], ItemSpec::Separator);
    let ItemSpec::Command {
        id,
        title,
        enabled,
        checked,
        ..
    } = &items[8]
    else {
        panic!("{:?}", items[8])
    };
    assert_eq!(
        (*id, title.as_str(), *enabled, *checked),
        (
            "automation.suspend",
            "Suspend Automation",
            true,
            Some(automation_suspended_now())
        )
    );
    assert_eq!(items.len(), 9);
    // Thin Automation is in the Modify menu alone.
    let thin = menu_of(&m, "Thin Automation");
    let rows: Vec<(&str, &str)> = thin
        .iter()
        .map(|i| match i {
            ItemSpec::Command { id, title, .. } => (*id, title.as_str()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("automation.thin_low", "Low"),
            ("automation.thin_medium", "Medium"),
            ("automation.thin_high", "High"),
        ]
    );
    let thins = |items: &[ItemSpec]| {
        let thin = |i: &&ItemSpec| matches!(i, ItemSpec::Submenu { title, .. } if title == "Thin Automation");
        items.iter().filter(thin).count()
    };
    assert_eq!(thins(menu_of(&m, "Modify")), 1);
    assert_eq!(thins(menu_of(&m, "Track")) + thins(&items), 0);
    doc.set_selected_strips([0].into());
    let m = menu_model(Some(&doc), &keymap);
    let (_, items) = submenu(&m);
    assert!(
        items[1..7]
            .iter()
            .all(|i| matches!(i, ItemSpec::Command { enabled: true, .. }))
    );
    // With no song nothing in it runs, so it does not open.
    let (opens, items) = submenu(&menu_model(None, &keymap));
    assert!(!opens);
    assert!(
        items
            .iter()
            .all(|i| !matches!(i, ItemSpec::Command { enabled: true, .. }))
    );
}

/// As the platform's menu bar gets it: the heading off, the check mark of
/// Suspend, and with no song the submenu off.
#[test]
fn the_automation_submenu_reaches_the_platform_menus() {
    use gpui::MenuItem;
    let keymap = Keymap::default();
    let submenu = |model: &MenuModel| {
        let track = menus::menus(model)
            .into_iter()
            .find(|m| m.name == "Track")
            .unwrap();
        track
            .items
            .into_iter()
            .find_map(|i| match i {
                MenuItem::Submenu(m) if m.name == "Automation" => Some(m),
                _ => None,
            })
            .expect("Track \u{203a} Automation")
    };
    let mut model = menu_model(Some(&demo_doc()), &keymap);
    let track = model.menus.iter_mut().find(|m| m.title == "Track").unwrap();
    for i in &mut track.items {
        let ItemSpec::Submenu { items, .. } = i else {
            continue;
        };
        for i in items {
            if let ItemSpec::Command { checked, .. } = i {
                *checked = checked.map(|_| true);
            }
        }
    }
    let shown = submenu(&model);
    assert!(!shown.disabled);
    let MenuItem::Action { name, disabled, .. } = &shown.items[0] else {
        panic!("no heading")
    };
    assert_eq!((name.as_ref(), *disabled), ("Selected Strips", true));
    let Some(MenuItem::Action {
        name,
        checked,
        disabled,
        action,
        ..
    }) = shown.items.last()
    else {
        panic!("no Suspend Automation")
    };
    assert_eq!(
        (name.as_ref(), *checked, *disabled),
        ("Suspend Automation", true, false)
    );
    assert!(action.partial_eq(&menus::RunCommand::new("automation.suspend")));
    assert!(submenu(&menu_model(None, &keymap)).disabled);
}

fn automation_suspended_now() -> bool {
    vizdaw_ffi::automation::automation_suspended()
}

/// Mixer channel menu slice, design point 3: no Mixer menu on any
/// platform, with or without a document; its items live in the channel
/// name menu, the mixer bar and the keys.
#[test]
fn there_is_no_mixer_menu() {
    let keymap = Keymap::default();
    let doc = groups_doc();
    for front in [None, Some(&doc)] {
        let m = menu_model(front, &keymap);
        assert!(
            m.menus.iter().all(|m| m.title != "Mixer"),
            "{:?}",
            titles(&m)
        );
    }
}

// ---------------------------------------------------------------------
// The File menu (slice 7b Task 3; Swift `AppCommands`'s File groups)

/// One File menu row: a command's (id, title, keys, enabled), a
/// submenu's title and enabled with its rows, or a separator.
#[derive(Debug, PartialEq)]
enum Row {
    Item(&'static str, String, Option<String>, bool),
    Sub(String, bool, Vec<Row>),
    Sep,
}

fn rows(items: &[ItemSpec]) -> Vec<Row> {
    items
        .iter()
        .map(|i| match i {
            ItemSpec::Command {
                id,
                title,
                keys,
                enabled,
                checked,
            } => {
                assert_eq!(*checked, None, "{id} is not a toggle");
                Row::Item(id, title.clone(), keys.clone(), *enabled)
            }
            ItemSpec::Submenu {
                title,
                enabled,
                items,
            } => Row::Sub(title.clone(), *enabled, rows(items)),
            ItemSpec::Separator => Row::Sep,
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

fn file_rows(front: Option<&DocumentModel>) -> Vec<Row> {
    let m = menu_model(front, &Keymap::default());
    rows(menu_of(&m, "File"))
}

/// The keys `id` shows: the registry's shortcut.
fn keys(id: &str) -> Option<String> {
    registry::find(id)
        .and_then(|c| c.shortcut)
        .map(|s| Chord::parse(s).unwrap().text())
}

/// The File menu Swift shows, with `on(id)` saying which items are
/// enabled and `export` whether the Export submenu opens.
fn swift_file_menu(on: impl Fn(&str) -> bool, export: bool) -> Vec<Row> {
    let item = |id: &'static str, title: &str, shows_keys: bool| {
        Row::Item(
            id,
            title.to_owned(),
            if shows_keys { keys(id) } else { None },
            on(id),
        )
    };
    vec![
        item("file.new", "New", true),
        item("file.open", "Open\u{2026}", true),
        item("file.open_copy", "Open Co-Producer Copy\u{2026}", true),
        item("media.import", "Import Audio\u{2026}", true),
        item("file.import_midi", "Import MIDI File\u{2026}", false),
        Row::Sub(
            "Import Project".into(),
            true,
            vec![
                item("file.import_dawproject", "DAWproject\u{2026}", false),
                item("file.import_aaf", "AAF\u{2026}", false),
            ],
        ),
        item("file.import_stems", "Import Stems Folder\u{2026}", false),
        item("file.create_demo", "Create Demo Project", false),
        item(
            "file.create_demo_audio",
            "Create Demo Project with Audio",
            false,
        ),
        Row::Sep,
        item("file.close", "Close", true),
        item("file.save", "Save", true),
        item("file.save_as", "Save As\u{2026}", true),
        Row::Sep,
        item("file.project_settings", "Project Settings\u{2026}", false),
        item("file.bounce", "Bounce\u{2026}", false),
        Row::Sub(
            "Export".into(),
            export,
            vec![
                item("file.export_dawproject", "DAWproject\u{2026}", false),
                item("file.export_aaf", "AAF\u{2026}", false),
                item("file.export_midi", "MIDI File\u{2026}", false),
                item("file.export_midi_clip", "MIDI Clip File\u{2026}", false),
                item("file.export_for_daw", "For Another DAW\u{2026}", false),
            ],
        ),
        item(
            "file.interchange_report",
            "Last Import or Export Report\u{2026}",
            false,
        ),
        item("media.relink", "Relink Media\u{2026}", true),
    ]
}

#[test]
fn the_file_menu_has_import_stems() {
    let title = "Import Stems Folder\u{2026}".to_owned();
    let stems = Row::Item("file.import_stems", title, None, true);
    let doc = doc_of(&Arc::new(vizdaw_app::testing::demo_fake()));
    for front in [None, Some(&doc)] {
        let rows = file_rows(front);
        let at = rows.iter().position(|r| *r == stems).expect("the item");
        let before = &rows[at - 1];
        assert!(
            matches!(before, Row::Sub(title, ..) if title == "Import Project"),
            "{before:?}"
        );
    }
    let action = vizdaw_gpui::AppFileCommand {
        id: "file.import_stems".into(),
    };
    assert!(menus::action_for("file.import_stems").partial_eq(&action));
}

/// Always on, with or without a document.
const ALWAYS: [&str; 8] = [
    "file.new",
    "file.open",
    "file.import_dawproject",
    "file.import_aaf",
    "file.import_stems",
    "file.create_demo",
    "file.create_demo_audio",
    "file.close",
];

/// On with a document whatever its state.
const WITH_DOC: [&str; 11] = [
    "media.import",
    "file.import_midi",
    "file.save",
    "file.save_as",
    "file.project_settings",
    "file.bounce",
    "file.export_dawproject",
    "file.export_aaf",
    "file.export_midi",
    "file.export_midi_clip",
    "file.export_for_daw",
];

fn media(id: u64, offline: Option<vizdaw_ffi::OfflineReasonRow>) -> vizdaw_ffi::MediaRow {
    vizdaw_ffi::MediaRow {
        id,
        name: format!("m{id}.wav"),
        path: format!("Audio/m{id}.caf"),
        channels: 2,
        frames: 48_000,
        sample_rate: 48_000,
        origin: vizdaw_ffi::MediaOriginRow::Imported,
        original_name: None,
        offline,
        uses: 1,
        used_percent: 100.0,
        peak: None,
    }
}

#[test]
fn the_file_menu_has_swifts_items_titles_keys_and_submenus_with_no_document() {
    assert_eq!(
        file_rows(None),
        swift_file_menu(|id| ALWAYS.contains(&id), false)
    );
    // Slice 1's own titles and ID are gone.
    let m = menu_model(None, &Keymap::default());
    for r in rows(menu_of(&m, "File")) {
        if let Row::Item(id, title, ..) = r {
            assert_ne!(id, "file.new_demo");
            assert!(title != "New Demo Project" && title != "Close Window");
            assert!(registry::find(id).is_some(), "{id} is a registry ID");
        }
    }
    // Swift's keys: ⌘N, ⌘O, ⇧⌘I, ⌘W, ⌘S, ⇧⌘S.
    assert_eq!(keys("media.import").as_deref(), Some("⇧⌘I"));
    assert_eq!(keys("file.close").as_deref(), Some("⌘W"));
}

#[test]
fn the_file_menu_with_a_document_and_each_state_enables_as_swift_does() {
    use vizdaw_ffi::OfflineReasonRow as Off;
    use vizdaw_ffi::session::CopiesSizeRow;
    let base = |id: &str| ALWAYS.contains(&id) || WITH_DOC.contains(&id);
    // An untitled document.
    let d = demo_doc();
    assert_eq!(file_rows(Some(&d)), swift_file_menu(base, true));

    // Copies, untitled: Open Co-Producer Copy… stays off; saved: on.
    let copies = CopiesSizeRow {
        count: 2,
        bytes: 10,
    };
    let f = Arc::new(demo_fake());
    f.set_copies_size(copies.clone());
    assert_eq!(file_rows(Some(&doc_of(&f))), swift_file_menu(base, true));
    let f = Arc::new(demo_fake());
    f.set_path(Some("/m/Song.vizdaw"));
    f.set_copies_size(copies);
    assert_eq!(
        file_rows(Some(&doc_of(&f))),
        swift_file_menu(|id| base(id) || id == "file.open_copy", true)
    );
    // Saved, no copies.
    let f = Arc::new(demo_fake());
    f.set_path(Some("/m/Song.vizdaw"));
    assert_eq!(file_rows(Some(&doc_of(&f))), swift_file_menu(base, true));

    // A report the UI kept.
    let f = Arc::new(demo_fake());
    let mut d = doc_of(&f);
    f.script_job(
        vizdaw_app::testing::JobScript::done().report(vizdaw_ffi::ReportRow {
            summary: "Exported".into(),
            items: vec![],
        }),
    );
    let args = vec![(
        "path".to_owned(),
        core_control::registry::ArgValue::Text("/m/a.mid".into()),
    )];
    let Ok(vizdaw_app::interchange_commands::InterchangeRequest::Job(job)) =
        vizdaw_app::interchange_commands::request("file.export_midi", &args, &d)
    else {
        panic!("an export job")
    };
    d.start_job(job.kind(), job.refusal_title(), |s| job.start(s));
    d.poll_jobs();
    assert_eq!(
        file_rows(Some(&d)),
        swift_file_menu(|id| base(id) || id == "file.interchange_report", true)
    );

    // Relinkable media; another format is not; a held merge holds it.
    let f = Arc::new(demo_fake());
    f.set_media(vec![media(1, Some(Off::Format))]);
    assert_eq!(file_rows(Some(&doc_of(&f))), swift_file_menu(base, true));
    let f = Arc::new(demo_fake());
    f.set_media(vec![media(1, None), media(2, Some(Off::Missing))]);
    let mut d = doc_of(&f);
    assert_eq!(
        file_rows(Some(&d)),
        swift_file_menu(|id| base(id) || id == "media.relink", true)
    );
    d.set_merge_held(true);
    assert_eq!(file_rows(Some(&d)), swift_file_menu(base, true));
}

fn doc_of(f: &Arc<vizdaw_app::testing::FakeSession>) -> DocumentModel {
    DocumentModel::new(f.clone()).unwrap()
}

#[test]
fn file_items_dispatch_their_actions() {
    use vizdaw_gpui::menus::action_for;
    let is = |id: &str, a: &dyn gpui::Action| action_for(id).partial_eq(a);
    assert!(is("file.new", &vizdaw_gpui::NewDocument));
    assert!(is("file.open", &vizdaw_gpui::OpenDocument));
    assert!(is("file.create_demo", &vizdaw_gpui::NewDemo));
    assert!(is("file.close", &vizdaw_gpui::CloseWindow));
    assert!(is("file.save", &vizdaw_gpui::Save));
    assert!(is("file.save_as", &vizdaw_gpui::SaveAs));
    for id in menus::APP_FILE_COMMANDS {
        assert!(
            is(id, &vizdaw_gpui::AppFileCommand { id: (*id).into() }),
            "{id}"
        );
    }
    for id in [
        "file.open_copy",
        "media.import",
        "file.import_midi",
        "file.project_settings",
        "file.bounce",
        "file.export_dawproject",
        "file.export_aaf",
        "file.export_midi",
        "file.export_midi_clip",
        "file.export_for_daw",
        "file.interchange_report",
        "media.relink",
    ] {
        assert!(is(id, &vizdaw_gpui::FileCommand { id: id.into() }), "{id}");
    }
}

#[test]
fn import_audio_is_bound_to_its_registry_key() {
    let keymap = Keymap::default();
    let chord = Chord::parse("⇧⌘I").unwrap();
    let os = if cfg!(target_os = "macos") {
        gpui::OperatingSystem::Mac
    } else {
        gpui::OperatingSystem::Linux
    };
    let want = gpui::Keystroke::parse_with_os(&keystroke(&chord).unwrap(), os).unwrap();
    let context = KeyBindingContextPredicate::parse(menus::WINDOW_CONTEXT).unwrap();
    let bound: Vec<_> = window_bindings(&keymap)
        .into_iter()
        .filter(|b| {
            b.action().partial_eq(&vizdaw_gpui::FileCommand {
                id: "media.import".into(),
            })
        })
        .collect();
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].keystrokes()[0].inner(), &want);
    assert_eq!(bound[0].predicate().as_deref(), Some(&context));
}

/// What the File items do: New asks for the format first (a sheet on the
/// front window, a dialog window with none), the imports show their
/// panel and run, the demos and Import Project need no document, and the
/// items whose sheets come later do nothing.
mod file_flows {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;

    use core_control::ControlError;
    use core_control::server::Call;
    use futures::channel::oneshot;
    use gpui::{AnyWindowHandle, App, Modifiers, TestAppContext, VisualTestContext, WindowHandle};
    use serde_json::Value;
    use vizdaw_app::DocumentStore;
    use vizdaw_app::panels::PanelSpec;
    use vizdaw_app::testing::{FakeCore, FakeSession, JobRequest, demo_fake};
    use vizdaw_ffi::{BitDepthRow, JobKindRow, ProjectFormatRow};
    use vizdaw_gpui::control::{self, CallSource};
    use vizdaw_gpui::file_panels::{Chosen, PanelBackend, PanelPlace, set_backend};
    use vizdaw_gpui::sheet_host::SheetDialog;
    use vizdaw_gpui::{AppFileCommand, AppState, DocumentWindow, FileCommand, NewDocument};

    /// Panels a test answers itself.
    #[derive(Default)]
    struct FakePanels {
        shown: RefCell<Vec<(&'static str, oneshot::Sender<Chosen>)>>,
    }

    impl PanelBackend for FakePanels {
        fn show(
            &self,
            spec: &PanelSpec,
            _: &PanelPlace,
            _: Option<AnyWindowHandle>,
            done: oneshot::Sender<Chosen>,
            _: &mut App,
        ) {
            self.shown.borrow_mut().push((spec.row, done));
        }
    }

    impl FakePanels {
        fn rows(&self) -> Vec<&'static str> {
            self.shown.borrow().iter().map(|(r, _)| *r).collect()
        }

        fn answer(&self, paths: &[&str]) {
            let (_, done) = self.shown.borrow_mut().remove(0);
            done.send(Ok(Some(paths.iter().map(PathBuf::from).collect())))
                .unwrap();
        }
    }

    struct Setup {
        core: Arc<FakeCore>,
        fake: Arc<FakeSession>,
        window: WindowHandle<DocumentWindow>,
        panels: Rc<FakePanels>,
        cx: VisualTestContext,
    }

    fn setup(cx: &mut TestAppContext) -> Setup {
        let core = Arc::new(FakeCore::new());
        let fake = Arc::new(demo_fake());
        core.hand_out("new_demo", fake.clone());
        let store = DocumentStore::with_core(core.clone());
        let panels = Rc::new(FakePanels::default());
        let backend: Rc<dyn PanelBackend> = panels.clone();
        let window = cx.update(|cx| {
            vizdaw_gpui::install(store, cx);
            set_backend(backend, cx);
            vizdaw_gpui::new_demo(cx).expect("the demo's window")
        });
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        Setup {
            core,
            fake,
            window,
            panels,
            cx: vcx,
        }
    }

    fn sheet_label(s: &mut Setup) -> Option<String> {
        s.window.read_with(&s.cx, |v, _| v.sheet_label()).unwrap()
    }

    fn node(s: &mut Setup, role: &str, label: &str) -> Option<Value> {
        let tree = s
            .window
            .read_with(&s.cx, |v, _| v.registry().borrow().tree())
            .unwrap();
        tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["role"] == role && n["label"] == label)
            .cloned()
    }

    fn click(s: &mut Setup, role: &str, label: &str) {
        let id = node(s, role, label).unwrap_or_else(|| panic!("no {role} {label}"))["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let at = s
            .window
            .read_with(&s.cx, |v, _| {
                v.registry().borrow().resolve(&id).unwrap().bounds.center()
            })
            .unwrap();
        s.cx.simulate_click(at, Modifiers::none());
        s.cx.run_until_parked();
    }

    fn made(s: &Setup) -> Vec<String> {
        s.core.made().into_iter().map(|(c, _)| c).collect()
    }

    fn new_project_calls(s: &Setup) -> Vec<String> {
        s.core
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("new_project("))
            .collect()
    }

    fn default_format(s: &mut Setup) -> (ProjectFormatRow, ProjectFormatRow) {
        s.cx.update(|_, cx| {
            let a = AppState::global(cx);
            let a = a.read(cx);
            (a.store.default_format(), a.prefs.default_format())
        })
    }

    fn windows(s: &mut Setup) -> usize {
        s.cx.update(|_, cx| AppState::global(cx).read(cx).windows().len())
    }

    #[gpui::test]
    fn new_asks_for_the_format_on_the_front_window_and_remembers_it(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        assert_eq!(sheet_label(&mut s).as_deref(), Some("New Project"));
        assert!(new_project_calls(&s).is_empty(), "asked before made");
        assert!(node(&mut s, "text", "New Project").is_some());
        assert!(
            node(
                &mut s,
                "text",
                "Every audio file of the project is stored in this format."
            )
            .is_some()
        );
        // It starts at the default format, 48 kHz / 24-bit.
        let rate = node(&mut s, "menu", "Sample rate").unwrap();
        assert_eq!(rate["value"], "48 kHz");
        assert_eq!(
            node(&mut s, "menu", "Bit depth").unwrap()["value"],
            "24-bit"
        );
        assert_eq!(node(&mut s, "button", "Create").unwrap()["enabled"], true);
        assert!(node(&mut s, "button", "Cancel").is_some());
        // Its items, the chosen one selected.
        click(&mut s, "menu", "Sample rate");
        for r in vizdaw_ffi::project_rates() {
            let title = vizdaw_app::formats::rate_title(r);
            let n = node(&mut s, "menuitem", &title).unwrap_or_else(|| panic!("{title}"));
            assert_eq!(n["selected"] == true, r == 48_000, "{title}");
        }
        click(&mut s, "menuitem", "44.1 kHz");
        assert!(node(&mut s, "menuitem", "88.2 kHz").is_none(), "it closes");
        assert_eq!(
            node(&mut s, "menu", "Sample rate").unwrap()["value"],
            "44.1 kHz"
        );
        click(&mut s, "menu", "Bit depth");
        for t in ["16-bit", "24-bit", "32-bit float"] {
            assert!(node(&mut s, "menuitem", t).is_some(), "{t}");
        }
        click(&mut s, "menuitem", "32-bit float");
        let before = windows(&mut s);
        // Return is Create.
        s.cx.simulate_keystrokes("enter");
        s.cx.run_until_parked();
        assert_eq!(sheet_label(&mut s), None);
        assert_eq!(new_project_calls(&s), ["new_project(44100,Float32)"]);
        assert_eq!(windows(&mut s), before + 1, "the project's window");
        let chosen = ProjectFormatRow {
            sample_rate: 44_100,
            depth: BitDepthRow::Float32,
        };
        assert_eq!(default_format(&mut s), (chosen, chosen));
        // The next New starts at it.
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        let front = s.cx.update(|_, cx| cx.active_window()).unwrap();
        let front = front.downcast::<DocumentWindow>().unwrap();
        let labels = front
            .read_with(&s.cx, |v, _| {
                let r = v.registry().borrow();
                let rate = r
                    .elements()
                    .iter()
                    .find(|e| e.role == "menu" && e.label == "Sample rate")
                    .and_then(|e| e.value.clone());
                (v.sheet_label(), rate)
            })
            .unwrap();
        assert_eq!(
            labels,
            (Some("New Project".into()), Some("44.1 kHz".into()))
        );
    }

    #[gpui::test]
    fn cancel_makes_nothing_and_a_second_new_waits_for_the_first(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        // The sheet keeps the window's focus; ⌘N reaches the app anyway.
        s.cx.simulate_keystrokes("secondary-n");
        s.cx.run_until_parked();
        assert!(dialogs(&mut s.cx).is_empty(), "no second panel");
        assert_eq!(windows(&mut s), 1);
        s.cx.simulate_keystrokes("escape");
        s.cx.run_until_parked();
        assert_eq!(sheet_label(&mut s), None);
        assert!(new_project_calls(&s).is_empty());
        assert_eq!(windows(&mut s), 1);
        // Answered: New asks again.
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        assert_eq!(sheet_label(&mut s).as_deref(), Some("New Project"));
        click(&mut s, "button", "Create");
        assert_eq!(new_project_calls(&s), ["new_project(48000,Int24)"]);
    }

    fn menus_on(s: &mut Setup) -> bool {
        fn on(i: &vizdaw_gpui::menus::ItemSpec) -> bool {
            use vizdaw_gpui::menus::ItemSpec;
            match i {
                ItemSpec::Command { enabled, .. } => *enabled,
                ItemSpec::Submenu { enabled, items, .. } => *enabled || items.iter().any(on),
                _ => false,
            }
        }
        s.cx.update(|_, cx| {
            vizdaw_gpui::menus::shown(cx)
                .unwrap()
                .menus
                .iter()
                .any(|m| m.items.iter().any(on))
        })
    }

    /// Swift's format alert was app-modal: while the New Project format
    /// panel is up (as a sheet or as its dialog window) every menu item
    /// is off.
    #[gpui::test]
    fn the_menus_are_off_while_the_format_panel_is_up(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        assert!(menus_on(&mut s));
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        assert_eq!(sheet_label(&mut s).as_deref(), Some("New Project"));
        assert!(!menus_on(&mut s), "the sheet");
        s.cx.simulate_keystrokes("escape");
        s.cx.run_until_parked();
        assert!(menus_on(&mut s));
        // The dialog window (the front window shows a sheet).
        s.window
            .update(&mut s.cx, |v, window, cx| {
                let ask = vizdaw_gpui::sheet_host::Ask::alert(gpui::PromptLevel::Info, "Busy", "");
                let (sheet, _) = vizdaw_gpui::sheet_host::AskSheet::new(ask);
                assert!(v.show_sheet(Box::new(sheet), window, cx).is_ok());
            })
            .unwrap();
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        let shown = dialogs(&mut s.cx);
        assert_eq!(shown.len(), 1);
        assert!(!menus_on(&mut s), "the dialog window");
        let mut dcx = VisualTestContext::from_window(shown[0].into(), &s.cx);
        dcx.simulate_keystrokes("escape");
        dcx.run_until_parked();
        assert!(menus_on(&mut s));
    }

    /// With no window open nothing draws: the panel's coming and going
    /// sets the menus itself.
    #[gpui::test]
    fn with_no_window_the_menus_are_off_while_the_format_dialog_is_up(cx: &mut TestAppContext) {
        let s = setup(cx);
        let window = s.window;
        drop(s);
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        let on = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                vizdaw_gpui::menus::shown(cx)
                    .unwrap()
                    .menus
                    .iter()
                    .flat_map(|m| &m.items)
                    .any(|i| {
                        matches!(
                            i,
                            vizdaw_gpui::menus::ItemSpec::Command { enabled: true, .. }
                        )
                    })
            })
        };
        assert!(on(cx));
        cx.update(vizdaw_gpui::file_menu::new_project);
        cx.run_until_parked();
        let shown = dialogs(cx);
        assert_eq!(shown.len(), 1);
        assert!(!on(cx));
        let mut dcx = VisualTestContext::from_window(shown[0].into(), cx);
        dcx.simulate_keystrokes("escape");
        dcx.run_until_parked();
        assert!(on(cx));
    }

    fn dialogs(cx: &mut TestAppContext) -> Vec<WindowHandle<SheetDialog>> {
        cx.update(|cx| {
            cx.windows()
                .into_iter()
                .filter_map(|w| w.downcast::<SheetDialog>())
                .collect()
        })
    }

    #[gpui::test]
    fn with_no_window_open_the_format_panel_is_a_dialog_window(cx: &mut TestAppContext) {
        let s = setup(cx);
        let core = s.core.clone();
        let window = s.window;
        drop(s);
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| AppState::global(cx).read(cx).windows().len()),
            0
        );
        // What File › New's global handler runs with no window open.
        cx.update(vizdaw_gpui::file_menu::new_project);
        cx.run_until_parked();
        let shown = dialogs(cx);
        assert_eq!(shown.len(), 1, "the dialog window");
        let label = shown[0].read_with(cx, |d, _| d.label()).unwrap();
        assert_eq!(label.as_deref(), Some("New Project"));
        let has_rate = shown[0]
            .read_with(cx, |d, _| {
                d.registry()
                    .borrow()
                    .elements()
                    .iter()
                    .any(|e| e.role == "menu" && e.label == "Sample rate")
            })
            .unwrap();
        assert!(has_rate);
        assert!(core.calls().iter().all(|c| !c.starts_with("new_project")));
        let mut dcx = VisualTestContext::from_window(shown[0].into(), cx);
        dcx.simulate_keystrokes("enter");
        dcx.run_until_parked();
        assert!(dialogs(cx).is_empty(), "it closed");
        assert!(
            core.calls()
                .contains(&"new_project(48000,Int24)".to_owned())
        );
        assert_eq!(
            cx.update(|cx| AppState::global(cx).read(cx).windows().len()),
            1
        );
    }

    #[gpui::test]
    fn closing_the_dialog_window_cancels(cx: &mut TestAppContext) {
        let s = setup(cx);
        let core = s.core.clone();
        let window = s.window;
        drop(s);
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        // What File › New's global handler runs with no window open.
        cx.update(vizdaw_gpui::file_menu::new_project);
        cx.run_until_parked();
        let shown = dialogs(cx);
        let mut dcx = VisualTestContext::from_window(shown[0].into(), cx);
        // The window's close button: Cancel.
        assert!(dcx.simulate_close());
        dcx.run_until_parked();
        assert!(core.calls().iter().all(|c| !c.starts_with("new_project")));
        assert!(!cx.update(|cx| vizdaw_gpui::file_menu::format_panel_up(cx)));
        shown[0]
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        // Answered: New asks again; Esc is Cancel too.
        cx.update(vizdaw_gpui::file_menu::new_project);
        cx.run_until_parked();
        let shown = dialogs(cx);
        assert_eq!(shown.len(), 1);
        let mut dcx = VisualTestContext::from_window(shown[0].into(), cx);
        dcx.simulate_keystrokes("escape");
        dcx.run_until_parked();
        assert!(dialogs(cx).is_empty());
        assert!(core.calls().iter().all(|c| !c.starts_with("new_project")));
        assert!(!cx.update(|cx| vizdaw_gpui::file_menu::format_panel_up(cx)));
    }

    #[gpui::test]
    fn a_front_window_showing_a_sheet_gets_the_dialog_window(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        click(&mut s, "button", "Cancel");
        // Another sheet is up on the front window.
        s.window
            .update(&mut s.cx, |v, window, cx| {
                let ask = vizdaw_gpui::sheet_host::Ask::alert(gpui::PromptLevel::Info, "Busy", "");
                let (sheet, _) = vizdaw_gpui::sheet_host::AskSheet::new(ask);
                assert!(v.show_sheet(Box::new(sheet), window, cx).is_ok());
            })
            .unwrap();
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        assert_eq!(sheet_label(&mut s).as_deref(), Some("Busy"));
        let shown = dialogs(&mut s.cx);
        assert_eq!(shown.len(), 1);
    }

    struct NoCalls;

    impl CallSource for NoCalls {
        fn next_call(&self) -> Option<Call> {
            None
        }
        fn reply(&self, _: u64, _: Result<Value, ControlError>) -> bool {
            true
        }
    }

    #[gpui::test]
    fn under_the_control_channel_new_asks_nothing_and_uses_the_default(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        s.cx.update(|_, cx| control::pump(&NoCalls, cx));
        s.cx.dispatch_action(NewDocument);
        s.cx.run_until_parked();
        assert_eq!(sheet_label(&mut s), None);
        assert!(dialogs(&mut s.cx).is_empty());
        assert_eq!(new_project_calls(&s), ["new_project(48000,Int24)"]);
    }

    #[gpui::test]
    fn import_audio_shows_its_panel_and_imports_the_chosen_files(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        s.cx.simulate_keystrokes("secondary-shift-i");
        s.cx.run_until_parked();
        assert_eq!(s.panels.rows(), ["7"]);
        s.panels.answer(&["/m/a.wav", "/m/b.wav"]);
        s.cx.run_until_parked();
        let started = s.fake.jobs_started();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].kind, JobKindRow::Import);
        let JobRequest::Import { paths, .. } = &started[0].request else {
            panic!("an import: {:?}", started[0].request)
        };
        assert_eq!(paths, &["/m/a.wav".to_owned(), "/m/b.wav".to_owned()]);
    }

    #[gpui::test]
    fn import_midi_shows_its_panel_and_reads_the_file(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        s.cx.dispatch_action(FileCommand {
            id: "file.import_midi".into(),
        });
        s.cx.run_until_parked();
        assert_eq!(s.panels.rows(), ["3"]);
        s.panels.answer(&["/m/Song.mid"]);
        s.cx.run_until_parked();
        // Swift `beginImport`: the file is read (here it cannot be: the
        // alert "Import Failed"); the sheet is slice 7c's.
        assert_eq!(s.fake.reads("midi_file_info"), 1);
        let prompt = s.cx.pending_prompt().map(|p| p.0);
        assert_eq!(prompt.as_deref(), Some("Import Failed"));
    }

    #[gpui::test]
    fn import_project_opens_the_chosen_file_as_a_new_project(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        for (id, row, path, read) in [
            (
                "file.import_dawproject",
                "11",
                "/m/Song.dawproject",
                "dawproject_info(/m/Song.dawproject)",
            ),
            (
                "file.import_aaf",
                "14",
                "/m/Song.aaf",
                "aaf_info(/m/Song.aaf)",
            ),
        ] {
            s.cx.dispatch_action(AppFileCommand { id: id.into() });
            s.cx.run_until_parked();
            assert_eq!(s.panels.rows(), [row], "{id}");
            s.panels.answer(&[path]);
            s.cx.run_until_parked();
            assert!(s.core.calls().contains(&read.to_owned()), "{id}");
            // The file cannot be read here: its alert.
            if s.cx.has_pending_prompt() {
                s.cx.simulate_prompt_answer("OK");
                s.cx.run_until_parked();
            }
        }
    }

    #[gpui::test]
    fn the_demos_need_no_document(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        s.cx.dispatch_action(vizdaw_gpui::NewDemo);
        s.cx.run_until_parked();
        s.cx.dispatch_action(AppFileCommand {
            id: "file.create_demo_audio".into(),
        });
        s.cx.run_until_parked();
        assert_eq!(made(&s), ["new_demo", "new_demo", "new_demo_audio"]);
        assert_eq!(windows(&mut s), 3);
    }

    #[gpui::test]
    fn the_items_whose_sheets_come_later_do_nothing_yet(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        for id in vizdaw_gpui::file_menu::LATER {
            s.cx.dispatch_action(FileCommand { id: (*id).into() });
            s.cx.run_until_parked();
        }
        assert!(s.panels.rows().is_empty());
        assert_eq!(sheet_label(&mut s), None);
        assert!(!s.cx.has_pending_prompt());
        assert!(s.fake.jobs_started().is_empty());
    }

    #[gpui::test]
    fn the_in_window_menu_bar_opens_import_projects_items(cx: &mut TestAppContext) {
        let mut s = setup(cx);
        s.window
            .update(&mut s.cx, |v, _, cx| v.set_menu_bar_shown(true, cx))
            .unwrap();
        s.cx.run_until_parked();
        click(&mut s, "menu", "File");
        assert_eq!(
            node(&mut s, "menuitem", "Create Demo Project").unwrap()["enabled"],
            true
        );
        assert_eq!(
            node(&mut s, "menuitem", "Relink Media\u{2026}").unwrap()["enabled"],
            false
        );
        click(&mut s, "menuitem", "Import Project");
        click(&mut s, "menuitem", "DAWproject\u{2026}");
        assert_eq!(s.panels.rows(), ["11"]);
    }
}

/// The Transport menu checks Overdub and Punch as the layout says and
/// Click as the transport read says (Swift `commandToggle`).
#[test]
fn the_transport_menu_checks_overdub_punch_and_click() {
    use vizdaw_ffi::ClickRow;
    use vizdaw_ffi::session::click::ClickModeRow;
    let keymap = Keymap::default();
    let f = Arc::new(demo_fake());
    let mut doc = DocumentModel::new(f.clone()).expect("a document");
    // A new layout overdubs (Swift's default), no punch, no click.
    let m = menu_model(Some(&doc), &keymap);
    assert_eq!(checked(&m, "Transport", "Overdub"), Some(true));
    assert_eq!(checked(&m, "Transport", "Punch"), Some(false));
    assert_eq!(checked(&m, "Transport", "Click"), Some(false));
    assert_eq!(checked(&m, "Transport", "Record"), None, "not a toggle");
    doc.update_layout(|l| {
        l.transport.overdub = false;
        l.transport.punch = true;
    });
    let m = menu_model(Some(&doc), &keymap);
    assert_eq!(checked(&m, "Transport", "Overdub"), Some(false));
    assert_eq!(checked(&m, "Transport", "Punch"), Some(true));
    assert_eq!(checked(&m, "Transport", "Click"), Some(false));
    f.set_transport(|t| {
        t.click = Some(ClickRow {
            on: true,
            level_db: -6.0,
            mode: ClickModeRow::PlayAndRecord,
        })
    });
    doc.poll_transport().unwrap();
    let m = menu_model(Some(&doc), &keymap);
    assert_eq!(checked(&m, "Transport", "Click"), Some(true));
    // No document: nothing checked.
    let none = menu_model(None, &keymap);
    assert_eq!(checked(&none, "Transport", "Overdub"), Some(false));
}

const STEP_TITLES: [&str; 12] = [
    "Step Entry",
    "Whole Note",
    "Half Note",
    "Quarter Note",
    "Eighth Note",
    "Sixteenth Note",
    "Thirty-Second Note",
    "Dotted",
    "Triplet",
    "Tie",
    "Rest",
    "Delete Last Step",
];

fn step_enabled(m: &MenuModel) -> Vec<bool> {
    STEP_TITLES
        .iter()
        .map(|t| item(m, "Step Entry", t).3)
        .collect()
}

/// The Step menu's titles and keys come from the registry; its checks
/// are step entry, the step value, dot and triplet (`step_is_on`).
#[test]
fn the_step_menu_takes_the_registry_and_checks_the_step_state() {
    let keymap = Keymap::default();
    let mut doc = demo_doc();
    doc.select(Some(1));
    let m = menu_model(Some(&doc), &keymap);
    for (t, id) in STEP_TITLES
        .iter()
        .zip(vizdaw_app::step_entry::STEP_COMMANDS)
    {
        let (got, _, keys, _) = item(&m, "Step Entry", t);
        assert_eq!(got, *id);
        let c = registry::find(id).unwrap();
        assert_eq!(c.title, *t);
        let want = c.shortcut.map(|s| Chord::parse(s).unwrap().text());
        assert_eq!(keys.map(String::from), want, "{id}");
    }
    let checks = |m: &MenuModel| -> Vec<Option<bool>> {
        STEP_TITLES
            .iter()
            .map(|t| checked(m, "Step Entry", t))
            .collect()
    };
    let (f, n) = (Some(false), None);
    assert_eq!(checks(&m), [f, f, f, f, f, f, f, f, f, n, n, n]);
    commands::perform_from_menu("step.entry", &mut doc).unwrap();
    assert!(doc.step_entry_on());
    let t = Some(true);
    let m = menu_model(Some(&doc), &keymap);
    // Step entry starts on quarter notes.
    assert_eq!(checks(&m), [t, f, f, t, f, f, f, f, f, n, n, n]);
    for id in ["step.half", "step.dot", "step.triplet"] {
        commands::perform_from_menu(id, &mut doc).unwrap();
    }
    let m = menu_model(Some(&doc), &keymap);
    assert_eq!(checks(&m), [t, f, t, f, f, f, f, t, t, n, n, n]);
}

/// Swift `StepEntry.swift:187-191`: nothing while a text field has the
/// keyboard; Step Entry when on, or with a track and stopped; the rest
/// when on and stopped.
#[test]
fn the_step_menu_enables_as_step_entry_runs() {
    let keymap = Keymap::default();
    let f = Arc::new(demo_fake());
    let mut doc = DocumentModel::new(f.clone()).expect("a document");
    let none = menu_model(None, &keymap);
    assert_eq!(step_enabled(&none), [false; 12], "no document");
    doc.select(None);
    let off = [
        true, false, false, false, false, false, false, false, false, false, false, false,
    ];
    assert_eq!(
        step_enabled(&menu_model(Some(&doc), &keymap)),
        [false; 12],
        "no track"
    );
    doc.select(Some(1));
    assert!(doc.step_lane().is_some());
    assert_eq!(step_enabled(&menu_model(Some(&doc), &keymap)), off, "off");
    f.set_playing(true);
    doc.poll_transport().unwrap();
    assert_eq!(
        step_enabled(&menu_model(Some(&doc), &keymap)),
        [false; 12],
        "off and playing"
    );
    f.set_playing(false);
    doc.poll_transport().unwrap();
    commands::perform_from_menu("step.entry", &mut doc).unwrap();
    assert_eq!(
        step_enabled(&menu_model(Some(&doc), &keymap)),
        [true; 12],
        "on and stopped"
    );
    f.set_playing(true);
    doc.poll_transport().unwrap();
    assert_eq!(
        step_enabled(&menu_model(Some(&doc), &keymap)),
        off,
        "on and playing: only Step Entry, to turn it off"
    );
    f.set_playing(false);
    doc.poll_transport().unwrap();
    doc.begin_text_editing("track-rename");
    assert_eq!(
        step_enabled(&menu_model(Some(&doc), &keymap)),
        [false; 12],
        "a text field has the keyboard"
    );
    doc.end_text_editing("track-rename");
    assert_eq!(step_enabled(&menu_model(Some(&doc), &keymap)), [true; 12]);
}

mod modify_menu {
    use std::sync::Arc;

    use core_control::bindings::{Chord, Keymap};
    use gpui::KeyBindingContextPredicate;
    use vizdaw_app::DocumentModel;
    use vizdaw_app::testing::demo_fake;
    use vizdaw_ffi::modify::{ModifyRow, ModifyTemplateRow, SelectModeRow};
    use vizdaw_gpui::menus::{self, ItemSpec, MenuModel, RunCommand, menu_model};

    use super::{checked, item, menu_of};

    fn up_template() -> ModifyTemplateRow {
        ModifyTemplateRow {
            name: "Up".into(),
            rule: None,
            mode: SelectModeRow::Select,
            modify: Some(ModifyRow::TransposeInterval { semitones: 12 }),
            to_copy: false,
        }
    }

    fn templates(m: &MenuModel) -> (bool, Vec<ItemSpec>) {
        menu_of(m, "Modify")
            .iter()
            .find_map(|i| match i {
                ItemSpec::Submenu {
                    title,
                    enabled,
                    items,
                } if title == "Templates" => Some((*enabled, items.clone())),
                _ => None,
            })
            .expect("a Templates submenu")
    }

    /// Swift `S/AppCommands.swift:228-254`: the five panel items, a
    /// divider, Modify Again, Templates, a divider, Exact Mode; the
    /// registry's keys, which off macOS leave ⌃⌘S and ⌃⌘V to Save and
    /// Paste (both are Ctrl+S and Ctrl+V there).
    #[test]
    fn the_modify_menu_lists_every_item_with_its_key() {
        let keymap = Keymap::default();
        let doc = DocumentModel::new(Arc::new(demo_fake())).unwrap();
        let m = menu_model(Some(&doc), &keymap);
        let shape: Vec<Option<&str>> = menu_of(&m, "Modify")
            .iter()
            .map(|i| match i {
                ItemSpec::Command { id, .. } => Some(*id),
                ItemSpec::Submenu { title, .. } => Some(title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            shape,
            [
                Some("modify.select_by_rule"),
                Some("modify.transpose"),
                Some("modify.quantize"),
                Some("modify.change"),
                Some("modify.move"),
                None,
                Some("modify.again"),
                Some("Templates"),
                None,
                Some("Thin Automation"),
                None,
                Some("modify.exact_mode"),
            ]
        );
        let mac = cfg!(target_os = "macos");
        let rows = [
            (
                "modify.select_by_rule",
                "Select by Rule\u{2026}",
                "⌃⌘S",
                false,
            ),
            ("modify.transpose", "Transpose\u{2026}", "⌃⌘T", true),
            ("modify.quantize", "Quantize\u{2026}", "⌃⌘U", true),
            ("modify.change", "Change Values\u{2026}", "⌃⌘M", true),
            ("modify.move", "Move\u{2026}", "⌃⌘V", false),
            ("modify.exact_mode", "Exact Mode", "⌃⌘E", true),
        ];
        for (id, title, key, off_mac) in rows {
            let (got, _, keys, enabled) = item(&m, "Modify", title);
            assert_eq!(got, id);
            assert!(enabled, "{title}");
            assert_eq!(menus::key_text(id, &keymap, true).as_deref(), Some(key));
            let linux = menus::key_text(id, &keymap, false);
            assert_eq!(linux.as_deref(), off_mac.then_some(key), "{id} off macOS");
            assert_eq!(keys, if mac { Some(key) } else { linux.as_deref() });
        }
        let (_, _, keys, _) = item(&m, "Modify", "Modify Again");
        assert_eq!(keys, Some("⌃⌘R"));
        assert_eq!(checked(&m, "Modify", "Exact Mode"), Some(false));
        // Off macOS ⌃⌘S runs Save, as Ctrl+S does on the keyboard.
        let c = |s: &str| Chord::parse(s).unwrap();
        assert_eq!(menus::owner(&c("⌃⌘S"), &keymap, false), Some(c("⌘S")));
        assert_eq!(menus::owner(&c("⌃⌘V"), &keymap, false), Some(c("⌘V")));
        assert_eq!(menus::owner(&c("⌃⌘T"), &keymap, false), None);
        assert_eq!(menus::owner(&c("⌃⌘S"), &keymap, true), None);
        // Each shown key is bound, in the window and in the panel.
        let all = menus::bindings(&keymap);
        for (id, ..) in rows {
            let contexts: Vec<String> = all
                .iter()
                .filter(|b| b.action().partial_eq(&RunCommand::new(id)))
                .map(|b| format!("{:?}", b.predicate()))
                .collect();
            let want = if menus::key_text(id, &keymap, mac).is_some() {
                2
            } else {
                0
            };
            assert_eq!(contexts.len(), want, "{id}: {contexts:?}");
        }
        // With no document every item is off.
        let none = menu_model(None, &keymap);
        for (_, title, ..) in rows {
            assert!(!item(&none, "Modify", title).3, "{title}");
        }
        assert!(!item(&none, "Modify", "Modify Again").3);
        assert!(!templates(&none).0);
    }

    #[test]
    fn modify_again_is_titled_by_the_last_modify() {
        let keymap = Keymap::default();
        let fake = Arc::new(demo_fake());
        let doc = DocumentModel::new(fake.clone()).unwrap();
        let m = menu_model(Some(&doc), &keymap);
        let (id, _, _, enabled) = item(&m, "Modify", "Modify Again");
        assert_eq!(id, "modify.again");
        assert!(!enabled, "nothing to repeat");

        fake.set_last_modify(Some(ModifyRow::TransposeInterval { semitones: 12 }));
        let doc = DocumentModel::new(fake.clone()).unwrap();
        let m = menu_model(Some(&doc), &keymap);
        let (id, _, keys, enabled) = item(&m, "Modify", "Modify Again: Transpose");
        assert_eq!(id, "modify.again");
        assert_eq!(keys, Some("⌃⌘R"));
        assert!(enabled);
    }

    #[test]
    fn the_templates_submenu_runs_a_template_by_name_and_is_disabled_when_empty() {
        let keymap = Keymap::default();
        let fake = Arc::new(demo_fake());
        let doc = DocumentModel::new(fake.clone()).unwrap();
        let (enabled, items) = templates(&menu_model(Some(&doc), &keymap));
        assert!(!enabled);
        assert!(items.is_empty());

        fake.set_templates(vec![up_template()]);
        let doc = DocumentModel::new(fake.clone()).unwrap();
        let m = menu_model(Some(&doc), &keymap);
        let (enabled, items) = templates(&m);
        assert!(enabled);
        assert_eq!(
            items,
            [ItemSpec::Template {
                name: "Up".into(),
                enabled: true,
            }]
        );
        // Its item runs the template by its name.
        let platform = menus::menus(&m);
        let modify = platform
            .iter()
            .find(|p| p.name.as_ref() == "Modify")
            .unwrap();
        let sub = modify
            .items
            .iter()
            .find_map(|i| match i {
                gpui::MenuItem::Submenu(s) if s.name.as_ref() == "Templates" => Some(s),
                _ => None,
            })
            .unwrap();
        match &sub.items[0] {
            gpui::MenuItem::Action { name, action, .. } => {
                assert_eq!(name.as_ref(), "Up");
                assert!(action.partial_eq(&menus::RunModifyTemplate { name: "Up".into() }));
            }
            _ => panic!("an action"),
        }
        // A file panel turns it off as every item.
        let (enabled, items) = templates(&menus::blocked_model(&m));
        assert!(!enabled);
        assert_eq!(
            items,
            [ItemSpec::Template {
                name: "Up".into(),
                enabled: false,
            }]
        );
    }

    /// While the panel is key its document's chords act on it (Swift's
    /// menus did); its bare keys stay off, so a field types them.
    #[test]
    fn the_panel_binds_the_documents_chords_but_no_bare_keys() {
        let all = menus::bindings(&Keymap::default());
        let panel = KeyBindingContextPredicate::parse(menus::MODIFY_PANEL_CONTEXT).unwrap();
        let in_panel: Vec<&gpui::KeyBinding> = all
            .iter()
            .filter(|b| b.predicate().as_deref() == Some(&panel))
            .collect();
        for b in &in_panel {
            let modified = b.keystrokes().iter().all(|k| k.modifiers().modified());
            assert!(
                modified || b.action().name() == "modify_panel::Apply",
                "{} {:?} is bare in the panel",
                b.action().name(),
                b.keystrokes()
            );
        }
        for id in ["edit.undo", "edit.redo", "modify.transpose"] {
            assert!(
                in_panel
                    .iter()
                    .any(|b| b.action().partial_eq(&RunCommand::new(id))),
                "{id}"
            );
        }
        assert!(in_panel.iter().any(|b| b.action().name() == "vizdaw::Save"));
        assert!(!in_panel.iter().any(|b| {
            b.action()
                .partial_eq(&RunCommand::new("transport.play_stop"))
        }));
    }
}

#[test]
fn the_window_menu_lists_the_pool_and_the_notes() {
    let keymap = Keymap::default();
    let doc = DocumentModel::new(Arc::new(vizdaw_app::testing::media_fake())).unwrap();
    let m = menu_model(Some(&doc), &keymap);
    let window = m.menus.iter().find(|s| s.title == "Window").unwrap();
    let titles: Vec<&str> = window
        .items
        .iter()
        .filter_map(|i| match i {
            ItemSpec::Command { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        ["Mixer", "Plugin Manager", "Media Pool", "Song Notes"]
    );
    assert_eq!(item(&m, "Window", "Media Pool").0, "window.media_pool");
    assert_eq!(item(&m, "Window", "Song Notes").0, "window.song_notes");
    assert!(item(&m, "Window", "Media Pool").3);
    assert!(item(&m, "Window", "Song Notes").3);
    // With no document both are off (the Plugin Manager needs none).
    let none = menu_model(None, &keymap);
    assert!(!item(&none, "Window", "Media Pool").3);
    assert!(!item(&none, "Window", "Song Notes").3);
    assert!(item(&none, "Window", "Plugin Manager").3);
    // Both are routed to the document commands.
    assert!(menus::routed("window.media_pool"));
    assert!(menus::routed("window.song_notes"));
}

#[test]
fn the_app_menu_starts_with_about_then_licences() {
    let keymap = Keymap::default();
    let m = menu_model(None, &keymap);
    let app = &m.menus[0];
    assert_eq!(app.title, "VizDAW");
    let shape: Vec<String> = app
        .items
        .iter()
        .map(|i| match i {
            ItemSpec::Command { title, .. } => title.clone(),
            ItemSpec::Separator => "-".into(),
            _ => "?".into(),
        })
        .collect();
    assert_eq!(shape.len(), 6, "{shape:?}");
    assert_eq!(shape[0], "About VizDAW");
    assert_eq!(shape[1], "Licences…");
    assert_eq!(shape[2], "-");
    assert_eq!(shape[3], "Settings…");
    assert_eq!(shape[4], "-");
    assert!(shape[5].starts_with("Quit"), "{shape:?}");
    let (id, _, keys, enabled) = item(&m, "VizDAW", "About VizDAW");
    assert_eq!(id, "app.about");
    assert!(enabled);
    assert_eq!(keys, None);
    // Enabled with no document.
    let (id, _, keys, enabled) = item(&m, "VizDAW", "Licences…");
    assert_eq!(id, "app.licences");
    assert!(enabled);
    assert_eq!(keys, None);
}

/// The MIDI menu's Sequence submenu: Make Reference from Selection and
/// Back, which waits for a parent.
#[test]
fn the_sequence_submenu_makes_a_reference_and_goes_back() {
    let keymap = Keymap::default();
    let doc = demo_doc();
    let m = menu_model(Some(&doc), &keymap);
    let (id, _, keys, _) = item(&m, "Sequence", "Make Reference from Selection");
    assert_eq!((id, keys), ("sequence.make_reference", Some("⌥⌘R")));
    let (id, _, keys, enabled) = item(&m, "Sequence", "Back to Parent Sequence");
    assert_eq!((id, keys), ("sequence.back", Some("⌘[")));
    assert!(!enabled, "an empty trail");
    assert!(menus::routed("sequence.back") && menus::routed("sequence.make_reference"));
}

/// The Help menu's rows: (id, title, keys, enabled), `None` a separator.
type HelpRow<'a> = Option<(&'a str, &'a str, Option<&'a str>, bool)>;

fn help_rows(m: &MenuModel) -> Vec<HelpRow<'_>> {
    menu_of(m, "Help")
        .iter()
        .map(|i| match i {
            ItemSpec::Command {
                id,
                title,
                keys,
                enabled,
                ..
            } => Some((*id, title.as_str(), keys.as_deref(), *enabled)),
            ItemSpec::Separator => None,
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

#[test]
fn the_help_menu_is_last_and_enabled_without_a_document() {
    let m = menu_model(None, &Keymap::default());
    assert_eq!(m.menus.last().unwrap().title, "Help");
    assert_eq!(
        help_rows(&m),
        [
            Some((
                "help.search",
                "Search\u{2026}",
                Some("\u{21e7}\u{2318}/"),
                true
            )),
            Some(("help.manual", "VizDAW Manual", None, true)),
            None,
            Some(("help.shortcuts", "Keyboard Shortcuts", None, true)),
            None,
            Some(("help.save_log", "Save Log File\u{2026}", None, true)),
        ]
    );
    // With a document too.
    let doc = demo_doc();
    let m = menu_model(Some(&doc), &Keymap::default());
    assert_eq!(m.menus.last().unwrap().title, "Help");
    assert!(help_rows(&m).iter().flatten().all(|r| r.3));
}

#[test]
fn the_help_menu_shows_the_users_keys() {
    let chord = Chord::parse("\u{2303}\u{2325}H").unwrap();
    assert_eq!(
        Keymap::default().holder(chord, core_control::registry::KeyContext::Global),
        None,
        "pick another free chord"
    );
    let json = r#"{"vizdaw_keys":1,"bindings":{"help.manual":["\u2303\u2325H"]}}"#;
    let (keymap, skipped) = Keymap::from_json(core_control::registry::COMMANDS, json).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    let m = menu_model(None, &keymap);
    let rows = help_rows(&m);
    assert_eq!(rows[1].unwrap().2, Some("\u{2303}\u{2325}H"));
}

#[test]
fn help_search_key_binds_as_delivered() {
    let keymap = Keymap::default();
    let os = if cfg!(target_os = "macos") {
        gpui::OperatingSystem::Mac
    } else {
        gpui::OperatingSystem::Linux
    };
    let primary = if cfg!(target_os = "macos") {
        "cmd-shift-/"
    } else {
        "ctrl-shift-/"
    };
    let delivered = primary.replace("shift-/", "?");
    let bound: Vec<_> = window_bindings(&keymap)
        .into_iter()
        .filter(|b| b.action().partial_eq(&menus::OpenHelpSearch))
        .collect();
    assert!(bound.iter().all(|b| b.predicate().is_none()));
    for want in [primary, delivered.as_str()] {
        let want = gpui::Keystroke::parse_with_os(want, os).unwrap();
        assert!(
            bound.iter().any(|b| b.keystrokes()[0].inner() == &want),
            "no binding for {want:?}"
        );
    }
    assert_eq!(bound.len(), 2);
    // The other two Help actions have no default key.
    assert!(
        !window_bindings(&keymap)
            .iter()
            .any(|b| b.action().partial_eq(&menus::OpenManual)
                || b.action().partial_eq(&menus::OpenShortcuts))
    );
}

#[test]
fn the_help_items_dispatch_their_actions() {
    let is = |id: &str, a: &dyn gpui::Action| menus::action_for(id).partial_eq(a);
    assert!(is("help.search", &menus::OpenHelpSearch));
    assert!(is("help.manual", &menus::OpenManual));
    assert!(is("help.shortcuts", &menus::OpenShortcuts));
    assert!(is("help.save_log", &menus::SaveLogFile));
}

/// Hiding and locking tracks are in the Track menu once the app offers
/// them; Lock Track then reads Unlock Track on locked tracks.
#[test]
fn the_track_menu_hides_and_locks_when_offered() {
    use core_control::track_flags::{IDS, OFFERED};
    let fake = demo_fake();
    let mut lanes = fake.lanes_of(3);
    lanes[1].locked = true;
    fake.set_lanes(3, lanes);
    let mut doc = DocumentModel::new(Arc::new(fake)).unwrap();
    for (lane, lock) in [(30, "Lock Track"), (31, "Unlock Track")] {
        doc.select_track(lane, false);
        let m = menu_model(Some(&doc), &Keymap::default());
        let track = menu_of(&m, "Track").iter();
        let rows: Vec<_> = track
            .filter_map(|i| match i {
                ItemSpec::Command {
                    id, title, enabled, ..
                } if IDS.contains(id) => Some((title.as_str(), *enabled)),
                _ => None,
            })
            .collect();
        let want = [
            ("Hide Track", true),
            ("Show All Hidden Tracks", false),
            (lock, true),
        ];
        assert_eq!(rows, if OFFERED { &want[..] } else { &[] });
    }
}

/// The menus are made in every frame: with hidden tracks and a selection,
/// a second time without a change goes through no hidden track, and reads
/// nothing.
#[test]
fn menus_made_again_look_through_no_hidden_track() {
    let fake = Arc::new(demo_fake());
    let mut lanes = fake.lanes_of(3);
    lanes[1].hidden = true;
    let (seen, hidden) = (lanes[0].id, lanes[1].id);
    fake.set_lanes(3, lanes);
    for (id, lane) in [(900, seen), (901, hidden)] {
        let note = vizdaw_ffi::EventKindRow::Note;
        fake.set_events(3, lane, vec![vizdaw_ffi::EventRow::blank(id, 0, note)]);
    }
    let mut doc = doc_of(&fake);
    let keymap = Keymap::default();
    doc.set_selection(vizdaw_ffi::SelectionRow {
        time_range: None,
        lanes: vec![vizdaw_ffi::LaneRef { seq: 3, lane: seen }],
        events: vec![900, 901],
    });
    let first = menu_model(Some(&doc), &keymap);
    assert!(item(&first, "Edit", "Copy").3);
    let (walks, reads) = (doc.hidden_walks(), fake.event_reads());
    assert!(walks.0 > 0, "the first looks");
    let again = menu_model(Some(&doc), &keymap);
    assert_eq!(item(&again, "Edit", "Copy"), item(&first, "Edit", "Copy"));
    assert_eq!((doc.hidden_walks(), fake.event_reads()), (walks, reads));
}

/// Beside a pattern the MIDI menu has the Step Editor under the Drum Grid
/// and a Pattern submenu after Drum, and the Editors menu both of the Step
/// Editor's commands; without one only where patterns are offered.
#[test]
fn the_midi_menu_has_the_step_editor_under_the_drum_grid() {
    use vizdaw_app::testing::{beat_row, demo_fake};
    let model = |with: bool| {
        let fake = demo_fake();
        if with {
            fake.set_events(3, 31, vec![beat_row(5, 0, 1)]);
        }
        let doc = DocumentModel::new(Arc::new(fake)).unwrap();
        menu_model(Some(&doc), &Keymap::default())
    };
    let names = |items: &[ItemSpec]| -> Vec<String> {
        items
            .iter()
            .filter_map(|i| match i {
                ItemSpec::Command { id, .. } => Some((*id).to_owned()),
                ItemSpec::Submenu { title, .. } => Some(title.clone()),
                _ => None,
            })
            .collect()
    };
    let menu = |m: &menus::MenuModel, title: &str| -> Vec<ItemSpec> {
        let found = m.menus.iter().find(|x| x.title == title).unwrap();
        found.items.clone()
    };
    let with = model(true);
    let midi = menu(&with, "MIDI");
    let shown = names(&midi);
    let after = |list: &[String], id: &str| {
        let at = list.iter().position(|x| x == id).expect(id);
        list[at + 1].clone()
    };
    assert_eq!(after(&shown, "editors.drum_grid"), "editors.step_editor");
    assert_eq!(after(&shown, "Drum"), "Pattern");
    let editors = names(&menu(&with, "Editors"));
    assert_eq!(after(&editors, "editors.drum_grid"), "editors.step_editor");
    assert_eq!(
        after(&editors, "editors.drum_grid_window"),
        "editors.step_editor_window"
    );
    // The submenu has every pattern command a menu can run.
    let pattern = midi.iter().find_map(|i| match i {
        ItemSpec::Submenu { title, items, .. } if title == "Pattern" => Some(names(items)),
        _ => None,
    });
    let mut pattern = pattern.unwrap();
    pattern.sort_unstable();
    let mut want: Vec<&str> = core_control::pattern::IDS
        .iter()
        .copied()
        .filter(|id| !core_control::pattern::needs_targets(id))
        // The sixteen steps are for pads and keys.
        .filter(|id| core_control::pattern::step_number(id).is_none())
        // The editor's own item opens it.
        .filter(|id| !["pattern.get", "pattern.select"].contains(id))
        .collect();
    want.sort_unstable();
    assert_eq!(pattern, want);

    let without = model(false);
    for title in ["MIDI", "Editors"] {
        let shown = names(&menu(&without, title));
        assert_eq!(
            shown
                .iter()
                .any(|x| x.contains("step_editor") || x == "Pattern"),
            core_control::pattern::OFFERED,
            "{title}: {shown:?}"
        );
    }
}
