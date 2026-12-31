//! The elements' names before the icons (slice 10s Task 2): where an icon
//! takes the place of a character or stands beside a text, every element
//! keeps its place in the tree, role, label, value and state, so its ID,
//! the e2e's selectors and a screen reader's names stay as they were.
//!
//! `icon_names.txt` was written (`VIZDAW_BLESS=1`) on the app before it
//! drew an icon. It is the same on every platform and machine
//! (`icon_support`).

mod icon_support;

use std::fmt::Write as _;

use gpui::TestAppContext;
use icon_support as scenes;
use vizdaw_app::editor::DetailEditorKind;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::settings_window::SettingsTab;

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/icon_names.txt");

/// Scenes as text: a heading each, then a line per element in tree order.
#[derive(Default)]
struct Names(String);

impl Names {
    fn heading(&mut self, scene: &str) {
        if !self.0.is_empty() {
            self.0.push('\n');
        }
        writeln!(self.0, "# {scene}").unwrap();
    }

    /// `path | role | label | value | enabled | selected`; the path and
    /// the order are what an element's ID is made from.
    fn add(&mut self, scene: &str, elements: &[Element]) {
        assert!(!elements.is_empty(), "{scene} draws nothing");
        self.heading(scene);
        for e in elements {
            let path: Vec<String> = e.path.iter().map(u32::to_string).collect();
            let line = format!(
                "{} | {} | {} | {} | {} | {}",
                path.join("."),
                e.role,
                e.label,
                e.value.as_deref().unwrap_or("-"),
                if e.enabled { "enabled" } else { "disabled" },
                if e.selected { "selected" } else { "-" },
            );
            writeln!(self.0, "{}", line.replace('\n', "\\n")).unwrap();
        }
    }
}

#[gpui::test]
fn the_names_are_the_ones_before_the_icons(cx: &mut TestAppContext) {
    let mut names = Names::default();
    // Each scene is an app of its own.
    let scene =
        |name: &str, names: &mut Names, open: &dyn Fn(&mut TestAppContext) -> scenes::Setup| {
            let mut cx = cx.new_app();
            let mut s = open(&mut cx);
            names.add(name, &s.elements());
            cx.quit();
        };
    scene("Arrangement", &mut names, &scenes::arrangement);
    scene(
        "No sequence, and the status line",
        &mut names,
        &scenes::no_sequence,
    );
    // The Step Editor is drawn from step sequencer plan Task 11 on.
    let drawn = |k: &DetailEditorKind| *k != DetailEditorKind::StepEditor;
    for kind in DetailEditorKind::ALL.into_iter().filter(drawn) {
        scene(&format!("Detail: {}", kind.title()), &mut names, &|cx| {
            scenes::editor(cx, kind)
        });
    }
    scene("Detail: nothing open", &mut names, &scenes::empty_detail);
    scene("Audio Editor on a region", &mut names, &|cx| {
        scenes::audio_editor(cx, true)
    });
    scene("Audio Editor with nothing to edit", &mut names, &|cx| {
        scenes::audio_editor(cx, false)
    });
    scene("Mix view with EQs and a VCA", &mut names, &scenes::mix);
    scene(
        "Mix view with a MIDI strip",
        &mut names,
        &scenes::midi_strip,
    );
    scene(
        "Mix view while a MIDI learn waits",
        &mut names,
        &scenes::waiting_learn,
    );
    scene("Sequences in the left pane", &mut names, &scenes::sequences);
    scene("Project banners", &mut names, &scenes::banners);
    scene(
        "Command buttons on the bar",
        &mut names,
        &scenes::command_buttons,
    );
    {
        let mut cx = cx.new_app();
        let (s, panel) = scenes::modify_panel(&mut cx);
        let elements = panel
            .read_with(&s.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap();
        names.add("Select and Modify panel", &elements);
        cx.quit();
    }
    // Only the strip: the tabs' bodies show the machine and the platform,
    // and draw no icon.
    for tab in SettingsTab::ALL {
        let mut cx = cx.new_app();
        let (s, window) = scenes::settings(&mut cx, tab);
        names.heading(&format!("Settings: {}", tab.label()));
        let elements = window
            .read_with(&s.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap();
        let strip: Vec<&Element> = elements.iter().filter(|e| e.role == "tab").collect();
        assert_eq!(strip.len(), SettingsTab::ALL.len());
        for e in strip {
            writeln!(names.0, "{} | {}", e.role, e.label).unwrap();
        }
        cx.quit();
    }

    if std::env::var_os("VIZDAW_BLESS").is_some() {
        std::fs::write(FILE, &names.0).unwrap();
        return;
    }
    let before = std::fs::read_to_string(FILE).expect("tests/icon_names.txt");
    let mut scene = "";
    for (i, (was, is)) in before.lines().zip(names.0.lines()).enumerate() {
        if was.starts_with("# ") {
            scene = was;
        }
        assert_eq!(is, was, "line {} of icon_names.txt, in {scene:?}", i + 1);
    }
    assert_eq!(names.0, before);
}

/// A bar that folded a piece in one theme would have other names there.
#[gpui::test]
fn the_bars_fold_nothing_in_any_theme(cx: &mut TestAppContext) {
    let mut s = scenes::document(cx, vizdaw_app::testing::demo_fake());
    for theme in vizdaw_app::theme::themes() {
        for bar in [None, Some(scenes::COMMANDS_BAR)] {
            scenes::use_theme(cx, &theme.id);
            if let Some(bar) = bar {
                s.set_bar(bar);
            }
            s.cx.update(|w, _| w.refresh());
            s.cx.run_until_parked();
            assert!(
                s.find("button", "More Transport Items").is_none(),
                "{bar:?} folds in {}",
                theme.id
            );
        }
    }
}
