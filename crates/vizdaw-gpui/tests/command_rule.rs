//! The rule of the mixer channel menu slice (design point 6, owner
//! 2026-12-16): every menu item and every button runs a registered
//! command. Keys then reach it whether or not it has a menu.
//!
//! The menus are checked from their model. The buttons and menu items a
//! window draws say what they run as they record themselves
//! (`Registry::does`): a registered command, or that they only open a
//! menu. Whatever says neither must be one of the audited exceptions
//! below. Those are listed, with the command each would become, in
//! `.superpowers/sdd/2026-12-16-mixer-channel-menu/audit.md`; the owner
//! sees that list before any is converted. A new control that runs no
//! registered command fails here until it does, or until it is audited.

use std::sync::Arc;

use core_control::bindings::Keymap;
use core_control::registry;
use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext};
use gpui::{VisualTestContext, WindowHandle};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeSession, mixer_fake, strip_row};
use vizdaw_ffi::mixer::StripKindRow;
use vizdaw_gpui::menus::{ItemSpec, menu_model};
use vizdaw_gpui::registry::{Does, Element};
use vizdaw_gpui::{AppState, DocumentWindow, RunCommand};

/// Menu items that run no registered command: the app menu's own items,
/// and the text fields' edit items. Quit is the app's own (it is no
/// document's command).
pub const MENU_EXCEPTIONS: &[&str] = &[
    "app.quit",
    "app.about",
    "app.licences",
    "app.settings",
    "edit.cut",
    "edit.copy",
    "edit.paste",
    "edit.select_all",
];

/// Modify › Templates › ‹name›: runs `modify.template` with the name, so
/// it is a registered command with an argument, not an exception; this
/// names the command the item runs.
const TEMPLATE_COMMAND: &str = "modify.template";

/// Buttons and menu items drawn in the Arrange view, the Mix view (its
/// bar, its strips, the channel name menu and its Assign submenu) and the
/// Mixer window that run no registered command (by role and label; a
/// label ending in `*` matches any label with that start).
pub const CONTROL_EXCEPTIONS: &[(&str, &str)] = &[
    // The transport bar (audit: Transport bar).
    ("button", "Return to Start"),
    ("button", "Rewind"),
    ("button", "Fast Forward"),
    ("button", "Play"),
    ("button", "Record"),
    ("button", "Loop"),
    ("button", "Click"),
    ("button", "Click Options"),
    ("button", "Record mode: *"),
    ("button", "Record Options"),
    ("button", "More Transport Items"),
    // The Arrange view's toolbar (audit: Arrange toolbar).
    ("button", "Arrow"),
    ("button", "Pencil"),
    ("button", "Eraser"),
    ("button", "Split"),
    ("button", "Snap"),
    ("button", "1/4"),
    ("button", "Follow"),
    ("button", "Zoom Out"),
    ("button", "Zoom In"),
    ("button", "Add Track"),
    ("button", "Bottom Pane"),
    ("button", "Left Pane"),
    // The track headers (audit: Track headers).
    ("button", "MIDI track, *"),
    ("button", "Input monitoring: *"),
    ("button", "Automation of *"),
    // The mixer's bar and strips (audit: Mixer strips).
    ("button", "Add Bus"),
    ("button", "EQ of *"),
    ("button", "Add an effect to *"),
    ("button", "Add a MIDI effect"),
    ("button", "New bus fed by *"),
    ("button", "Mute *"),
    ("button", "Solo *"),
    ("button", "Record arm *"),
    ("button", "Input monitor *"),
    ("button", "Built-in Synth, instrument"),
    // The channel name menu's own items (audit: Channel name menu).
    ("menuitem", "Rename\u{2026}"),
    ("menuitem", "MIDI Learn Maps\u{2026}"),
];

fn excepted(role: &str, label: &str) -> bool {
    CONTROL_EXCEPTIONS.iter().any(|(r, l)| {
        *r == role
            && match l.strip_suffix('*') {
                Some(start) => label.starts_with(start),
                None => *l == label,
            }
    })
}

#[test]
fn every_menu_item_runs_a_registered_command() {
    fn walk(items: &[ItemSpec], menu: &str, bad: &mut Vec<String>) {
        for item in items {
            match item {
                ItemSpec::Command { id, .. } => {
                    if registry::find(id).is_none() && !MENU_EXCEPTIONS.contains(id) {
                        bad.push(format!("{menu} › {id}"));
                    }
                }
                ItemSpec::Template { .. } => {
                    assert!(registry::find(TEMPLATE_COMMAND).is_some());
                }
                ItemSpec::Submenu { items, title, .. } => {
                    walk(items, &format!("{menu} › {title}"), bad)
                }
                ItemSpec::Heading(_) | ItemSpec::Separator => {}
            }
        }
    }
    let doc = vizdaw_app::DocumentModel::new(Arc::new(vizdaw_app::testing::demo_fake()))
        .expect("a document");
    let keymap = Keymap::default();
    let mut bad = vec![];
    for front in [None, Some(&doc)] {
        for m in menu_model(front, &keymap).menus {
            walk(&m.items, &m.title, &mut bad);
        }
    }
    assert!(
        bad.is_empty(),
        "menu items with no registered command: {bad:#?}"
    );
    // Every exception is still a menu item (a stale entry goes).
    let model = menu_model(Some(&doc), &keymap);
    for id in MENU_EXCEPTIONS {
        assert!(registry::find(id).is_none(), "{id} is registered now");
        let mut found = false;
        fn has(items: &[ItemSpec], id: &str, found: &mut bool) {
            for i in items {
                match i {
                    ItemSpec::Command { id: x, .. } if *x == id => *found = true,
                    ItemSpec::Submenu { items, .. } => has(items, id, found),
                    _ => {}
                }
            }
        }
        for m in &model.menus {
            has(&m.items, id, &mut found);
        }
        assert!(found, "{id} is no menu item now");
    }
}

/// Audio 1 (5), Audio 2 (6), Synth (1), Bus 1 (2), Master (0); VCA 1 (9)
/// holds Audio 2.
fn fake() -> FakeSession {
    let f = mixer_fake();
    f.edit_mixer(|m| {
        m.strips.insert(
            0,
            strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 }),
        );
        m.strips.insert(
            1,
            strip_row(6, "Audio 2", StripKindRow::AudioPath { path: 2 }),
        );
        m.vcas = vec![vizdaw_app::testing::vca_row(9, "VCA 1", &[6], 0.0)];
        for st in m.strips.iter_mut().filter(|st| st.id == 6) {
            st.vcas = vec![9];
        }
    });
    f
}

struct Setup {
    app: gpui::Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext) -> Setup {
    let fake = Arc::new(fake());
    let shared = fake.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(mixer_fake()))),
    );
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let window = vizdaw_gpui::new_demo(cx).expect("a demo window");
        (app, window)
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    Setup {
        app,
        window,
        cx: vcx,
    }
}

impl Setup {
    fn run(&mut self, id: &str) {
        self.cx.dispatch_action(RunCommand::new(id.to_owned()));
        self.cx.run_until_parked();
    }

    /// The window's buttons and menu items, each with what it does.
    fn controls(
        cx: &mut VisualTestContext,
        w: WindowHandle<DocumentWindow>,
    ) -> Vec<(Element, Option<Does>)> {
        w.read_with(cx, |v, _| {
            let r = v.registry().borrow();
            r.elements()
                .iter()
                .filter(|e| e.role == "button" || e.role == "menuitem")
                .map(|e| (e.clone(), r.does(&e.path)))
                .collect()
        })
        .unwrap()
    }

    fn element(&mut self, role: &str, label: &str) -> Element {
        self.window
            .read_with(&self.cx, |v, _| {
                v.registry()
                    .borrow()
                    .elements()
                    .iter()
                    .find(|e| e.role == role && e.label == label)
                    .cloned()
            })
            .unwrap()
            .unwrap_or_else(|| panic!("no {role} {label}"))
    }

    fn right_click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        });
        self.cx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }
}

/// Checks `controls` (drawn in `scene`): each runs a registered command,
/// opens a menu, or is an audited exception.
fn check(scene: &str, controls: Vec<(Element, Option<Does>)>, bad: &mut Vec<String>) {
    for (e, does) in controls {
        match does {
            Some(Does::Command(id)) => {
                assert!(
                    registry::find(id).is_some(),
                    "{scene}: {} runs {id}",
                    e.label
                )
            }
            Some(Does::Opens) => {}
            None if excepted(&e.role, &e.label) => {}
            None => {
                let line = format!("(\"{}\", \"{}\"), // {scene}", e.role, e.label);
                if !bad.contains(&line) {
                    bad.push(line);
                }
            }
        }
    }
}

#[gpui::test]
fn every_button_and_menu_item_drawn_runs_a_registered_command(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let mut bad = vec![];
    let w = s.window;
    check("Arrange view", Setup::controls(&mut s.cx, w), &mut bad);
    s.run("ui.view_mix");
    check("Mix view", Setup::controls(&mut s.cx, w), &mut bad);
    s.right_click("text", "Audio 1");
    s.click("menuitem", "Assign to VCA");
    check("channel name menu", Setup::controls(&mut s.cx, w), &mut bad);
    s.run("window.mixer");
    let doc = w.read_with(&s.cx, |v, _| v.doc()).unwrap();
    let mixer = s
        .app
        .read_with(&s.cx, |a, _| {
            a.mixer_window_of(doc).and_then(|w| w.document_window())
        })
        .expect("a Mixer window");
    let mut mcx = VisualTestContext::from_window(mixer.into(), &s.cx);
    mcx.run_until_parked();
    check("Mixer window", Setup::controls(&mut mcx, mixer), &mut bad);
    assert!(
        bad.is_empty(),
        "controls that run no registered command (add a command, or audit \
         them into CONTROL_EXCEPTIONS):\n{}",
        bad.join("\n")
    );
}

/// The channel name menu's group and VCA items, the VCA picker's and the
/// bar's Add VCA run the selection's registered commands.
#[gpui::test]
fn the_mixer_selection_controls_say_their_commands(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.run("ui.view_mix");
    let w = s.window;
    let does = |s: &mut Setup, role: &str, label: &str| {
        Setup::controls(&mut s.cx, w)
            .into_iter()
            .find(|(e, _)| e.role == role && e.label == label)
            .and_then(|(_, d)| d)
    };
    assert_eq!(
        does(&mut s, "button", "Add VCA"),
        Some(Does::Command("mixer.new_vca"))
    );
    s.right_click("text", "Audio 1");
    for (label, id) in [
        ("Group", "mixer.new_group"),
        ("Ungroup", "mixer.delete_group"),
        ("New VCA from Selection", "mixer.new_vca"),
    ] {
        assert_eq!(does(&mut s, "menuitem", label), Some(Does::Command(id)));
    }
    assert_eq!(does(&mut s, "menuitem", "Assign to VCA"), Some(Does::Opens));
    s.click("menuitem", "Assign to VCA");
    assert_eq!(
        does(&mut s, "menuitem", "VCA 1"),
        Some(Does::Command("mixer.assign_vca"))
    );
}

/// The Manual window's buttons and rows run registered commands (or are
/// audited exceptions): Show \u{203a} runs `help.show`, the page list and
/// results open pages.
#[gpui::test]
fn every_manual_window_control_runs_a_registered_command(cx: &mut TestAppContext) {
    let _s = setup(cx);
    cx.update(|cx| vizdaw_gpui::manual_window::open_search(Some("split"), cx));
    cx.run_until_parked();
    let h = cx
        .update(|cx| vizdaw_gpui::manual_window::open_window(cx))
        .expect("the Manual is open");
    let mut mcx = VisualTestContext::from_window(h.into(), cx);
    mcx.update(|w, _| w.refresh());
    mcx.run_until_parked();
    let controls: Vec<(Element, Option<Does>)> = h
        .read_with(&mcx, |v, _| {
            let r = v.registry().borrow();
            r.elements()
                .iter()
                .filter(|e| e.role == "button" || e.role == "menuitem")
                .map(|e| (e.clone(), r.does(&e.path)))
                .collect()
        })
        .unwrap();
    assert!(!controls.is_empty(), "the Manual drew no controls");
    let mut bad = vec![];
    check("Manual window", controls, &mut bad);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The Keyboard Shortcuts window's buttons and links run registered
/// commands: Edit in Settings \u{203a} `keys.edit`, Print or Save as PDF\u{2026}
/// `help.print_shortcuts`, each line's Manual `help.manual`.
#[gpui::test]
fn every_shortcuts_window_control_runs_a_registered_command(cx: &mut TestAppContext) {
    let _s = setup(cx);
    cx.update(vizdaw_gpui::shortcuts_window::open_shortcuts);
    cx.run_until_parked();
    let h = cx
        .update(|cx| vizdaw_gpui::shortcuts_window::open_window(cx))
        .expect("the Shortcuts window is open");
    let mut scx = VisualTestContext::from_window(h.into(), cx);
    scx.update(|w, _| w.refresh());
    scx.run_until_parked();
    let controls: Vec<(Element, Option<Does>)> = h
        .read_with(&scx, |v, _| {
            let r = v.registry().borrow();
            r.elements()
                .iter()
                .filter(|e| matches!(e.role.as_str(), "button" | "menuitem" | "link"))
                .map(|e| (e.clone(), r.does(&e.path)))
                .collect()
        })
        .unwrap();
    let ran = |label: &str| {
        controls
            .iter()
            .find(|(e, _)| e.label == label)
            .and_then(|(_, d)| *d)
    };
    use vizdaw_gpui::shortcuts_window::{EDIT, MANUAL, PRINT};
    assert_eq!(ran(EDIT), Some(Does::Command("keys.edit")));
    assert_eq!(ran(PRINT), Some(Does::Command("help.print_shortcuts")));
    assert_eq!(ran(MANUAL), Some(Does::Command("help.manual")));
    let mut bad = vec![];
    check("Keyboard Shortcuts window", controls, &mut bad);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
