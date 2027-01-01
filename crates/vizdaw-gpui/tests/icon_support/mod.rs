//! The scenes of the icon tests (slice 10s): each opens one part of the
//! app that draws icons, through GPUI's test platform over the scripted
//! session and core. So nothing a scene shows comes from the machine (its
//! MIDI ports, audio devices, plug-ins, home folder or clock), and the
//! document windows have no menu bar, which macOS draws outside them.

#![allow(dead_code)]

#[path = "../mixer_support/mod.rs"]
mod mixer_support;

use std::sync::Arc;
use std::time::Duration;

use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, WindowHandle, px, size};
use serde_json::json;
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, PaneView};
use vizdaw_app::select_modify::model::{DroppedAxis, ModifyRequest};
use vizdaw_app::select_modify::{ModifyConfig, PanelTask};
use vizdaw_app::testing::{
    FakeCore, FakeSession, JobScript, audio_fake, beat_row, demo_fake, drum_fake, editor_fake,
    ext_dest, groups_fake, lane_row, mixer_fake, roll_fake, slot_row, vca_row,
};
use vizdaw_app::transport_bar::TransportLayout;
use vizdaw_app::{DocumentModel, DocumentStore, Prefs};
use vizdaw_ffi::mixer::{MidiMixRow, SendRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_ffi::{BitDepthRow, ProjectFormatRow, ProjectInfoRow};
use vizdaw_gpui::modify_panel::{ModifyPanel, open_modify_panel};
use vizdaw_gpui::registry::DrawnIcon;
use vizdaw_gpui::settings_window::{SettingsTab, SettingsWindow, open_settings};
use vizdaw_gpui::{AppState, RunCommand};

pub use mixer_support::Setup;

/// A document window wide enough for every bar in every theme to fold
/// nothing (`tests/transport.rs` `WIDE` is 1600; a theme may draw wider
/// readouts), and high enough for a 456-point bottom pane.
pub const WIDTH: f32 = 2400.;
pub const HEIGHT: f32 = 1000.;

/// The six commands whose bar buttons have an icon.
pub const COMMANDS_BAR: &str = "cluster,command:window.mixer,command:editors.piano_roll,\
     command:editors.list,command:editors.drum_grid,command:transport.loop,\
     command:transport.record";

/// Every icon whose centre lies in `bounds`, in paint order. Behind an open
/// menu, or over a whole row, there may be several: a test asks for the one
/// it means by its `icon`.
pub fn icons_in(icons: &[DrawnIcon], bounds: Bounds<Pixels>) -> Vec<DrawnIcon> {
    icons
        .iter()
        .filter(|i| bounds.contains(&i.bounds.center()))
        .cloned()
        .collect()
}

/// The app with no window, over the scripted core.
pub fn app(cx: &mut TestAppContext) {
    let store = DocumentStore::with_core(Arc::new(FakeCore::new()));
    cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
    });
}

/// Draws in theme `id` (with every other setting as new).
pub fn use_theme(cx: &mut TestAppContext, id: &str) {
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            let mut prefs = Prefs::in_memory();
            prefs.set_raw("appearance", json!({"theme": id})).unwrap();
            s.set_prefs(prefs);
        });
    });
}

/// The demo window on `fake`, [`WIDTH`] × [`HEIGHT`], with no menu bar.
pub fn document(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    document_over(cx, Arc::new(FakeCore::new()), fake)
}

/// [`document`] over a `core` the test scripted.
pub fn document_over(cx: &mut TestAppContext, core: Arc<FakeCore>, fake: FakeSession) -> Setup {
    let fake = Arc::new(fake);
    core.hand_out("new_demo", fake.clone());
    let store = DocumentStore::with_core(core);
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let window = vizdaw_gpui::new_demo(cx).expect("a demo window");
        (app, window)
    });
    window
        .update(cx, |v, _, cx| v.set_menu_bar_shown(false, cx))
        .unwrap();
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    vcx.simulate_resize(size(px(WIDTH), px(HEIGHT)));
    vcx.run_until_parked();
    Setup {
        fake,
        app,
        window,
        cx: vcx,
    }
}

impl Setup {
    pub fn update_model(&mut self, f: impl FnOnce(&mut DocumentModel)) {
        let doc = self.doc();
        self.app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// The icons drawn last frame.
    pub fn icons(&mut self) -> Vec<DrawnIcon> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().icons().to_vec())
            .unwrap()
    }

    pub fn run_menu(&mut self, id: &'static str) {
        self.cx.dispatch_action(RunCommand::new(id));
        self.cx.run_until_parked();
    }

    pub fn set_bar(&mut self, items: &str) {
        let bar = TransportLayout::parse(items).unwrap();
        self.app.update(&mut self.cx, |a, cx| {
            a.prefs.set_transport_bar(&bar).unwrap();
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// Lets the window's idle polls run until `role` `label` is drawn
    /// (their throttle reads the real clock).
    fn wait_for(&mut self, role: &str, label: &str) {
        for _ in 0..50 {
            if self.find(role, label).is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
            self.cx.executor().advance_clock(Duration::from_millis(60));
            self.cx.run_until_parked();
        }
        panic!("no {role} {label:?} in {:#?}", self.elements());
    }
}

/// The arrangement alone, with a MIDI, an audio and an instrument track.
pub fn arrangement(cx: &mut TestAppContext) -> Setup {
    let f = editor_fake();
    let mut lanes = f.lanes_of(3);
    for (id, name, kind) in [
        (32, "Vocals", TrackKindRow::Audio),
        (33, "Pad", TrackKindRow::Instrument),
    ] {
        let mut lane = lane_row(id, name, false);
        lane.kind = kind;
        lanes.push(lane);
    }
    f.set_lanes(3, lanes);
    let mut s = document(cx, f);
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.shown = false));
    s
}

/// No sequence shown, and a status line.
pub fn no_sequence(cx: &mut TestAppContext) -> Setup {
    let mut s = document(cx, FakeSession::new(vec![]));
    s.show_status("No marker after the position.");
    s
}

/// The detail pane with nothing open.
pub fn empty_detail(cx: &mut TestAppContext) -> Setup {
    let mut s = document(cx, demo_fake());
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.shown = true));
    s
}

/// `kind` in the detail pane: the Drum Grid on a drum track, the others
/// on Chords and its two notes.
pub fn editor(cx: &mut TestAppContext, kind: DetailEditorKind) -> Setup {
    let (fake, lane) = match kind {
        DetailEditorKind::StepEditor => return step_editor(cx),
        DetailEditorKind::DrumGrid => (drum_fake(), 40),
        _ => (roll_fake(), 31),
    };
    let mut s = document(cx, fake);
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 456.));
    s.update_model(|d| d.open_detail(EditorTarget::Lane { seq: 3, lane }, Some(kind)));
    // The first frame measures the canvas; the next centres in it.
    s.cx.run_until_parked();
    s
}

/// The Step Editor in the detail pane, on a bar's pattern of two rows.
fn step_editor(cx: &mut TestAppContext) -> Setup {
    let fake = demo_fake();
    fake.set_events(3, 31, vec![beat_row(5, 0, 1)]);
    let mut s = document(cx, fake);
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 456.));
    let target = EditorTarget::Region {
        seq: 3,
        lane: 31,
        region: 5,
    };
    s.update_model(|d| d.open_detail(target, None));
    s.cx.run_until_parked();
    s
}

/// The Audio Editor on region 71, or with nothing to edit.
pub fn audio_editor(cx: &mut TestAppContext, region: bool) -> Setup {
    let mut s = document(cx, audio_fake());
    s.update_model(|d| {
        d.update_layout(|l| {
            let bottom = &mut l.views.current_mut().bottom;
            bottom.size = 360.;
            bottom.shown = true;
            bottom.view = PaneView::AudioEditor;
        })
    });
    let events = if region { vec![71] } else { vec![] };
    s.update_model(|d| {
        d.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![],
            events,
        })
    });
    s
}

/// The Drum Grid on the sequence, which offers its MIDI and Instrument
/// tracks, or with `tracks` false has none to offer.
pub fn drum_empty(cx: &mut TestAppContext, tracks: bool) -> Setup {
    let fake = drum_fake();
    fake.set_drum_lanes(3, vec![]);
    if !tracks {
        let audio = |id, name| {
            let mut lane = lane_row(id, name, false);
            lane.kind = TrackKindRow::Audio;
            lane
        };
        fake.set_lanes(3, vec![audio(30, "Groove"), audio(42, "Vocals")]);
    }
    let mut s = document(cx, fake);
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 456.));
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    s.cx.run_until_parked();
    s
}

/// The Mix view when the core can't give the mixer.
pub fn mixer_unavailable(cx: &mut TestAppContext) -> Setup {
    let f = mixer_fake();
    f.set_call_error(
        "mixer",
        Some(vizdaw_ffi::VizError::Model {
            message: "broken".into(),
        }),
    );
    let mut s = document(cx, f);
    s.run_menu("ui.view_mix");
    s
}

/// The Mix view: Kick with an EQ and a send, Snare with a bypassed EQ,
/// Bass, Bus 1, the VCA Drums (Kick and Snare) and Master.
pub fn mix(cx: &mut TestAppContext) -> Setup {
    let f = groups_fake(vec![vca_row(9, "Drums", &[2, 3], -3.0)], vec![]);
    f.edit_mixer(|m| {
        m.strips[0].eq = Some(slot_row(50, "Q"));
        m.strips[0].sends = vec![SendRow {
            target: 5,
            level_db: -6.0,
            pre_fader: false,
            enabled: true,
        }];
        let mut off = slot_row(51, "Q");
        off.bypass = true;
        m.strips[1].eq = Some(off);
    });
    let mut s = document(cx, f);
    s.run_menu("ui.view_mix");
    s
}

/// The Mix view with the external MIDI destination's strip.
pub fn midi_strip(cx: &mut TestAppContext) -> Setup {
    let f = mixer_fake();
    f.set_destinations(vec![ext_dest(7, "Sound Module", MidiMixRow::default())]);
    let mut s = document(cx, f);
    s.run_menu("ui.view_mix");
    s
}

/// The Mix view while a MIDI learn waits for Synth's fader.
pub fn waiting_learn(cx: &mut TestAppContext) -> Setup {
    let mut s = document(cx, mixer_fake());
    s.run_menu("ui.view_mix");
    s.right_click("slider", "Fader of Synth");
    s.click("menuitem", "MIDI Learn");
    s.wait_for("button", "Cancel");
    s
}

/// The left pane's Sequences view.
pub fn sequences(cx: &mut TestAppContext) -> Setup {
    let mut s = document(cx, editor_fake());
    s.update_model(|d| {
        d.update_layout(|l| {
            let left = &mut l.views.current_mut().left;
            left.view = PaneView::Sequences;
            left.shown = true;
        })
    });
    s
}

/// The four project banners: the device's rate, media in another format,
/// a slow disk, and a finished job's problem ([`PROBLEM`]).
pub fn banners(cx: &mut TestAppContext) -> Setup {
    let f = demo_fake();
    f.set_project_info(ProjectInfoRow {
        format: ProjectFormatRow {
            sample_rate: 48_000,
            depth: BitDepthRow::Int24,
        },
        mismatched: 2,
        rate_mismatch: true,
        device_rate: 44_100.0,
    });
    f.set_transport(|t| {
        t.faults = vec!["stream-underrun".into()];
        t.rate_mismatch = true;
    });
    f.script_job(JobScript::done().created(&[1]).problems(&[PROBLEM]));
    let mut s = document(cx, f);
    s.update_model(|d| d.import_audio(vec!["/tmp/a.wav".into()]));
    s.wait_for("text", PROBLEM);
    s
}

pub const PROBLEM: &str = "a.wav: unreadable";

/// The Select and Modify panel with a condition and a notice.
pub fn modify_panel(cx: &mut TestAppContext) -> (Setup, WindowHandle<ModifyPanel>) {
    let mut s = document(cx, editor_fake());
    s.update_model(|d| {
        d.set_modify_request_for_test(ModifyRequest {
            task: PanelTask::SelectByRule,
            config: ModifyConfig::preset(PanelTask::SelectByRule, None),
            events: Some(vec![1]),
            lanes: vec![(3, 31)],
            range: None,
            dropped: Some(DroppedAxis::Vertical),
        })
    });
    let doc = s.doc();
    s.cx.update(|_, cx| open_modify_panel(doc, cx));
    s.cx.run_until_parked();
    let panel = s
        .app
        .read_with(&s.cx, |a, _| a.modify_panel_of(doc).map(|w| w.handle))
        .and_then(|h| h.downcast::<ModifyPanel>())
        .expect("the Select and Modify panel");
    (s, panel)
}

/// The Settings window on `tab`, Co-Producer off.
pub fn settings(
    cx: &mut TestAppContext,
    tab: SettingsTab,
) -> (Setup, WindowHandle<SettingsWindow>) {
    let mut s = document(cx, demo_fake());
    s.cx.update(|_, cx| open_settings(Some(tab), cx));
    s.cx.run_until_parked();
    let window = s
        .app
        .read_with(&s.cx, |a, _| a.settings_window)
        .expect("the Settings window");
    (s, window)
}

/// The bar with [`COMMANDS_BAR`].
pub fn command_buttons(cx: &mut TestAppContext) -> Setup {
    let mut s = document(cx, demo_fake());
    s.set_bar(COMMANDS_BAR);
    s
}
