//! What the plug-in and Built-in Synth windows draw, through GPUI's test
//! platform with the scripted session: the header (Bypass, Learn and its
//! help, the placeholder's reason or the learn banner), the parameter list
//! (Swift `ParameterList`), the Built-in Synth window's sounds, and ⌘W.

mod mixer_support;

use gpui::{AnyWindowHandle, Modifiers, TestAppContext, VisualTestContext, point, px};
use mixer_support::{Setup, setup};
use vizdaw_app::learn;
use vizdaw_app::plugin_panel::PanelKind;
use vizdaw_app::plugin_window::{LEARN_HELP, NO_PARAMETERS};
use vizdaw_app::testing::{FakeSession, builtin_slot, dest_row, mixer_fake, slot_row};
use vizdaw_ffi::automation::GesturePhaseRow;
use vizdaw_ffi::events::AutomationTargetRow;
use vizdaw_ffi::mixer::DestRow;
use vizdaw_ffi::snapshot::{ParamRow, SlotStatus};
use vizdaw_ffi::surfaces::SurfaceStateRow;
use vizdaw_ffi::{
    BuiltinSound, CurrentPreset, EditorSize, OwnPresetRow, PluginPresetsRow, PresetFrom,
};
use vizdaw_gpui::appearance::composite;
use vizdaw_gpui::plugin_windows::{self, PluginWindowView, Subject};
use vizdaw_gpui::registry::Element;

fn param(id: u64, name: &str) -> ParamRow {
    ParamRow {
        id,
        name: name.into(),
        module: String::new(),
        min: 0.,
        max: 1.,
        default: 0.5,
        value: 0.5,
        stepped: false,
        automatable: true,
        hidden: false,
        read_only: false,
        taper: Default::default(),
        unit: Default::default(),
        choices: Vec::new(),
        text: String::new(),
    }
}

/// Synth (1) has insert Gain (10), with no editor: Gain (0, 0…1 at 0.5),
/// Steps (1, stepped 0…4 at 2), Meter (2, read-only) and a hidden one.
/// Destination 7 is a Built-in Synth playing Piano.
fn fake() -> FakeSession {
    let f = mixer_fake();
    f.edit_mixer(|m| m.strips[0].inserts = vec![slot_row(10, "Gain")]);
    let mut steps = param(1, "Steps");
    steps.stepped = true;
    steps.max = 4.;
    steps.value = 2.;
    let mut meter = param(2, "Meter");
    meter.read_only = true;
    let mut hidden = param(3, "Hidden");
    hidden.hidden = true;
    f.set_params(10, vec![param(0, "Gain"), steps, meter, hidden]);
    f.edit_destinations(|d| {
        d.push(DestRow {
            channel: Some(0),
            builtin_sound: Some(BuiltinSound::Piano),
            ..dest_row(7, "Built-in Synth")
        })
    });
    f
}

struct Win {
    handle: AnyWindowHandle,
    cx: VisualTestContext,
}

fn open(s: &mut Setup, subject: Subject) -> Win {
    let doc = s.doc();
    let handle =
        s.cx.update(|_, cx| match subject {
            Subject::Plugin(slot) => plugin_windows::show_plugin_window(doc, slot, cx),
            Subject::BuiltinSynth(dest) => plugin_windows::show_builtin_synth_window(doc, dest, cx),
        })
        .expect("a window");
    s.cx.run_until_parked();
    let cx = VisualTestContext::from_window(handle, &s.cx.cx);
    Win { handle, cx }
}

impl Win {
    fn elements(&mut self) -> Vec<Element> {
        let h = self.handle.downcast::<PluginWindowView>().unwrap();
        self.cx.run_until_parked();
        h.read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn find(&mut self, role: &str, label: &str) -> Option<Element> {
        self.elements()
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    fn element(&mut self, role: &str, label: &str) -> Element {
        let all = self.elements();
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn is_gone(&mut self) -> bool {
        let h = self.handle;
        self.cx.cx.update(|cx| h.update(cx, |_, _, _| ())).is_err()
    }
}

fn gain_target() -> AutomationTargetRow {
    AutomationTargetRow::PluginParam { slot: 10, param: 0 }
}

#[gpui::test]
fn the_header_has_bypass_and_a_disabled_learn(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    let bypass = w.element("checkbox", "Bypass");
    assert!(bypass.enabled && !bypass.selected);
    let learn = w.element("button", "Learn");
    assert!(!learn.enabled, "nothing touched yet");
    assert_eq!(learn.value.as_deref(), Some(LEARN_HELP));
    // The header is 37 points, the list under it.
    assert!(bypass.bounds.origin.y < px(37.));
    assert!(w.element("slider", "Gain").bounds.origin.y > px(37.));
}

/// `M/PluginWindowModel.swift:255-258`: Learn learns the parameter last
/// touched here, once there is one.
#[gpui::test]
fn learn_is_enabled_after_a_touch_and_learns_the_param(cx: &mut TestAppContext) {
    let f = fake();
    f.set_surface_state(SurfaceStateRow {
        learning: Some("Gain · Gain".into()),
        ..SurfaceStateRow::default()
    });
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    w.click("button", "Learn");
    assert!(s.fake.learn_targets().is_empty(), "disabled before a touch");
    w.click("slider", "Gain");
    let learn = w.element("button", "Learn");
    assert!(learn.enabled);
    assert_eq!(learn.value.as_deref(), Some("MIDI Learn: Gain"));
    w.click("button", "Learn");
    assert_eq!(s.fake.learn_targets(), vec![gain_target()]);
    assert!(s.model(|d| d.learn.is_learning()));
}

/// `S/PluginWindows.swift:267-275`: while a learn waits, its banner and
/// Cancel take the place of the placeholder's reason.
#[gpui::test]
fn the_header_shows_the_banner_while_learning(cx: &mut TestAppContext) {
    let f = fake();
    f.set_params(10, vec![]);
    f.edit_mixer(|m| {
        m.strips[0].inserts[0].status = SlotStatus::Placeholder {
            reason: "Missing".into(),
        }
    });
    f.set_surface_state(SurfaceStateRow {
        learning: Some("Gain · Gain".into()),
        ..SurfaceStateRow::default()
    });
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    assert!(w.find("button", "Cancel").is_none());
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store
            .with_document(doc, |d, _| d.learn_target(gain_target()));
        cx.notify();
    });
    w.cx.run_until_parked();
    let text = learn::waiting(None, Some("Gain · Gain"));
    assert!(w.element("text", &text).bounds.origin.y < px(37.));
    assert!(w.element("button", "Cancel").bounds.origin.y < px(37.));
    // The reason is left to the list.
    let reasons: Vec<Element> = w
        .elements()
        .into_iter()
        .filter(|e| e.role == "text" && e.label == "Missing")
        .collect();
    assert_eq!(reasons.len(), 1, "{reasons:#?}");
    assert!(reasons[0].bounds.origin.y > px(37.));
}

#[gpui::test]
fn bypass_toggles_the_slot(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    w.click("checkbox", "Bypass");
    assert!(s.fake.calls().contains(&"set_bypass(10,true)".to_owned()));
    assert!(w.element("checkbox", "Bypass").selected);
    w.click("checkbox", "Bypass");
    assert!(s.fake.calls().contains(&"set_bypass(10,false)".to_owned()));
    assert!(!w.element("checkbox", "Bypass").selected);
}

#[gpui::test]
fn the_parameter_list_shows_names_sliders_and_values(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    let gain = w.element("slider", "Gain");
    assert!(gain.enabled);
    assert_eq!(gain.value.as_deref(), Some("0.50"));
    assert_eq!(w.element("slider", "Steps").value.as_deref(), Some("2"));
    let meter = w.element("slider", "Meter");
    assert!(!meter.enabled, "read-only");
    assert_eq!(meter.value.as_deref(), Some("0.50, read-only"));
    assert!(w.find("slider", "Hidden").is_none(), "hidden is left out");
    // The name (110 wide) left of the slider, the value (48 wide) right.
    let name = w.element("text", "Gain");
    assert_eq!(name.bounds.size.width, px(110.));
    assert!(name.bounds.origin.x < gain.bounds.origin.x);
    let values: Vec<Element> = w
        .elements()
        .into_iter()
        .filter(|e| e.role == "text" && e.label == "0.50")
        .collect();
    assert_eq!(values.len(), 2, "Gain's and Meter's");
    assert_eq!(values[0].bounds.size.width, px(48.));
    assert!(values[0].bounds.origin.x > gain.bounds.origin.x);
    assert!(w.find("text", NO_PARAMETERS).is_none());
}

#[gpui::test]
fn an_empty_list_says_why(cx: &mut TestAppContext) {
    let f = fake();
    f.set_params(10, vec![]);
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    // No editor: the error's message.
    assert!(
        w.find("text", "editor unavailable: the plugin has no editor")
            .is_some(),
        "{:#?}",
        w.elements()
    );
}

#[gpui::test]
fn a_placeholder_shows_its_reason(cx: &mut TestAppContext) {
    let f = fake();
    f.set_params(10, vec![]);
    f.edit_mixer(|m| {
        m.strips[0].inserts[0].status = SlotStatus::Placeholder {
            reason: "Missing".into(),
        }
    });
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    // The reason in the header and as the list's text.
    let texts: Vec<Element> = w
        .elements()
        .into_iter()
        .filter(|e| e.role == "text" && e.label == "Missing")
        .collect();
    assert_eq!(texts.len(), 2, "{texts:#?}");
    assert!(texts[0].bounds.origin.y < px(37.));
}

#[gpui::test]
fn an_open_editor_shows_no_list(cx: &mut TestAppContext) {
    let f = fake();
    f.set_editor(
        10,
        Some(EditorSize {
            width: 200,
            height: 100,
            resizable: false,
        }),
    );
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    assert!(w.find("slider", "Gain").is_none());
    assert!(w.find("checkbox", "Bypass").is_some());
}

#[gpui::test]
fn a_parameter_drag_is_one_gesture(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    s.fake.clear_gestures();
    let b = w.element("slider", "Gain").bounds;
    let y = b.center().y;
    let x = |f: f32| b.origin.x + b.size.width * f;
    w.cx.simulate_mouse_down(point(x(0.5), y), gpui::MouseButton::Left, Modifiers::none());
    w.cx.simulate_mouse_move(
        point(x(0.75), y),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    w.cx.simulate_mouse_move(point(x(1.5), y), gpui::MouseButton::Left, Modifiers::none());
    w.cx.simulate_mouse_up(point(x(1.5), y), gpui::MouseButton::Left, Modifiers::none());
    w.cx.run_until_parked();
    let phases: Vec<GesturePhaseRow> = s
        .fake
        .gestures()
        .into_iter()
        .filter(|g| g.0 == gain_target())
        .map(|g| g.1)
        .collect();
    assert_eq!(
        phases.first(),
        Some(&GesturePhaseRow::Touch { value: None }),
        "{phases:?}"
    );
    assert_eq!(phases.last(), Some(&GesturePhaseRow::Release), "{phases:?}");
    let touches = phases
        .iter()
        .filter(|p| matches!(p, GesturePhaseRow::Touch { .. }))
        .count();
    let releases = phases
        .iter()
        .filter(|p| matches!(p, GesturePhaseRow::Release))
        .count();
    assert_eq!((touches, releases), (1, 1), "one undo step: {phases:?}");
    // Past the end: the top of the range.
    assert!(
        phases.contains(&GesturePhaseRow::Value { value: 1.0 }),
        "{phases:?}"
    );
    // Learn now names it.
    assert_eq!(
        w.element("button", "Learn").value.as_deref(),
        Some("MIDI Learn: Gain")
    );
    // A read-only parameter takes no gesture.
    s.fake.clear_gestures();
    w.click("slider", "Meter");
    assert!(s.fake.gestures().is_empty(), "{:?}", s.fake.gestures());
}

#[gpui::test]
fn the_builtin_synth_window_picks_a_sound(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let mut w = open(&mut s, Subject::BuiltinSynth(7));
    let group = w.element("radiogroup", "Sound");
    let radios: Vec<Element> = w
        .elements()
        .into_iter()
        .filter(|e| e.role == "radio")
        .collect();
    let titles: Vec<&str> = radios.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(titles, ["Piano", "Bass", "Pad", "Lead", "Drums"]);
    assert!(
        radios
            .iter()
            .all(|r| group.path.len() < r.path.len() && r.path.starts_with(&group.path))
    );
    assert!(radios[0].selected && !radios[1].selected);
    assert!(
        w.find(
            "text",
            "Changes every track that plays this Built-in Synth."
        )
        .is_some()
    );
    w.click("radio", "Bass");
    assert_eq!(s.fake.builtin_sounds(), [(7, BuiltinSound::Bass)]);
    assert!(w.element("radio", "Bass").selected);
    // It follows the document (an undo, say).
    s.fake.edit_destinations(|d| {
        d.iter_mut().find(|d| d.id == 7).unwrap().builtin_sound = Some(BuiltinSound::Lead)
    });
    let doc = s.doc();
    s.cx.update(|_, cx| {
        vizdaw_gpui::AppState::global(cx).update(cx, |a, cx| {
            let d = a.store.document_mut(doc).unwrap();
            let mut snap = d.snapshot().clone();
            snap.version += 1;
            d.apply(snap);
            cx.notify();
        })
    });
    for _ in 0..4 {
        s.cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        s.cx.run_until_parked();
    }
    assert!(w.element("radio", "Lead").selected);
}

#[gpui::test]
fn secondary_w_closes_a_plugin_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    w.cx.simulate_keystrokes("secondary-w");
    w.cx.run_until_parked();
    assert!(w.is_gone());
    assert!(s.fake.windows_open().is_empty());
    // The Built-in Synth window too.
    let mut w = open(&mut s, Subject::BuiltinSynth(7));
    w.cx.simulate_keystrokes("secondary-w");
    w.cx.run_until_parked();
    assert!(w.is_gone());
    // The document window stays.
    let doc_window = s.window;
    assert!(
        s.cx.cx
            .update(|cx| doc_window.update(cx, |_, _, _| ()))
            .is_ok()
    );
}

/// Plugin-suite Task 5 (P7): a log parameter's slider is geometric. A
/// drag to mid-track of Freq (10–2000 Hz, log) sends 0.5, the geometric
/// mean (141 Hz), not the linear middle.
#[gpui::test]
fn dragging_a_log_param_to_mid_track_gives_the_geometric_mean(cx: &mut TestAppContext) {
    use vizdaw_ffi::snapshot::{ParamTaperTag, ParamUnitTag};
    let f = fake();
    let mut freq = param(0, "Freq");
    freq.min = 10.;
    freq.max = 2000.;
    freq.value = 2000.;
    freq.taper = ParamTaperTag::Log;
    freq.unit = ParamUnitTag::Hz;
    f.set_params(10, vec![freq]);
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    s.fake.clear_gestures();
    let b = w.element("slider", "Freq").bounds;
    let y = b.center().y;
    let x = |f: f32| b.origin.x + b.size.width * f;
    w.cx.simulate_mouse_down(point(x(0.9), y), gpui::MouseButton::Left, Modifiers::none());
    w.cx.simulate_mouse_move(point(x(0.5), y), gpui::MouseButton::Left, Modifiers::none());
    w.cx.simulate_mouse_up(point(x(0.5), y), gpui::MouseButton::Left, Modifiers::none());
    w.cx.run_until_parked();
    let values: Vec<f64> = s
        .fake
        .gestures()
        .into_iter()
        .filter(|g| g.0 == gain_target())
        .filter_map(|g| match g.1 {
            GesturePhaseRow::Value { value } => Some(value),
            _ => None,
        })
        .collect();
    let last = *values
        .last()
        .unwrap_or_else(|| panic!("no value: {values:?}"));
    assert!((last - 0.5).abs() < 1e-3, "{values:?}");
}

/// Plugin-suite Task 6: insert 10 is the built-in `test-gain`: Gain (dB),
/// Mode (A/B/C at B), Gain Reduction (read-only), presets Unity and
/// Minus Six, holding Unity.
fn builtin_fake() -> FakeSession {
    use vizdaw_ffi::snapshot::{ParamUnitTag, PluginFormatTag};
    let f = mixer_fake();
    let mut row = slot_row(10, "Test Gain");
    row.plugin.format = PluginFormatTag::Builtin;
    row.plugin.id = "test-gain".into();
    f.edit_mixer(|m| m.strips[0].inserts = vec![row]);
    let mut gain = param(1, "Gain");
    gain.min = -60.;
    gain.max = 24.;
    gain.value = 0.;
    gain.unit = ParamUnitTag::Db;
    let mut mode = param(3, "Mode");
    mode.max = 2.;
    mode.value = 1.;
    mode.stepped = true;
    mode.choices = vec!["A".into(), "B".into(), "C".into()];
    let mut gr = param(5, "Gain Reduction");
    gr.min = -40.;
    gr.max = 0.;
    gr.value = -3.;
    gr.unit = ParamUnitTag::Db;
    gr.read_only = true;
    f.set_params(10, vec![gain, mode, gr]);
    f.set_presets(10, &["Unity", "Minus Six"], Some(0));
    f
}

/// Insert 10 of `f` has factory presets Unity and Minus Six, and `yours`.
fn presets(f: &FakeSession, yours: &[&str], current: Option<(PresetFrom, &str)>) {
    let own = yours.iter().enumerate().map(|(i, name)| OwnPresetRow {
        name: (*name).into(),
        mark: format!("mark{i}"),
    });
    f.set_preset_row(
        10,
        PluginPresetsRow {
            factory: vec!["Unity".into(), "Minus Six".into()],
            yours: own.collect(),
            current: current.map(|(from, name)| CurrentPreset {
                from,
                name: name.into(),
            }),
            offered: true,
            ..Default::default()
        },
    );
}

/// The preset calls so far.
fn preset_calls(s: &Setup) -> Vec<String> {
    let mut calls = s.fake.calls();
    calls.retain(|c| c.starts_with("preset"));
    calls
}

/// The rows of the open menu, in order.
fn menu_rows(w: &mut Win) -> Vec<Element> {
    let mut all = w.elements();
    all.retain(|e| e.role == "menuitem");
    all
}

#[gpui::test]
fn the_header_shows_a_preset_menu_for_every_plugin(cx: &mut TestAppContext) {
    // A slot without presets (the looper) has none; nor the synth.
    let mut s = setup(cx, fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    assert!(w.find("button", "Preset").is_none());
    let mut w = open(&mut s, Subject::BuiltinSynth(7));
    assert!(w.find("button", "Preset").is_none());

    // Any format.
    for f in [fake(), builtin_fake()] {
        presets(&f, &["Bass"], Some((PresetFrom::Factory, "Unity")));
        let mut s = setup(cx, f);
        let mut w = open(&mut s, Subject::Plugin(10));
        let face = w.element("button", "Preset");
        assert!(face.enabled);
        assert_eq!(face.value.as_deref(), Some("Unity"));
        assert!(menu_rows(&mut w).is_empty(), "closed");
        w.click("button", "Preset");
        assert!(w.find("text", "Factory").is_some());
        assert!(w.find("text", "Yours").is_some());
        let rows = menu_rows(&mut w);
        let labels: Vec<&str> = rows.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Unity",
                "Minus Six",
                "Bass",
                "Save Preset\u{2026}",
                "Rename",
                "Delete",
                "Show Presets Folder",
            ]
        );
        assert!(rows.iter().all(|e| e.enabled));
        assert!(rows[0].selected, "ticked");
        assert!(rows[1..].iter().all(|e| !e.selected));
    }
    // The read-only row is a level bar: shown, not settable.
    let mut s = setup(cx, builtin_fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    let gr = w.element("slider", "Gain Reduction");
    assert!(!gr.enabled);
    assert_eq!(gr.value.as_deref(), Some("-3.0 dB, read-only"));
}

#[gpui::test]
fn a_pick_loads_the_row(cx: &mut TestAppContext) {
    let f = fake();
    presets(&f, &["Unity", "Bass"], None);
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    assert_eq!(
        w.element("button", "Preset").value.as_deref(),
        Some("Custom")
    );
    w.click("button", "Preset");
    w.click("menuitem", "Minus Six");
    assert!(menu_rows(&mut w).is_empty(), "the pick closes it");
    w.click("button", "Preset");
    // The user's Unity, not the factory's.
    let own = menu_rows(&mut w)[2].clone();
    w.cx.simulate_click(own.bounds.center(), Modifiers::none());
    assert_eq!(
        preset_calls(&s),
        [
            "preset_list slot=10",
            "preset_finish slot=10",
            "preset_load slot=10 name=Minus Six from=Some(Factory) mark=None",
            "preset_finish slot=10",
            "preset_list slot=10",
            "preset_finish slot=10",
            "preset_load slot=10 name=Unity from=Some(Yours) mark=Some(\"mark0\")",
            "preset_finish slot=10",
        ]
    );
    s.model(|d| assert_eq!(d.status(), Some("Load Preset")));
}

/// Another running copy saved one, which nothing told this one.
#[gpui::test]
fn opening_the_menu_reads_the_list_again(cx: &mut TestAppContext) {
    let f = fake();
    presets(&f, &["Bass"], None);
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    presets(&s.fake, &["Bass", "Lead"], None);
    w.click("button", "Preset");
    assert!(w.find("menuitem", "Lead").is_some());
}

#[gpui::test]
fn a_failed_load_says_so_and_the_name_stays(cx: &mut TestAppContext) {
    for (before, call) in ["preset_load", "preset_finish"].into_iter().enumerate() {
        let f = fake();
        presets(&f, &["Bass"], Some((PresetFrom::Factory, "Unity")));
        let mut s = setup(cx, f);
        let mut w = open(&mut s, Subject::Plugin(10));
        w.click("button", "Preset");
        let no = vizdaw_ffi::VizError::Model {
            message: "Gain did not take it.".into(),
        };
        s.fake.set_call_error(call, Some(no));
        w.click("menuitem", "Bass");
        let shown = s.cx.update(|_, cx| vizdaw_gpui::alerts::showing(cx));
        assert_eq!(shown.len(), before + 1, "{call}: one alert");
        let Some((_, vizdaw_gpui::alerts::Showing::Alert(_, alert))) = shown.last() else {
            panic!("{call}: {shown:?}");
        };
        assert_eq!(alert.title, "Preset Failed");
        assert_eq!(alert.message, "Gain did not take it.");
        let face = w.element("button", "Preset");
        assert_eq!(face.value.as_deref(), Some("Unity"), "{call}");
    }
}

#[gpui::test]
fn a_long_name_is_cut_and_a_long_list_scrolls(cx: &mut TestAppContext) {
    let long = "A Long Name ".repeat(9)[..100].to_owned();
    let mut names = vec![long.clone()];
    names.extend((1..200).map(|i| format!("Mine {i}")));
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let f = panel_fake(PanelKind::Limiter);
    presets(&f, &names, Some((PresetFrom::Yours, &long)));
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    let (width, height) = PanelKind::Limiter.content();
    w.cx.simulate_resize(gpui::size(px(width as f32), px(height as f32)));
    let face = w.element("button", "Preset");
    assert_eq!(face.value.as_deref(), Some(long.as_str()), "told in full");
    let switch = w.element("radiogroup", "View").bounds;
    assert!(face.bounds.right() <= switch.left(), "{face:?} {switch:?}");
    assert!(switch.right() <= px(width as f32 - 8.), "{switch:?}");
    w.click("button", "Preset");
    let h = w.handle.downcast::<PluginWindowView>().unwrap();
    let shown = |w: &mut Win, label: &str| {
        let e = w.element("menuitem", label);
        h.read_with(&w.cx, |v, _| v.registry().borrow().visible_part(&e))
            .unwrap()
    };
    let row = w.element("menuitem", &long).bounds;
    assert!(row.size.width <= px(320.), "{row:?}");
    assert!(row.right() <= px(width as f32), "{row:?}");
    assert!(shown(&mut w, "Mine 199").is_none());
    let last = "Show Presets Folder";
    assert!(shown(&mut w, last).is_none());
    for _ in 0..400 {
        w.cx.simulate_event(gpui::ScrollEvent {
            position: row.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-40.))),
            ..Default::default()
        });
    }
    assert!(shown(&mut w, last).is_some());
}

/// Of a long list only the rows in view are made; every row is in its
/// place all the same.
#[gpui::test]
fn two_thousand_presets_scroll_and_load(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..2000).map(|i| format!("Mine {i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let f = fake();
    presets(&f, &names, Some((PresetFrom::Yours, "Mine 1500")));
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    w.click("button", "Preset");
    let rows = menu_rows(&mut w);
    let own = &rows[2..2002];
    assert!(own.iter().map(|e| e.label.as_str()).eq(names));
    for two in own.windows(2) {
        let (a, b) = (two[0].bounds, two[1].bounds);
        assert!((a.bottom() - b.top()).abs() < px(0.1), "{a:?} {b:?}");
        assert!((a.size.height - b.size.height).abs() < px(0.1));
        assert_eq!((a.left(), a.right()), (b.left(), b.right()));
    }
    // It opens at the one that is loaded.
    let now = &own[1500];
    assert!(now.selected);
    let h = w.handle.downcast::<PluginWindowView>().unwrap();
    let shown = |w: &Win, e: &Element| {
        h.read_with(&w.cx, |v, _| v.registry().borrow().visible_part(e))
            .unwrap()
    };
    assert_eq!(shown(&w, now), Some(now.bounds));
    let at = now.bounds.center();
    w.cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(9000.))),
        ..Default::default()
    });
    let rows = menu_rows(&mut w);
    let (i, pick) = (rows.iter().enumerate())
        .find(|(_, e)| e.bounds.contains(&at))
        .unwrap();
    assert!((1000..1400).contains(&i), "{i}");
    w.cx.simulate_click(at, Modifiers::none());
    w.cx.run_until_parked();
    let load = format!("preset_load slot=10 name={} ", pick.label);
    let calls = preset_calls(&s);
    assert!(calls.iter().any(|c| c.starts_with(&load)), "{load}");
}

/// The submenus go by the row's mark, stay open when the list changes, and
/// close with the menu.
#[gpui::test]
fn save_rename_and_delete_ask(cx: &mut TestAppContext) {
    use vizdaw_gpui::plugin_windows::PresetAsk;
    let f = fake();
    presets(&f, &["Bass", "Lead"], None);
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    let asked = |s: &mut Setup| {
        s.app
            .read_with(&s.cx, |a, _| a.plugin_windows().preset_asks().to_vec())
    };
    w.click("button", "Preset");
    w.click("menuitem", "Save Preset\u{2026}");
    for name in ["Rename", "Delete"] {
        w.click("button", "Preset");
        assert_eq!(menu_rows(&mut w).len(), 8, "{name}: no submenu yet");
        w.click("menuitem", name);
        assert_eq!(menu_rows(&mut w).len(), 10, "{name}");
        // The submenu's rows come after the menu's.
        let last = menu_rows(&mut w).pop().unwrap();
        assert_eq!(last.label, "Lead");
        w.cx.simulate_click(last.bounds.center(), Modifiers::none());
        assert!(menu_rows(&mut w).is_empty(), "{name}: closed");
    }
    let doc = s.doc();
    let lead = || OwnPresetRow {
        name: "Lead".into(),
        mark: "mark1".into(),
    };
    assert_eq!(
        asked(&mut s),
        [
            (doc, 10, PresetAsk::Save),
            (doc, 10, PresetAsk::Rename(lead())),
            (doc, 10, PresetAsk::Delete(lead())),
        ]
    );
    assert!(!preset_calls(&s).iter().any(|c| c.contains("name=")));
}

#[gpui::test]
fn the_menu_shows_the_presets_folder(cx: &mut TestAppContext) {
    #[derive(Default)]
    struct Reveals(std::sync::Mutex<Vec<String>>);
    impl vizdaw_app::plugin_manager::Revealer for Reveals {
        fn reveal(&self, path: &str) {
            self.0.lock().unwrap().push(path.to_owned());
        }
    }
    let f = fake();
    presets(&f, &[], None);
    let mut s = setup(cx, f);
    let shown = std::sync::Arc::new(Reveals::default());
    let to = shown.clone();
    s.app.update(&mut s.cx, |a, _| a.plugin_revealer = to);
    let mut w = open(&mut s, Subject::Plugin(10));
    w.click("button", "Preset");
    // None of the user's: nothing to rename or delete.
    for name in ["Rename", "Delete"] {
        assert!(!w.element("menuitem", name).enabled);
    }
    w.click("menuitem", "Show Presets Folder");
    assert_eq!(*shown.0.lock().unwrap(), ["/presets/slot 10"]);
}

/// The open menu, the header and the grey face are painted in the colours
/// of the theme, also when it changes while the menu is open.
#[gpui::test]
fn the_preset_menu_follows_the_theme(cx: &mut TestAppContext) {
    let f = fake();
    presets(&f, &["Bass"], Some((PresetFrom::Yours, "Bass")));
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    w.click("button", "Preset");
    let painted = |w: &mut Win, at: gpui::Bounds<gpui::Pixels>, colour: u32| {
        w.cx.update(|window, _| {
            let at = at.scale(window.scale_factor());
            let want = gpui::Background::from(gpui::rgb(colour));
            let quads = window.painted_quads();
            quads
                .iter()
                .any(|q| q.background == want && at.intersect(&q.bounds) == at)
        })
    };
    for theme in vizdaw_app::theme::themes() {
        s.app.update(&mut s.cx, |a, cx| a.set_theme(&theme.id, cx));
        let face = w.element("button", "Preset").bounds;
        let row = w.element("menuitem", "Bass").bounds;
        assert!(w.element("menuitem", "Bass").selected);
        let t = &theme.surface;
        assert!(painted(&mut w, face, t.raised.rgb), "{} face", theme.id);
        assert!(painted(&mut w, face, t.panel.rgb), "{} header", theme.id);
        assert!(painted(&mut w, row, t.inset.rgb), "{} menu", theme.id);
    }
}

/// Insert 10 has the user's presets `yours` and an editor of this size.
fn with_editor(yours: &[&str], width: u32, height: u32) -> FakeSession {
    let f = fake();
    let own = yours.iter().enumerate().map(|(i, name)| OwnPresetRow {
        name: (*name).into(),
        mark: format!("mark{i}"),
    });
    f.set_preset_row(
        10,
        PluginPresetsRow {
            yours: own.collect(),
            offered: true,
            ..Default::default()
        },
    );
    f.set_editor(
        10,
        Some(EditorSize {
            width,
            height,
            resizable: false,
        }),
    );
    f
}

/// Where no submenu has room beside the menu, the pointer goes past Rename
/// to Delete without opening it, and Delete's list says what it does.
#[gpui::test]
fn the_way_down_to_delete_opens_nothing(cx: &mut TestAppContext) {
    use vizdaw_gpui::plugin_windows::PresetAsk;
    let few: Vec<String> = (0..3).map(|i| format!("Slow glass pad {i}")).collect();
    let many: Vec<String> = (0..30).map(|i| format!("Slow glass pad {i}")).collect();
    let long = vec!["Slow glass pad with a long name ".repeat(3), "Low".into()];
    for (yours, width, height) in [(few, 300, 240), (many, 300, 240), (long, 400, 420)] {
        let how = format!("{} at {width} x {height}", yours.len());
        let names: Vec<&str> = yours.iter().map(String::as_str).collect();
        let mut s = setup(cx, with_editor(&names, width.min(200), 100));
        let mut w = open(&mut s, Subject::Plugin(10));
        w.cx.simulate_resize(gpui::size(px(width as f32), px(height as f32)));
        w.click("button", "Preset");
        let menu = menu_rows(&mut w).len();
        let x = w.element("menuitem", "Rename").bounds.center().x;
        for _ in 0..60 {
            w.cx.simulate_event(gpui::ScrollEvent {
                position: point(x, px(80.)),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-40.))),
                ..Default::default()
            });
        }
        let from = w.element("menuitem", "Save Preset\u{2026}").bounds.center();
        let to = w.element("menuitem", "Delete").bounds.center();
        let mut y = from.y;
        while y < to.y {
            w.cx.simulate_mouse_move(point(x, y), None, Modifiers::none());
            assert_eq!(menu_rows(&mut w).len(), menu, "{how}: opened at {y}");
            y += px(4.);
        }
        w.cx.simulate_mouse_move(to, None, Modifiers::none());
        assert_eq!(menu_rows(&mut w).len(), menu, "{how}: over Delete");
        w.cx.simulate_click(to, Modifiers::none());
        let rows = menu_rows(&mut w);
        assert_eq!(rows.len(), menu + yours.len(), "{how}: Delete's list");
        let title = w.element("text", "Delete").bounds;
        assert!(title.bottom() <= rows[menu].bounds.top(), "{how}");
        assert!(w.find("text", "Rename").is_none());
        let first = rows[menu].bounds.center();
        w.cx.simulate_click(first, Modifiers::none());
        w.cx.run_until_parked();
        let asked = s
            .app
            .read_with(&s.cx, |a, _| a.plugin_windows().preset_asks().to_vec());
        let own = OwnPresetRow {
            name: yours[0].clone(),
            mark: "mark0".into(),
        };
        assert_eq!(asked, [(s.doc(), 10, PresetAsk::Delete(own))], "{how}");
    }
}

/// A double click on Rename or Delete opens its list and picks nothing in
/// it, also where the list has to open under the pointer.
#[gpui::test]
fn a_double_click_on_delete_picks_no_preset(cx: &mut TestAppContext) {
    for count in [3, 100] {
        for label in ["Rename", "Delete"] {
            let yours: Vec<String> = (0..count).map(|i| format!("Slow glass pad {i}")).collect();
            let names: Vec<&str> = yours.iter().map(String::as_str).collect();
            let mut s = setup(cx, with_editor(&names, 200, 100));
            let mut w = open(&mut s, Subject::Plugin(10));
            w.cx.simulate_resize(gpui::size(px(300.), px(240.)));
            w.click("button", "Preset");
            let menu = menu_rows(&mut w).len();
            let x = w.element("menuitem", label).bounds.center().x;
            w.cx.simulate_event(gpui::ScrollEvent {
                position: point(x, px(80.)),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-90000.))),
                ..Default::default()
            });
            let at = w.element("menuitem", label).bounds.center();
            w.cx.simulate_mouse_move(at, None, Modifiers::none());
            for click_count in [1, 2] {
                w.cx.simulate_event(gpui::MouseDownEvent {
                    position: at,
                    modifiers: Modifiers::none(),
                    button: gpui::MouseButton::Left,
                    click_count,
                    first_mouse: false,
                });
                w.cx.simulate_event(gpui::MouseUpEvent {
                    position: at,
                    modifiers: Modifiers::none(),
                    button: gpui::MouseButton::Left,
                    click_count,
                });
                w.cx.run_until_parked();
            }
            let asked = s
                .app
                .read_with(&s.cx, |a, _| a.plugin_windows().preset_asks().to_vec());
            assert!(asked.is_empty(), "{label} of {count}: {asked:?}");
            let rows = menu_rows(&mut w).len();
            assert_eq!(rows, menu + count, "{label} of {count}: its list shows");
        }
    }
}

/// How many boxes the window paints more once the pointer has rested at
/// `at`: a help tip's.
fn tip_at(w: &mut Win, at: gpui::Point<gpui::Pixels>) -> Option<gpui::Size<gpui::Pixels>> {
    let ground = |w: &mut Win| {
        w.cx.run_until_parked();
        w.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scale = window.scale_factor();
            let quads = window.painted_quads();
            let all: Vec<_> = (quads.iter())
                .map(|q| q.bounds.map(|v| px(v.0 / scale)))
                .collect();
            all
        })
    };
    w.cx.simulate_mouse_move(at, None, Modifiers::none());
    let before = ground(w);
    w.cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    let after = ground(w);
    after
        .into_iter()
        .find(|q| !before.contains(q))
        .map(|q| q.size)
}

#[gpui::test]
fn a_cut_name_and_a_grey_button_have_a_help_tip(cx: &mut TestAppContext) {
    let long = "A Long Name ".repeat(9)[..100].to_owned();
    let f = panel_fake(PanelKind::Limiter);
    let now = Some((PresetFrom::Yours, long.as_str()));
    presets(&f, &[&long, "Short"], now);
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    let (width, height) = PanelKind::Limiter.content();
    w.cx.simulate_resize(gpui::size(px(width as f32), px(height as f32)));
    let button = w.element("button", "Preset").bounds.center();
    // A line of 100 letters is broken in the tip.
    let tip = tip_at(&mut w, button).expect("the button's");
    assert!(tip.height > px(30.), "{tip:?}");
    w.click("button", "Preset");
    let row = w.element("menuitem", &long).bounds.center();
    let tip = tip_at(&mut w, row).expect("the row's");
    assert!(tip.height > px(30.), "{tip:?}");
    let row = w.element("menuitem", "Short").bounds.center();
    assert_eq!(tip_at(&mut w, row), None, "it is not cut");

    let f = fake();
    presets(&f, &["Short"], Some((PresetFrom::Yours, "Short")));
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    let button = w.element("button", "Preset").bounds.center();
    assert_eq!(tip_at(&mut w, button), None, "it is not cut");

    let f = fake();
    f.set_preset_row(
        10,
        PluginPresetsRow {
            off_reason: Some("Gain is not running: it was turned off.".into()),
            offered: true,
            ..Default::default()
        },
    );
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    let button = w.element("button", "Preset").bounds.center();
    assert!(tip_at(&mut w, button).is_some(), "why it is grey");
}

/// A load that takes a while says so on the button; the open menu loads
/// and saves nothing until it has ended.
#[gpui::test]
fn a_slow_load_says_so(cx: &mut TestAppContext) {
    use std::time::Duration;
    let f = fake();
    presets(&f, &["Bass"], Some((PresetFrom::Factory, "Unity")));
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    let wait = Some(Duration::from_secs(2));
    s.cx.update(|_, cx| plugin_windows::set_preset_delay(wait, cx));
    let face = |w: &mut Win| w.element("button", "Preset").value.unwrap();
    w.click("button", "Preset");
    w.click("menuitem", "Bass");
    w.cx.executor().advance_clock(Duration::from_millis(400));
    assert_eq!(face(&mut w), "Unity", "a short wait is not worth a word");
    w.click("button", "Preset");
    let off = |w: &mut Win| -> Vec<String> {
        let mut rows = menu_rows(w);
        rows.retain(|e| !e.enabled);
        rows.into_iter().map(|e| e.label).collect()
    };
    let waiting = ["Unity", "Minus Six", "Bass", "Save Preset\u{2026}"];
    assert_eq!(off(&mut w), waiting);
    w.cx.executor().advance_clock(Duration::from_millis(200));
    assert_eq!(face(&mut w), "Loading\u{2026}");
    assert_eq!(off(&mut w), waiting);
    w.cx.executor().advance_clock(Duration::from_millis(1500));
    assert_eq!(face(&mut w), "Unity");
    assert!(off(&mut w).is_empty());
    assert!(preset_calls(&s).contains(&"preset_finish slot=10".into()));
}

/// The notes tell something: they are no grey rows, and read in every
/// theme.
#[gpui::test]
fn the_notes_are_text(cx: &mut TestAppContext) {
    use vizdaw_gpui::appearance::contrast;
    let f = fake();
    f.set_preset_row(
        10,
        PluginPresetsRow {
            unreadable: 2,
            offered: true,
            ..Default::default()
        },
    );
    let mut s = setup(cx, f);
    let mut w = open(&mut s, Subject::Plugin(10));
    w.click("button", "Preset");
    w.element("text", "2 presets could not be read");
    assert!(menu_rows(&mut w).iter().all(|e| !e.label.contains("read")));
    for t in vizdaw_app::theme::themes() {
        let reads = contrast(t.text.secondary.rgb, t.surface.inset.rgb);
        assert!(reads >= 4.5, "{}: {reads}", t.id);
    }
}

#[gpui::test]
fn a_choice_row_is_a_menu_and_each_pick_is_one_undo_step(cx: &mut TestAppContext) {
    let mut s = setup(cx, builtin_fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    assert!(w.find("slider", "Mode").is_none(), "a choice is no slider");
    assert_eq!(w.element("button", "Mode").value.as_deref(), Some("B"));
    w.click("button", "Mode");
    for name in ["A", "B", "C"] {
        assert!(w.find("menuitem", name).is_some(), "{name}");
    }
    s.fake.clear_gestures();
    w.click("menuitem", "C");
    let mode = AutomationTargetRow::PluginParam { slot: 10, param: 3 };
    let phases: Vec<GesturePhaseRow> = s
        .fake
        .gestures()
        .into_iter()
        .filter(|g| g.0 == mode)
        .map(|g| g.1)
        .collect();
    assert_eq!(
        phases,
        [
            GesturePhaseRow::Touch { value: Some(1.0) },
            GesturePhaseRow::Value { value: 1.0 },
            GesturePhaseRow::Release,
        ],
        "one click, one undo step"
    );
    assert!(w.find("menuitem", "A").is_none(), "the pick closes it");
}

/// Insert 10 is the built-in `kind` at its defaults.
fn panel_fake(kind: PanelKind) -> FakeSession {
    let f = mixer_fake();
    let (row, params) = builtin_slot(10, kind.id());
    f.edit_mixer(|m| m.strips[0].inserts = vec![row]);
    f.set_params(10, params);
    f
}

fn target(param: u64) -> AutomationTargetRow {
    AutomationTargetRow::PluginParam { slot: 10, param }
}

/// The gestures sent since the last look, by parameter: how many touches,
/// values and releases.
fn gestures(s: &Setup) -> std::collections::BTreeMap<u64, [usize; 3]> {
    let mut all = std::collections::BTreeMap::new();
    for g in s.fake.gestures() {
        let AutomationTargetRow::PluginParam { param, .. } = g.0 else {
            continue;
        };
        let n: &mut [usize; 3] = all.entry(param).or_default();
        n[match g.1 {
            GesturePhaseRow::Touch { .. } => 0,
            GesturePhaseRow::Value { .. } => 1,
            _ => 2,
        }] += 1;
    }
    all
}

/// Every parameter of every built-in has its control on the panel, inside
/// the window, in each of the six themes; a theme picked while the window
/// is open restyles it.
#[gpui::test]
fn each_panel_holds_every_parameter_in_every_theme(cx: &mut TestAppContext) {
    for kind in PanelKind::ALL {
        let (_, params) = builtin_slot(10, kind.id());
        let mut s = setup(cx, panel_fake(kind));
        let mut w = open(&mut s, Subject::Plugin(10));
        let (width, height) = kind.content();
        for theme in vizdaw_app::theme::themes() {
            s.app.update(&mut s.cx, |a, cx| a.set_theme(&theme.id, cx));
            let all = w.elements();
            for p in &params {
                let of: Vec<&Element> = all.iter().filter(|e| e.label == p.name).collect();
                assert!(!of.is_empty(), "{kind:?} {}: no {}", theme.id, p.name);
                for e in of {
                    let (from, to) = (e.bounds.origin, e.bounds.bottom_right());
                    assert!(
                        from.x >= px(0.)
                            && from.y >= px(37.)
                            && to.x <= px(width as f32)
                            && to.y <= px(height as f32),
                        "{kind:?} {}: {} at {:?}",
                        theme.id,
                        p.name,
                        e.bounds
                    );
                }
            }
        }
    }
}

#[gpui::test]
fn a_panel_knob_drags_resets_and_steps(cx: &mut TestAppContext) {
    let mut s = setup(cx, panel_fake(PanelKind::Compressor));
    let mut w = open(&mut s, Subject::Plugin(10));
    let knob = w.element("slider", "Threshold");
    assert_eq!(knob.value.as_deref(), Some("-20.0 dB"));
    let at = knob.bounds.center();
    s.fake.clear_gestures();
    // A press alone changes nothing.
    w.cx.simulate_click(at, Modifiers::none());
    assert!(gestures(&s).is_empty());
    // 50 points of the 200: a quarter of 60 dB.
    w.cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
    for i in 1..=5 {
        let to = point(at.x, at.y + px(10. * i as f32));
        w.cx.simulate_mouse_move(to, gpui::MouseButton::Left, Modifiers::none());
    }
    w.cx.simulate_mouse_up(
        point(at.x, at.y + px(50.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    assert_eq!(gestures(&s)[&1], [1, 5, 1], "one undo step");
    let last = s.fake.gestures().into_iter().rev().find_map(|g| match g.1 {
        GesturePhaseRow::Value { value } => Some(value),
        _ => None,
    });
    assert!(
        (last.unwrap() - (40. / 60. - 0.25)).abs() < 1e-6,
        "{last:?}"
    );
    // The arrow keys step the focused knob, each its own undo step.
    s.fake.clear_gestures();
    w.cx.simulate_keystrokes("up shift-down");
    assert_eq!(gestures(&s)[&1], [2, 2, 2]);
    // A double-click: the default.
    s.fake.clear_gestures();
    w.cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    assert_eq!(gestures(&s)[&1], [1, 1, 1]);
}

/// A band's handle moves its frequency and gain in one drag; a drag along
/// one direction leaves the other parameter alone.
#[gpui::test]
fn an_eq_handle_drags_what_it_moves_along(cx: &mut TestAppContext) {
    let mut s = setup(cx, panel_fake(PanelKind::ChannelEq));
    let mut w = open(&mut s, Subject::Plugin(10));
    let (width, height) = PanelKind::ChannelEq.content();
    w.cx.simulate_resize(gpui::size(px(width as f32), px(height as f32)));
    assert!(!w.element("slider", "High-Pass handle").enabled, "off");
    let at = w.element("slider", "Mid handle").bounds.center();
    s.fake.clear_gestures();
    w.cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
    w.cx.simulate_mouse_move(
        point(at.x + px(40.), at.y),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    assert_eq!(gestures(&s).keys().copied().collect::<Vec<_>>(), [11]);
    let to = point(at.x + px(40.), at.y - px(30.));
    w.cx.simulate_mouse_move(to, gpui::MouseButton::Left, Modifiers::none());
    w.cx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
    let sent = gestures(&s);
    assert_eq!(sent[&11], [1, 2, 1]);
    assert_eq!(sent[&12], [1, 1, 1]);
    assert!(w.element("button", "Mid").selected, "its band is chosen");
}

#[gpui::test]
fn the_switch_shows_the_list_and_is_kept(cx: &mut TestAppContext) {
    let mut s = setup(cx, panel_fake(PanelKind::Limiter));
    let mut w = open(&mut s, Subject::Plugin(10));
    assert!(w.element("radio", "Panel").selected);
    assert!(w.find("slider", "Ceiling handle").is_some());
    w.click("radio", "List");
    assert!(w.element("radio", "List").selected);
    assert!(w.find("slider", "Ceiling handle").is_none());
    assert!(w.find("slider", "Ceiling").is_some(), "its row");
    assert!(!s.app.read_with(&s.cx, |a, _| a.plugins.show_panels()));
    // A plug-in that is not a built-in has no switch.
    let mut s = setup(cx, fake());
    let mut w = open(&mut s, Subject::Plugin(10));
    assert!(w.find("radio", "Panel").is_none());
}

/// Gain Reduction moves, and a value set elsewhere lands, with no change
/// of the document to say so.
#[gpui::test]
fn the_tick_follows_a_builtins_values(cx: &mut TestAppContext) {
    let mut s = setup(cx, panel_fake(PanelKind::Compressor));
    let mut w = open(&mut s, Subject::Plugin(10));
    let (_, mut params) = builtin_slot(10, "compressor");
    params[0].value = -31.;
    params[10].value = -6.5;
    s.fake.set_params(10, params);
    s.cx.update(|_, cx| plugin_windows::tick(cx));
    assert_eq!(
        w.element("slider", "Gain Reduction").value.as_deref(),
        Some("-6.5 dB, read-only")
    );
    assert_eq!(
        w.element("slider", "Threshold").value.as_deref(),
        Some("-31.0 dB")
    );
}

#[gpui::test]
fn a_switch_and_a_choice_on_a_panel_are_one_step_each(cx: &mut TestAppContext) {
    let mut s = setup(cx, panel_fake(PanelKind::Delay));
    let mut w = open(&mut s, Subject::Plugin(10));
    s.fake.clear_gestures();
    w.click("checkbox", "Ping-Pong");
    w.click("radio", "1/8 dotted");
    let sent = gestures(&s);
    assert_eq!((sent[&6], sent[&2]), ([1, 1, 1], [1, 1, 1]));
    assert!(s.fake.gestures().iter().any(|g| g.0 == target(2)));
}

// Pictures.

/// Each picture's name, the session it shows, and what is clicked first.
fn scenes() -> Vec<(&'static str, FakeSession, &'static [&'static str])> {
    const COMPRESSOR: [&str; 5] = [
        "Gentle Bus",
        "Vocal",
        "Drum Smash",
        "Bass Glue",
        "Sidechain Pump",
    ];
    const YOURS: [&str; 3] = ["Bass, finger style", "Bass, pick", "Vocal, close mic"];
    let row = |factory: &[&str], yours: &[&str], current: Option<&str>| PluginPresetsRow {
        factory: factory.iter().map(|n| (*n).into()).collect(),
        yours: (yours.iter())
            .map(|n| OwnPresetRow {
                name: (*n).into(),
                mark: (*n).into(),
            })
            .collect(),
        current: current.map(|name| CurrentPreset {
            from: PresetFrom::Yours,
            name: name.into(),
        }),
        offered: true,
        ..Default::default()
    };
    // A plug-in with a view of its own.
    let keys = |width, height, row: PluginPresetsRow| {
        let f = mixer_fake();
        f.edit_mixer(|m| m.strips[0].inserts = vec![slot_row(10, "Example Keys")]);
        f.set_editor(
            10,
            Some(EditorSize {
                width,
                height,
                resizable: false,
            }),
        );
        f.set_preset_row(10, row);
        f
    };
    let effect = |row: PluginPresetsRow| {
        let f = panel_fake(PanelKind::Compressor);
        f.set_preset_row(10, row);
        f
    };
    let long: String = "Bass, finger style with the tone rolled off and the old strings on it "
        .repeat(2)
        .chars()
        .take(100)
        .collect();
    let missing = keys(
        300,
        200,
        PluginPresetsRow {
            off_reason: Some("Example Keys is not running: Not installed.".into()),
            ..row(&[], &YOURS, None)
        },
    );
    missing.edit_mixer(|m| {
        m.strips[0].inserts[0].status = SlotStatus::Placeholder {
            reason: "Not installed".into(),
        }
    });
    let now = Some(YOURS[0]);
    let own = ["Slow glass pad", "Tape choir", "Low bells"];
    vec![
        ("effect", effect(row(&COMPRESSOR, &YOURS, now)), &["Preset"]),
        (
            "plugin",
            keys(560, 300, row(&[], &own, Some(own[0]))),
            &["Preset"],
        ),
        (
            "cut",
            effect(row(&COMPRESSOR, &[&long, "Bass, pick"], Some(&long))),
            &["Preset"],
        ),
        (
            "cut-closed",
            effect(row(&COMPRESSOR, &[&long], Some(&long))),
            &[],
        ),
        ("grey", missing, &[]),
        (
            "plugin-rename",
            keys(560, 300, row(&[], &own, Some(own[0]))),
            &["Preset", "Rename"],
        ),
        (
            "smallest-delete",
            keys(200, 100, row(&[], &own, Some(own[0]))),
            &["Preset", "Delete"],
        ),
        (
            "notes",
            keys(
                560,
                300,
                PluginPresetsRow {
                    unreadable: 2,
                    more: true,
                    ..row(&[], &own, None)
                },
            ),
            &["Preset"],
        ),
    ]
}

#[test]
fn the_preset_menu_is_painted_in_all_six_themes() {
    paint(std::sync::Arc::new(Blocks::new()), |shot| {
        let at = |v: gpui::Pixels| (f32::from(v) * shot.scale) as u32;
        let pixel = |x: gpui::Pixels, y: gpui::Pixels| {
            let p = shot.image.get_pixel(at(x), at(y));
            p.0[..3].iter().fold(0, |n, c| (n << 8) | u32::from(*c))
        };
        // Near enough: the blending may round.
        let near = |a: u32, b: u32| {
            (0..3).all(|c| {
                let part = |v: u32| ((v >> (8 * c)) & 0xff) as i32;
                (part(a) - part(b)).abs() <= 3
            })
        };
        let has = |b: gpui::Bounds<gpui::Pixels>, colour: u32| {
            (at(b.top())..at(b.bottom()))
                .flat_map(|y| (at(b.left())..at(b.right())).map(move |x| (x, y)))
                .any(|(x, y)| {
                    let p = shot.image.get_pixel(x, y);
                    let p = p.0[..3].iter().fold(0, |n, c| (n << 8) | u32::from(*c));
                    near(p, colour)
                })
        };
        let of = |role: &str, label: &str| {
            let found = (shot.elements.iter()).find(|e| e.role == role && e.label == label);
            found.unwrap_or_else(|| panic!("no {label}")).bounds
        };
        let t = shot.theme;
        let about = format!("{} {}", shot.scene, t.id);
        let face = of("button", "Preset");
        // The button's left edge, half way down.
        let middle = point(face.left() - px(1.), face.center().y);
        let edge = gpui::Bounds::new(middle, gpui::size(px(3.), px(2.)));
        // Its ground, over its words.
        let ground = pixel(face.center().x, face.top() + px(2.));
        match shot.scene {
            "effect" => {
                let slot = |label| {
                    let mut b = of("menuitem", label);
                    b.origin.x += px(12.);
                    b.size.width = px(12.);
                    b
                };
                let ink = t.text.primary.rgb;
                assert!(has(slot("Bass, finger style"), ink), "{about}: the tick");
                assert!(!has(slot("Bass, pick"), ink), "{about}: no tick");
            }
            // The menu leaves the button free here.
            "plugin" => {
                assert!(has(edge, t.accent.accent.rgb), "{about}: the open ring");
            }
            "cut-closed" => {
                assert!(!has(edge, t.accent.accent.rgb), "{about}: no ring");
                assert!(near(ground, t.surface.raised.rgb), "{about}");
            }
            "grey" => {
                let faint = composite(t.surface.raised.rgb, 0.45, t.surface.panel.rgb);
                assert!(near(ground, faint), "{about}: {ground:06x} {faint:06x}");
            }
            "notes" => {
                let note = of("text", "2 presets could not be read");
                assert!(has(note, t.text.secondary.rgb), "{about}: the note");
            }
            _ => {}
        }
    });
}

/// Typefaces whose every letter is a block, to see what is written where.
struct Blocks(gpui::NoopTextSystem);

impl Blocks {
    fn new() -> Self {
        Blocks(gpui::NoopTextSystem::new())
    }
}

impl gpui::PlatformTextSystem for Blocks {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui::Result<()> {
        self.0.add_fonts(fonts)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.0.all_font_names()
    }
    fn font_id(&self, font: &gpui::Font) -> gpui::Result<gpui::FontId> {
        self.0.font_id(font)
    }
    fn font_metrics(&self, font: gpui::FontId) -> gpui::FontMetrics {
        self.0.font_metrics(font)
    }
    fn typographic_bounds(
        &self,
        font: gpui::FontId,
        glyph: gpui::GlyphId,
    ) -> gpui::Result<gpui::Bounds<f32>> {
        self.0.typographic_bounds(font, glyph)
    }
    fn advance(&self, font: gpui::FontId, glyph: gpui::GlyphId) -> gpui::Result<gpui::Size<f32>> {
        self.0.advance(font, glyph)
    }
    fn glyph_for_char(&self, font: gpui::FontId, ch: char) -> Option<gpui::GlyphId> {
        self.0.glyph_for_char(font, ch)
    }
    fn glyph_raster_bounds(
        &self,
        _: &gpui::RenderGlyphParams,
    ) -> gpui::Result<gpui::Bounds<gpui::DevicePixels>> {
        let d = gpui::DevicePixels;
        Ok(gpui::Bounds::new(
            point(d(0), d(-6)),
            gpui::size(d(5), d(6)),
        ))
    }
    fn rasterize_glyph(
        &self,
        _: &gpui::RenderGlyphParams,
        bounds: gpui::Bounds<gpui::DevicePixels>,
    ) -> gpui::Result<(gpui::Size<gpui::DevicePixels>, Vec<u8>)> {
        let n = bounds.size.width.0 * bounds.size.height.0;
        Ok((bounds.size, vec![255; n as usize]))
    }
    fn layout_line(
        &self,
        text: &str,
        size: gpui::Pixels,
        runs: &[gpui::FontRun],
    ) -> gpui::LineLayout {
        self.0.layout_line(text, size, runs)
    }
    fn recommended_rendering_mode(
        &self,
        font: gpui::FontId,
        size: gpui::Pixels,
    ) -> gpui::TextRenderingMode {
        self.0.recommended_rendering_mode(font, size)
    }
}

/// One picture: a scene in a theme, and what is where in it.
pub struct Shot<'a> {
    pub scene: &'a str,
    pub theme: &'a vizdaw_app::theme::Theme,
    pub image: &'a image::RgbaImage,
    pub elements: &'a [Element],
    /// The picture's pixels to a point.
    pub scale: f32,
}

/// Draws each scene in each theme with the typefaces of `text`, and gives
/// each picture to `keep`.
pub fn paint(text: std::sync::Arc<dyn gpui::PlatformTextSystem>, keep: impl Fn(Shot)) {
    use std::sync::Arc;
    use vizdaw_app::DocumentStore;
    for (name, session, clicks) in scenes() {
        let session = Arc::new(session);
        let mut cx = gpui::HeadlessAppContext::with_platform(text.clone(), Arc::new(()), || {
            Ok(gpui_platform::current_headless_renderer().ok().flatten())
        });
        let store = DocumentStore::new(
            Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
            Box::new(move || Ok(session.clone())),
            Box::new(|_| Ok(Arc::new(mixer_fake()))),
        );
        let (app, handle) = cx.update(|cx| {
            let app = vizdaw_gpui::install(store, cx);
            let window = vizdaw_gpui::new_demo(cx).expect("a demo window");
            let doc = window.read_with(cx, |v, _| v.doc()).unwrap();
            let handle = plugin_windows::show_plugin_window(doc, 10, cx).expect("a window");
            (app, handle)
        });
        cx.run_until_parked();
        // The test platform resizes a window without telling it.
        cx.update(|cx| handle.update(cx, |_, w, cx| w.bounds_changed(cx)))
            .unwrap();
        let view = handle.downcast::<PluginWindowView>().unwrap();
        let find = |cx: &gpui::App, label: &str| {
            let all = view
                .read_with(cx, |v, _| v.registry().borrow().elements().to_vec())
                .unwrap();
            all.into_iter()
                .find(|e| e.label == label)
                .unwrap_or_else(|| panic!("{name}: no {label}"))
        };
        for label in clicks {
            cx.run_until_parked();
            cx.update(|cx| {
                let position = find(cx, label).bounds.center();
                let (button, click_count) = (gpui::MouseButton::Left, 1);
                let modifiers = Modifiers::none();
                let down = gpui::MouseDownEvent {
                    button,
                    position,
                    modifiers,
                    click_count,
                    first_mouse: false,
                };
                let up = gpui::MouseUpEvent {
                    button,
                    position,
                    modifiers,
                    click_count,
                };
                handle
                    .update(cx, |_, w, cx| {
                        w.draw(cx).clear(cx);
                        w.dispatch_event(gpui::PlatformInput::MouseDown(down), cx);
                        w.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
                    })
                    .unwrap();
            });
        }
        cx.run_until_parked();
        for theme in vizdaw_app::theme::themes() {
            let (shot, heading, elements, width) = cx.update(|cx| {
                app.update(cx, |a, cx| a.set_theme(&theme.id, cx));
                let shot = handle
                    .update(cx, |_, w, cx| {
                        vizdaw_gpui::legend::prepare(w);
                        w.refresh();
                        w.draw(cx).clear(cx);
                        (w.render_to_image().ok(), w.viewport_size().width)
                    })
                    .unwrap();
                let heading = clicks.first().map(|_| find(cx, "Yours").bounds);
                let elements = view.read_with(cx, |v, _| v.registry().borrow().elements().to_vec());
                (shot.0, heading, elements.unwrap(), shot.1)
            });
            let Some(image) = shot else {
                // No offscreen renderer here.
                return;
            };
            keep(Shot {
                scene: name,
                theme,
                image: &image,
                elements: &elements,
                scale: image.width() as f32 / f32::from(width),
            });
            // The menu's ground, left of a heading's words.
            if let Some(heading) = heading {
                let scale = image.width() as f32 / f32::from(width);
                let at = |v: gpui::Pixels| (f32::from(v) * scale) as u32;
                let p = image.get_pixel(at(heading.left() + px(4.)), at(heading.center().y));
                let got = p.0[..3].iter().fold(0, |n, c| (n << 8) | u32::from(*c));
                assert_eq!(got, theme.surface.inset.rgb, "{name} {}", theme.id);
            }
        }
    }
}
