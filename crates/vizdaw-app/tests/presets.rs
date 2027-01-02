//! The preset commands from their beginning to their end (own presets).

mod support;

use std::sync::Arc;

use core_control::ErrorCode;
use core_control::registry::ArgValue;
use support::mixer_fake;
use vizdaw_app::presets::{
    self, DELETE, IDS, LOAD, OwnAct, PresetDialog, PresetFace, PresetLine, PresetMenu, PresetsOf,
    RENAME, SAVE,
};
use vizdaw_app::{DocumentModel, commands};
use vizdaw_ffi::{CurrentPreset, OwnPresetRow, PluginPresetsRow, PresetFrom, VizError};

fn no(message: &str) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

fn args(rest: &[(&str, &str)]) -> Vec<(String, ArgValue)> {
    let text = |(n, v): &(&str, &str)| ((*n).to_owned(), ArgValue::Text((*v).to_owned()));
    let mut args = vec![("slot".to_owned(), ArgValue::Int(7))];
    args.extend(rest.iter().map(text));
    args
}

#[test]
fn a_command_begins_and_finishes() {
    let f = Arc::new(mixer_fake());
    let mut d = DocumentModel::new(f.clone()).unwrap();
    for (id, a, title) in [
        (LOAD, args(&[("preset", "Bass")]), "Load Preset"),
        (SAVE, args(&[("name", "Bass")]), "Save Preset"),
        (
            RENAME,
            args(&[("preset", "Bass"), ("name", "Low")]),
            "Rename Preset",
        ),
        (DELETE, args(&[("preset", "Bass")]), "Delete Preset"),
    ] {
        assert!(IDS.contains(&id));
        let work = presets::begin(id, &a, &d).unwrap();
        assert!(
            f.calls()
                .last()
                .unwrap()
                .starts_with(&format!("{id} slot=7"))
        );
        let ran = presets::finish(id, work.run(), &mut d).unwrap();
        assert_eq!(ran.status.as_deref(), Some(title));
        assert_eq!(f.calls().last().unwrap(), "preset_finish slot=7");
    }
}

/// "Load Preset" would hide what the core says about the edit.
#[test]
fn what_the_core_says_about_the_edit_stays() {
    let f = Arc::new(mixer_fake());
    let mut d = DocumentModel::new(f.clone()).unwrap();
    let note = "This preset is large: the oldest undo step was dropped.";
    let mut load = |notes: Vec<String>| {
        let mut s = f.snap();
        s.version += 1;
        s.edit_notes = notes;
        f.bump(s);
        let work = presets::load(&d, 7, "Bass", PresetFrom::Yours, None).unwrap();
        let ran = presets::finish(LOAD, work.run(), &mut d).unwrap();
        assert_eq!(ran.status.as_deref(), d.status());
        ran.status
    };
    assert_eq!(load(vec![note.into()]).as_deref(), Some(note));
    assert_eq!(load(vec![]).as_deref(), Some("Load Preset"));
}

#[test]
fn a_row_of_the_menu_goes_by_its_mark() {
    let f = Arc::new(mixer_fake());
    let d = DocumentModel::new(f.clone()).unwrap();
    let mark = || "ab".to_owned();
    let _ = presets::load(&d, 7, "Bass", PresetFrom::Yours, Some(mark())).unwrap();
    let _ = presets::save(&d, 7, "Bass", Some(mark())).unwrap();
    let _ = presets::rename(&d, 7, "Bass", "Low", mark()).unwrap();
    let _ = presets::delete(&d, 7, "Bass", mark()).unwrap();
    let calls = f.calls();
    let calls: Vec<&String> = calls.iter().filter(|c| c.starts_with("preset_")).collect();
    assert_eq!(calls.len(), 4);
    for (call, name) in calls.iter().zip(["load", "save", "rename", "delete"]) {
        assert!(call.starts_with(&format!("preset_{name} slot=7")), "{call}");
        assert!(call.contains("ab"), "{call}");
    }
}

#[test]
fn a_refusal_is_the_cores_sentence() {
    let f = Arc::new(mixer_fake());
    let mut d = DocumentModel::new(f.clone()).unwrap();
    let a = args(&[("name", "Bass")]);
    f.set_call_error(SAVE, Some(no("No.")));
    let e = presets::begin(SAVE, &a, &d).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (ErrorCode::Failed, "No."));
    f.set_call_error(SAVE, None);
    let work = presets::begin(SAVE, &a, &d).unwrap();
    f.set_call_error("preset_finish", Some(no("Taken.")));
    let e = presets::finish(SAVE, work.run(), &mut d).unwrap_err();
    assert_eq!(e.message, "Taken.");
    // In a drag nothing begins.
    let calls = f.calls().len();
    assert!(d.begin_gesture("Move", vec![]));
    let e = presets::begin(SAVE, &a, &d).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert!(!f.calls()[calls..].iter().any(|c| c.starts_with(SAVE)));
    assert!(commands::MIXER_COMMANDS.contains(&SAVE));
}

fn own(name: &str, mark: &str) -> OwnPresetRow {
    OwnPresetRow {
        name: name.into(),
        mark: mark.into(),
    }
}

/// A compressor with factory presets Vocal and Bass, and Bass and Lead of
/// the user's.
fn row() -> PluginPresetsRow {
    PluginPresetsRow {
        factory: vec!["Vocal".into(), "Bass".into()],
        yours: vec![own("Bass", "b1"), own("Lead", "1e")],
        offered: true,
        ..Default::default()
    }
}

fn holding(from: PresetFrom, name: &str) -> PluginPresetsRow {
    PluginPresetsRow {
        current: Some(CurrentPreset {
            from,
            name: name.into(),
        }),
        ..row()
    }
}

fn titles(m: &PresetMenu) -> Vec<&str> {
    m.lines.iter().map(PresetLine::title).collect()
}

/// The places of the ticked rows.
fn ticks(m: &PresetMenu) -> Vec<usize> {
    let ticked = |l: &PresetLine| matches!(l, PresetLine::Preset { ticked: true, .. });
    let lines = m.lines.iter().enumerate();
    lines.filter(|(_, l)| ticked(l)).map(|(i, _)| i).collect()
}

fn own_enabled(m: &PresetMenu) -> Vec<(OwnAct, bool, usize)> {
    let own = m.lines.iter().filter_map(|l| match l {
        PresetLine::Own {
            act,
            enabled,
            presets,
        } => Some((*act, *enabled, presets.len())),
        _ => None,
    });
    own.collect()
}

#[test]
fn the_menus_rows_are_in_order() {
    let m = PresetMenu::of(&row());
    assert_eq!(
        titles(&m),
        [
            "Factory",
            "Vocal",
            "Bass",
            "Yours",
            "Bass",
            "Lead",
            "",
            "Save Preset\u{2026}",
            "Rename",
            "Delete",
            "Show Presets Folder",
        ]
    );
    assert_eq!(m.lines[0], PresetLine::Heading("Factory"));
    assert_eq!(m.lines[6], PresetLine::Separator);
    let preset = |name: &str, from, mark: Option<&str>| PresetLine::Preset {
        name: name.into(),
        from,
        mark: mark.map(str::to_owned),
        ticked: false,
        enabled: true,
    };
    assert_eq!(m.lines[2], preset("Bass", PresetFrom::Factory, None));
    assert_eq!(m.lines[4], preset("Bass", PresetFrom::Yours, Some("b1")));
    assert_eq!(m.lines[7], PresetLine::Save { enabled: true });
    assert_eq!(
        own_enabled(&m),
        [(OwnAct::Rename, true, 2), (OwnAct::Delete, true, 2)]
    );
}

#[test]
fn a_heading_without_rows_is_left_out() {
    let none = PluginPresetsRow {
        yours: vec![],
        ..row()
    };
    let m = PresetMenu::of(&none);
    assert!(!titles(&m).contains(&"Yours"));
    // Nothing to rename or delete.
    assert_eq!(
        own_enabled(&m),
        [(OwnAct::Rename, false, 0), (OwnAct::Delete, false, 0)]
    );
    let m = PresetMenu::of(&PluginPresetsRow {
        factory: vec![],
        ..row()
    });
    assert_eq!(titles(&m)[..3], ["Yours", "Bass", "Lead"]);
    // None at all: no line above the first row either.
    let m = PresetMenu::of(&PluginPresetsRow {
        factory: vec![],
        ..none
    });
    assert_eq!(
        titles(&m),
        [
            "Save Preset\u{2026}",
            "Rename",
            "Delete",
            "Show Presets Folder"
        ]
    );
}

#[test]
fn only_the_loaded_preset_is_ticked() {
    assert!(ticks(&PresetMenu::of(&row())).is_empty());
    let m = PresetMenu::of(&holding(PresetFrom::Factory, "Bass"));
    assert_eq!(ticks(&m), [2]);
    let m = PresetMenu::of(&holding(PresetFrom::Yours, "Bass"));
    assert_eq!(ticks(&m), [4]);
    // Two files of the user's with the name: which one is not known.
    let mut two = holding(PresetFrom::Yours, "Bass");
    two.yours.push(own("Bass", "b2"));
    assert!(ticks(&PresetMenu::of(&two)).is_empty());
}

#[test]
fn what_the_list_leaves_out_is_a_grey_row() {
    let m = PresetMenu::of(&PluginPresetsRow {
        unreadable: 2,
        more: true,
        ..row()
    });
    assert_eq!(
        m.lines[6..8],
        [
            PresetLine::Note("2 presets could not be read".into()),
            PresetLine::Note("Only the first 2,000 are shown".into()),
        ]
    );
    assert_eq!(m.lines[8], PresetLine::Separator);
    let m = PresetMenu::of(&PluginPresetsRow {
        yours: vec![],
        unreadable: 1,
        ..row()
    });
    assert_eq!(titles(&m)[3..5], ["Yours", "1 preset could not be read"]);
}

#[test]
fn the_face_reads_the_preset_or_custom() {
    let on = |text: &str| PresetFace {
        text: text.into(),
        off: None,
    };
    let m = PresetMenu::of(&holding(PresetFrom::Yours, "Lead"));
    assert_eq!(m.face, Some(on("Lead")));
    let m = PresetMenu::of(&row());
    assert_eq!(m.face, Some(on("Custom")));
    assert!(m.opens());
    // Missing, or loading: grey, whatever was loaded.
    for why in [
        "Keys is not running: not installed.",
        "Keys is still loading.",
    ] {
        let m = PresetMenu::of(&PluginPresetsRow {
            off_reason: Some(why.into()),
            ..holding(PresetFrom::Yours, "Lead")
        });
        let face = PresetFace {
            text: "Preset".into(),
            off: Some(why.into()),
        };
        assert_eq!(m.face, Some(face));
        assert!(!m.opens());
    }
    // The looper: no menu at all.
    let m = PresetMenu::of(&PluginPresetsRow::default());
    assert_eq!(m, PresetMenu::default());
    assert!(!m.opens());
}

#[test]
fn nothing_else_loads_or_saves_while_a_preset_loads() {
    let m = PresetMenu::of(&row()).while_loading();
    let sound = m.lines.iter().filter_map(|l| match l {
        PresetLine::Preset { enabled, .. } | PresetLine::Save { enabled } => Some(*enabled),
        _ => None,
    });
    assert_eq!(sound.collect::<Vec<_>>(), [false; 5]);
    // These are files only.
    assert!(own_enabled(&m).iter().all(|(_, enabled, _)| *enabled));
}

// The dialogs.

fn save_dialog() -> PresetDialog {
    PresetDialog::Save {
        of: PresetsOf::new("Compressor", &row()),
    }
}

fn rename_dialog() -> PresetDialog {
    PresetDialog::Rename {
        of: PresetsOf::new("Compressor", &row()),
        preset: own("Bass 2", "b2"),
    }
}

const TAKEN: &str =
    "You already have a Compressor preset with this name. The old one goes to the Trash.";

#[test]
fn what_the_save_dialog_says_of_a_name() {
    let d = save_dialog();
    let of = |text: &str| {
        let s = d.check(text);
        (s.can_save, s.note, s.button)
    };
    assert_eq!(of(""), (false, None, "Save"));
    assert_eq!(of("  "), (false, None, "Save"));
    assert_eq!(of("New"), (true, None, "Save"));
    // Capitals and the blanks around it make no other name.
    for taken in ["Lead", " lEAD "] {
        assert_eq!(of(taken), (true, Some(TAKEN.into()), "Replace"));
        assert_eq!(d.replaces(taken).as_deref(), Some("1e"));
    }
    assert_eq!(d.replaces("New"), None);
    let (can, note, button) = of("vocal");
    assert_eq!((can, button), (false, "Save"));
    let factory = "\"Vocal\" is a factory preset. Choose another name.";
    assert_eq!(note.as_deref(), Some(factory));
    for bad in ["a\u{200B}b".to_owned(), "x".repeat(101)] {
        let (can, note, button) = of(&bad);
        assert!(!can && note.is_some() && button == "Save");
    }
    assert!(of(&"x".repeat(100)).0);
}

/// Replacing one of two would leave the other with the name.
#[test]
fn a_name_that_two_have_is_not_replaced() {
    let twins = PluginPresetsRow {
        yours: vec![own("Lead", "1"), own("lead", "2")],
        ..row()
    };
    let d = PresetDialog::Save {
        of: PresetsOf::new("Compressor", &twins),
    };
    let s = d.check("Lead");
    assert!(!s.can_save && s.note.unwrap().contains("more than one"));
    assert_eq!(d.replaces("Lead"), None);
}

#[test]
fn what_the_rename_dialog_says_of_a_name() {
    let d = rename_dialog();
    let of = |text: &str| {
        let s = d.check(text);
        (s.can_save, s.note.is_some(), s.button)
    };
    assert_eq!(of(""), (false, false, "Rename"));
    assert_eq!(of("Bass 2"), (false, false, "Rename"), "no change");
    assert_eq!(of("BASS 2"), (true, false, "Rename"), "its own capitals");
    assert_eq!(of("Low"), (true, false, "Rename"));
    assert_eq!(of("lead"), (false, true, "Rename"), "never replaced");
    assert_eq!(of("Vocal"), (false, true, "Rename"));
}

#[test]
fn the_delete_dialog_names_the_preset() {
    let d = PresetDialog::Delete {
        of: PresetsOf::new("Compressor", &row()),
        preset: own("Lead", "1e"),
    };
    let s = d.check("");
    let says = "Delete the Compressor preset \"Lead\"? It goes to the Trash.";
    assert_eq!((s.can_save, s.button), (true, "Delete"));
    assert_eq!(s.note.as_deref(), Some(says));
}

/// After a refusal the user is asked about the preset that is there now.
#[test]
fn a_refused_dialog_asks_about_what_is_there_now() {
    let f = Arc::new(mixer_fake());
    let doc = DocumentModel::new(f.clone()).unwrap();
    let now = vec![own("Bass 2", "b3"), own("Lead", "1f")];
    let mut save = save_dialog();
    save.refused(now.clone());
    assert_eq!(save.replaces("Lead").as_deref(), Some("1f"));
    let mut rename = rename_dialog();
    rename.listed("Low", now.clone());
    let _ = rename.begin("Low", &doc, 7).unwrap();
    assert!(f.calls().last().unwrap().contains("b2"), "the row picked");
    rename.refused(now);
    let _ = rename.begin("Low", &doc, 7).unwrap();
    assert!(f.calls().last().unwrap().contains("b3"));
}

/// After any other failure it asks about the one it asked about: the core
/// refuses when that changed.
#[test]
fn a_failed_dialog_asks_about_the_same_file() {
    let f = Arc::new(mixer_fake());
    let doc = DocumentModel::new(f.clone()).unwrap();
    let now = vec![own("Bass 2", "b3"), own("Lead", "1f")];
    let mut save = save_dialog();
    let asked = save.question("Lead");
    save.failed("Lead", now.clone());
    assert_eq!(save.replaces("Lead").as_deref(), Some("1e"));
    assert_eq!(save.question("Lead"), asked);
    save.refused(now.clone());
    assert_ne!(save.question("Lead"), asked, "another file");
    // The file is gone: nothing is left to replace.
    save.failed("Lead", vec![own("Bass 2", "b3")]);
    assert_eq!(save.replaces("Lead"), None);
    let mut rename = rename_dialog();
    rename.failed("Low", now);
    let _ = rename.begin("Low", &doc, 7).unwrap();
    assert!(f.calls().last().unwrap().contains("b2"));
}

/// A list that lands while "Replace" shows does not change which file the
/// question is about.
#[test]
fn a_late_list_does_not_answer_for_another_file() {
    let now = vec![own("Lead", "1f"), own("Solo", "50")];
    let mut d = save_dialog();
    d.listed("Lead", now.clone());
    assert_eq!(d.replaces("Lead").as_deref(), Some("1e"));
    let mut d = save_dialog();
    d.listed("Sol", now);
    assert_eq!(d.replaces("Lead").as_deref(), Some("1f"));
    assert_eq!(d.replaces("Solo").as_deref(), Some("50"));
}
