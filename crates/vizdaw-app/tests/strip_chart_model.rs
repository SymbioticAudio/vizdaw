//! What each Strip Chart shows (Swift `T/StripChartModelTests.swift`,
//! `T/LinePanelTests.swift`, `T/AutomationRowsTests.swift`; slice 10c
//! Task 3): the mixer's automation targets and their one per-document
//! cache, the track and rows a chart shows, and the write in progress.

mod support;

use std::sync::Arc;

use support::{
    FakeSession, dest_row, mixer_fake, note_row, roll_fake, slot_row, strip_row, vca_row,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::editor::GESTURE_OPEN;
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget};
use vizdaw_app::select_modify::{GestureOrigin, PanelTask};
use vizdaw_app::strip_chart::{
    AutomationTargets, ChartSlot, ERASE_NOTES, MAX_ROWS, ShapeKind, StripLane, StripMenu,
    StripMode, StripOp, StripPoint, StripView, erase_command, line_command, only_target, opening,
    v32,
};
use vizdaw_ffi::VizError;
use vizdaw_ffi::automation::PreviewPointRow;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit, LaneRef, SequenceEdit};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow as T, EventKindRow, EventRow, SegmentShapeRow, TempoPointRow,
};
use vizdaw_ffi::mixer::{BusRow, MixerSnapshot, StripKindRow, VcaRow};
use vizdaw_ffi::modify::{ModifyRow, SelectModeRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::snapshot::ParamRow;
use vizdaw_ffi::strip::{LineOpRow, LineRow, LineShapeRow, LineTargetRow, SeriesRow};

const PANE: ChartSlot = ChartSlot::Pane;
const CONTROLLERS: ChartSlot = ChartSlot::Controllers;

fn busy() -> VizError {
    VizError::Busy {
        message: "busy".into(),
    }
}

/// `roll_fake` with the pane's Strip Chart on `target`.
fn make(target: EditorTarget) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(target, Some(DetailEditorKind::StripChart));
    (f, m)
}

fn chords() -> EditorTarget {
    EditorTarget::Lane { seq: 3, lane: 31 }
}

fn param(id: u64, name: &str, hidden: bool) -> ParamRow {
    ParamRow {
        id,
        name: name.into(),
        module: String::new(),
        min: 0.,
        max: 2.,
        default: 1.,
        value: 1.,
        stepped: false,
        automatable: true,
        hidden,
        read_only: false,
        taper: Default::default(),
        unit: Default::default(),
        choices: Vec::new(),
        text: String::new(),
    }
}

/// Swift's `mixerFake`: Synth (1) with its instrument slot "Gain" (10),
/// Bus 1 (2) and Master (0); `vcas` as given.
fn mixer_with(vcas: Vec<VcaRow>) -> FakeSession {
    let f = mixer_fake();
    let mut synth = strip_row(1, "Synth", StripKindRow::BuiltinSynth);
    let mut gain = slot_row(10, "Gain");
    gain.instrument = true;
    synth.instrument = Some(gain);
    f.set_mixer(MixerSnapshot {
        version: 0,
        strips: vec![
            synth,
            strip_row(2, "Bus 1", StripKindRow::Bus),
            strip_row(0, "Master", StripKindRow::Master),
        ],
        buses: vec![BusRow {
            id: 2,
            name: "Bus 1".into(),
        }],
        groups: vec![],
        vcas,
    });
    f
}

fn auto(t: T) -> StripLane {
    StripLane::Automation(t)
}

/// An automation point of `target` at `tick`.
fn auto_row(id: u64, tick: i64, target: T, v: f64) -> EventRow {
    EventRow {
        automation: Some(AutomationRow {
            target,
            value: v,
            shape: vizdaw_ffi::events::SegmentShapeRow::Straight,
        }),
        value: v32(v),
        duration: 0,
        ..EventRow::blank(id, tick, EventKindRow::Automation)
    }
}

fn titles(t: &AutomationTargets) -> Vec<String> {
    t.menus.iter().map(|m| m.title.clone()).collect()
}

#[test]
fn shows_the_target_lane_and_its_rows() {
    let (_, mut m) = make(chords());
    assert_eq!(m.strip_lane(PANE), Some((3, 31)));
    assert_eq!(m.strip_rows(PANE), vec![StripLane::Velocity]);
    let ids: Vec<_> = m
        .strip_values(PANE, StripLane::Velocity)
        .iter()
        .map(|v| v.id)
        .collect();
    assert_eq!(ids, vec![Some(1), Some(2)]);
    m.add_strip_row(PANE);
    assert_eq!(
        m.strip_rows(PANE),
        vec![StripLane::Velocity, StripLane::Controller(7)]
    );
    m.set_strip_row(PANE, 1, StripLane::PitchBend);
    m.remove_strip_row(PANE, 0);
    assert_eq!(m.strip_rows(PANE), vec![StripLane::PitchBend]);
    m.remove_strip_row(PANE, 0);
    assert_eq!(
        m.strip_rows(PANE),
        vec![StripLane::PitchBend],
        "one row stays"
    );
    for _ in 0..6 {
        m.add_strip_row(PANE);
    }
    assert_eq!(m.strip_rows(PANE).len(), MAX_ROWS);
    // The rows are saved with the detail state; another editor keeps them.
    m.open_detail(chords(), Some(DetailEditorKind::PianoRoll));
    let saved = m.layout().detail.as_ref().and_then(|d| d.strip_rows());
    assert_eq!(
        saved.and_then(|r| r.first().copied()),
        Some(StripLane::PitchBend)
    );
    assert_eq!(m.strip_meter(PANE).len(), 1);
}

#[test]
fn a_sequence_target_shows_the_chosen_lane_else_the_first() {
    let (_, mut m) = make(EditorTarget::Sequence { seq: 3 });
    assert_eq!(m.strip_lane(PANE), Some((3, 30)));
    m.set_strip_chosen_lane(PANE, (3, 32));
    assert_eq!(m.strip_lane(PANE), Some((3, 32)));
    m.set_strip_chosen_lane(PANE, (3, 99));
    assert_eq!(
        m.strip_lane(PANE),
        Some((3, 30)),
        "a track that is gone falls back"
    );
    assert_eq!(
        m.strip_target(PANE),
        Some(EditorTarget::Sequence { seq: 3 })
    );
}

#[test]
fn automation_targets_come_from_the_mixer() {
    let f = mixer_with(vec![]);
    f.set_params(10, vec![param(4, "Gain", false), param(5, "Secret", true)]);
    f.set_destinations(vec![dest_row(2, "Piano")]);
    let t = AutomationTargets::load(&f).unwrap();
    assert_eq!(
        titles(&t),
        ["Synth", "Gain · Synth", "Bus 1", "Master", "Velocity Scale"]
    );
    assert_eq!(
        t.menus[0].lanes,
        vec![
            auto(T::StripFader { strip: 1 }),
            auto(T::StripPan { strip: 1 }),
            auto(T::StripMute { strip: 1 }),
            auto(T::StripSolo { strip: 1 }),
        ]
    );
    assert_eq!(
        t.menus[1].lanes,
        vec![auto(T::PluginParam { slot: 10, param: 4 })],
        "hidden parameters are left out"
    );
    assert!(
        !t.menus[3].lanes.contains(&auto(T::StripPan { strip: 0 })),
        "master has no pan"
    );
    assert_eq!(
        t.names.title(&T::PluginParam { slot: 10, param: 4 }),
        "Gain · Gain"
    );
    assert_eq!(t.names.dests.get(&2).map(String::as_str), Some("Piano"));
}

#[test]
fn a_strips_sends_are_its_last_items_and_name_their_bus() {
    let f = mixer_with(vec![]);
    let mut m = f.mixer_snapshot();
    m.strips[0].sends = vec![
        vizdaw_ffi::mixer::SendRow {
            target: 2,
            level_db: 0.,
            pre_fader: false,
            enabled: true,
        },
        vizdaw_ffi::mixer::SendRow {
            target: 9,
            level_db: 0.,
            pre_fader: false,
            enabled: true,
        },
    ];
    f.set_mixer(m);
    let t = AutomationTargets::load(&f).unwrap();
    assert_eq!(
        t.menus[0].lanes[4..],
        [
            auto(T::SendLevel { strip: 1, send: 0 }),
            auto(T::SendLevel { strip: 1, send: 1 })
        ]
    );
    assert_eq!(
        t.names.title(&T::SendLevel { strip: 1, send: 1 }),
        "Send 2 to Bus 9 · Synth"
    );
}

#[test]
fn a_refused_part_reads_as_empty_and_busy_is_an_error() {
    let f = mixer_with(vec![]);
    f.set_destinations(vec![dest_row(2, "Piano")]);
    f.set_call_error(
        "mixer",
        Some(VizError::Engine {
            message: "no".into(),
        }),
    );
    let t = AutomationTargets::load(&f).unwrap();
    assert_eq!(titles(&t), ["Velocity Scale"]);
    f.set_call_error("mixer", None);
    f.set_call_error("params", Some(busy()));
    assert!(AutomationTargets::load(&f).is_err());
}

#[test]
fn saved_rows_of_deleted_targets_are_dropped() {
    // Parked T12: a row saved for a strip or slot that is gone.
    let f = Arc::new(mixer_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(chords(), Some(DetailEditorKind::StripChart));
    let save = |m: &mut DocumentModel, rows: Vec<StripLane>| {
        m.update_layout(|l| {
            if let Some(d) = l.detail.as_mut() {
                d.set_strip_rows(Some(rows));
            }
        });
    };
    save(
        &mut m,
        vec![
            auto(T::StripFader { strip: 1 }),
            auto(T::StripFader { strip: 99 }),
            auto(T::PluginParam { slot: 77, param: 1 }),
            StripLane::Controller(7),
        ],
    );
    assert_eq!(
        m.strip_rows(PANE),
        vec![auto(T::StripFader { strip: 1 }), StripLane::Controller(7)]
    );
    m.set_strip_row(PANE, 1, StripLane::PitchBend);
    assert_eq!(
        m.strip_rows(PANE),
        vec![auto(T::StripFader { strip: 1 }), StripLane::PitchBend],
        "edits act on the rows shown"
    );
    save(&mut m, vec![auto(T::StripMute { strip: 99 })]);
    assert_eq!(m.strip_rows(PANE), vec![StripLane::Velocity]);
}

#[test]
fn a_busy_read_is_not_cached_and_the_next_call_fills_the_menus() {
    let f = Arc::new(mixer_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(chords(), Some(DetailEditorKind::StripChart));
    f.set_call_error("mixer", Some(busy()));
    assert!(m.automation_targets().menus.is_empty());
    f.set_call_error("mixer", None);
    assert_eq!(
        titles(&m.automation_targets()).first().map(String::as_str),
        Some("Synth"),
        "retried without a version bump"
    );
    f.set_call_error("mixer", Some(busy()));
    assert!(
        !m.automation_targets().menus.is_empty(),
        "a later Busy keeps the previous menus"
    );
}

#[test]
fn the_targets_are_read_once_per_version() {
    let f = Arc::new(mixer_fake());
    let m = DocumentModel::new(f.clone()).unwrap();
    let a = m.automation_targets();
    let reads = f.mixer_reads();
    let b = m.automation_targets();
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(f.mixer_reads(), reads);
}

#[test]
fn automation_targets_refresh_when_a_plugin_finishes_loading() {
    // Final review Minor 4: the cache is keyed on the slots version too.
    let f = Arc::new(mixer_with(vec![]));
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert!(
        !titles(&m.automation_targets()).contains(&"Gain · Synth".to_owned()),
        "not loaded yet"
    );
    f.set_params(10, vec![param(4, "Gain", false)]);
    f.set_idle_slots_changed();
    m.idle();
    assert_eq!(m.slots_version(), 1);
    let t = m.automation_targets();
    assert!(titles(&t).contains(&"Gain · Synth".to_owned()));
    assert_eq!(
        t.names.title(&T::PluginParam { slot: 10, param: 4 }),
        "Gain · Gain"
    );
}

#[test]
fn vca_fader_targets_are_named() {
    let f = mixer_with(vec![vca_row(3, "Drums", &[1], 0.)]);
    let loaded = AutomationTargets::load(&f).unwrap();
    assert_eq!(loaded.names.vcas.get(&3).map(String::as_str), Some("Drums"));
    assert_eq!(
        loaded.menus.last(),
        Some(&StripMenu {
            title: "VCAs".into(),
            lanes: vec![auto(T::VcaFader { vca: 3 })],
        })
    );
}

/// Plan 5e-2 Ruling 9: the write in progress shows on its row while the
/// chart's sequence plays, and nowhere else.
#[test]
fn the_preview_shows_only_while_its_target_is_written() {
    let (f, m) = make(chords());
    let row = auto(T::StripFader { strip: 1 });
    f.set_preview_rows(vec![
        PreviewPointRow {
            tick: 0,
            value: 0.5,
        },
        PreviewPointRow {
            tick: 960,
            value: 1.,
        },
    ]);
    assert!(m.strip_preview(PANE, row, None).is_empty(), "stopped");
    let p = m.strip_preview(PANE, row, Some(3));
    assert_eq!(p.iter().map(|v| v.tick).collect::<Vec<_>>(), [0, 960]);
    assert_eq!(
        p.iter().map(|v| v.value).collect::<Vec<_>>(),
        [v32(0.5), v32(1.)]
    );
    assert!(p.iter().all(|v| v.id.is_none() && v.ramp && v.length == 0));
    assert!(f.calls().contains(&"automation_preview".to_owned()));
    assert!(
        m.strip_preview(PANE, StripLane::Velocity, Some(3))
            .is_empty(),
        "only automation rows"
    );
    assert!(
        m.strip_preview(PANE, row, Some(4)).is_empty(),
        "another sequence plays"
    );
    f.set_call_error("automation_preview", Some(busy()));
    assert!(
        m.strip_preview(PANE, row, Some(3)).is_empty(),
        "an error is empty"
    );
}

/// Groove (track 30) holding `events`, shown in the pane's chart.
fn groove(events: Vec<EventRow>) -> DocumentModel {
    let f = Arc::new(roll_fake());
    f.set_events(3, 30, events);
    let mut m = DocumentModel::new(f).unwrap();
    m.open_detail(
        EditorTarget::Lane { seq: 3, lane: 30 },
        Some(DetailEditorKind::StripChart),
    );
    m
}

/// Ruling 10: a track holding only one target's automation opens on that
/// target's row.
#[test]
fn an_automation_lane_opens_on_its_target() {
    let pan = T::StripPan { strip: 1 };
    let m = groove(vec![auto_row(1, 0, pan, 0.5), auto_row(2, 960, pan, 0.25)]);
    assert_eq!(
        m.strip_rows(PANE),
        vec![auto(pan), StripLane::Velocity],
        "its target first, then the saved rows"
    );
    let m2 = groove(vec![auto_row(1, 0, pan, 0.5), note_row(3, 0, 60)]);
    assert_eq!(
        m2.strip_rows(PANE),
        vec![StripLane::Velocity],
        "a track with notes keeps its rows"
    );
    let fader = T::StripFader { strip: 1 };
    let m3 = groove(vec![auto_row(1, 0, pan, 0.5), auto_row(2, 0, fader, 0.5)]);
    assert_eq!(
        m3.strip_rows(PANE),
        vec![StripLane::Velocity],
        "two targets: no guess"
    );
    assert_eq!(only_target(&[]), None);
}

/// A MIDI region row is the box around events, not one of them: an empty
/// region beside one target's points still opens on that target (slice
/// midi-regions Task 8).
#[test]
fn a_region_row_does_not_hide_the_only_target() {
    let pan = T::StripPan { strip: 1 };
    let region = EventRow {
        duration: 960,
        ..EventRow::blank(5, 0, EventKindRow::MidiRegion)
    };
    let rows = vec![region.clone(), auto_row(1, 0, pan, 0.5)];
    assert_eq!(only_target(&rows), Some(pan));
    assert_eq!(only_target(&[region]), None);
}

/// Ruling 10 holds only until the chart's rows are saved; then the saved
/// rows are used as they are.
#[test]
fn an_automation_lanes_own_row_gives_way_to_saved_rows() {
    let pan = T::StripPan { strip: 1 };
    let mut m = groove(vec![auto_row(1, 0, pan, 0.5), auto_row(2, 960, pan, 0.25)]);
    assert_eq!(m.strip_rows(PANE), vec![auto(pan), StripLane::Velocity]);
    m.remove_strip_row(PANE, 0);
    assert_eq!(
        m.strip_rows(PANE),
        vec![StripLane::Velocity],
        "removed, and it stays removed"
    );
    m.add_strip_row(PANE);
    m.add_strip_row(PANE);
    m.add_strip_row(PANE);
    assert_eq!(
        m.strip_rows(PANE),
        vec![
            StripLane::Velocity,
            StripLane::Controller(7),
            StripLane::Controller(7),
            StripLane::Controller(7)
        ],
        "a full saved list is kept whole"
    );
    m.set_strip_row(PANE, 0, StripLane::Controller(1));
    assert_eq!(
        m.strip_rows(PANE).first(),
        Some(&StripLane::Controller(1)),
        "a replaced row is not added back"
    );
    assert_eq!(m.strip_rows(PANE).len(), MAX_ROWS);
}

/// Rows saved on another track do not stop an automation track opening on
/// its target; on the track they were saved for, they are used as saved.
#[test]
fn rows_saved_on_another_lane_let_an_automation_lane_open_on_its_target() {
    let pan = T::StripPan { strip: 1 };
    let f = Arc::new(roll_fake());
    f.set_events(
        3,
        32,
        vec![auto_row(1, 0, pan, 0.5), auto_row(2, 960, pan, 0.25)],
    );
    let mut m = DocumentModel::new(f).unwrap();
    let groove = EditorTarget::Lane { seq: 3, lane: 30 };
    let bass = EditorTarget::Lane { seq: 3, lane: 32 };
    m.open_detail(groove, Some(DetailEditorKind::StripChart));
    m.add_strip_row(PANE);
    assert_eq!(
        m.strip_rows(PANE),
        vec![StripLane::Velocity, StripLane::Controller(7)],
        "saved on track 30"
    );
    let rows_lane = |m: &DocumentModel| m.layout().detail.as_ref()?.strip_rows_lane();
    assert_eq!(rows_lane(&m), Some((3, 30)));
    m.open_detail(bass, Some(DetailEditorKind::StripChart));
    assert_eq!(
        m.strip_rows(PANE),
        vec![auto(pan), StripLane::Velocity, StripLane::Controller(7)],
        "its target first, then the saved rows"
    );
    m.remove_strip_row(PANE, 0);
    assert_eq!(
        m.strip_rows(PANE),
        vec![StripLane::Velocity, StripLane::Controller(7)],
        "removed, and it stays removed"
    );
    assert_eq!(rows_lane(&m), Some((3, 32)), "saved for this track now");
    m.open_detail(groove, Some(DetailEditorKind::StripChart));
    assert_eq!(
        m.strip_rows(PANE),
        vec![StripLane::Velocity, StripLane::Controller(7)],
        "track 30: as saved"
    );
}

/// The target's row goes first once, the saved rows after it as they are
/// (none dropped by the row cap).
#[test]
fn the_targets_row_joins_the_saved_rows_once() {
    let pan = T::StripPan { strip: 1 };
    assert_eq!(
        opening(pan, &[StripLane::Velocity, auto(pan)]),
        vec![auto(pan), StripLane::Velocity]
    );
    let full = [
        StripLane::Velocity,
        StripLane::Controller(1),
        StripLane::Controller(7),
        StripLane::Duration,
    ];
    let mut want = vec![auto(pan)];
    want.extend(full);
    assert_eq!(opening(pan, &full), want);
}

/// Review Focus 3: the Controllers chart writes its rows under the key of
/// the track it read.
#[test]
fn the_controllers_chart_keeps_rows_per_track() {
    let (_, mut m) = make(chords());
    m.select_track(31, false);
    assert_eq!(m.strip_lane(CONTROLLERS), Some((3, 31)));
    m.set_strip_row(CONTROLLERS, 0, StripLane::PitchBend);
    let rows = |m: &DocumentModel, k: &str| m.layout().controllers.get(k).cloned();
    assert_eq!(rows(&m, "3:31"), Some(vec![StripLane::PitchBend]));
    // The pane's rows are its own.
    assert_eq!(m.strip_rows(PANE), vec![StripLane::Velocity]);
    m.select_track(32, false);
    let state = m.strip_state(CONTROLLERS).unwrap();
    assert_eq!(state.kind, DetailEditorKind::StripChart);
    assert_eq!(state.target, EditorTarget::Lane { seq: 3, lane: 32 });
    assert_eq!(state.strip_rows_lane(), Some((3, 32)));
    m.add_strip_row(CONTROLLERS);
    assert_eq!(
        rows(&m, "3:32"),
        Some(vec![StripLane::Velocity, StripLane::Controller(7)])
    );
    assert_eq!(rows(&m, "3:31"), Some(vec![StripLane::PitchBend]));
    m.select_track(31, false);
    assert_eq!(m.strip_rows(CONTROLLERS), vec![StripLane::PitchBend]);
}

/// Review Focus 3: with no focused track the Controllers chart shows
/// nothing and writes nothing.
#[test]
fn with_no_focused_track_the_controllers_chart_writes_nothing() {
    let (_, mut m) = make(chords());
    assert!(m.strip_state(CONTROLLERS).is_none());
    assert_eq!(m.strip_lane(CONTROLLERS), None);
    m.add_strip_row(CONTROLLERS);
    m.set_strip_row(CONTROLLERS, 0, StripLane::Tempo);
    m.remove_strip_row(CONTROLLERS, 0);
    assert!(m.layout().controllers.is_empty());
}

/// Task 2 review: a `controllers` entry longer than `stripRows` allows
/// reads as no saved rows.
#[test]
fn an_overlong_controllers_entry_reads_as_velocity() {
    let (_, mut m) = make(chords());
    m.select_track(31, false);
    m.update_layout(|l| {
        l.controllers
            .insert("3:31".into(), vec![StripLane::Controller(1); 9]);
    });
    assert_eq!(m.strip_rows(CONTROLLERS), vec![StripLane::Velocity]);
}

#[test]
fn the_bar_settings_are_the_layouts() {
    let (_, mut m) = make(chords());
    m.update_strip_settings(|s| s.row_height = 120.);
    assert_eq!(m.strip_settings().row_height, 120.);
    assert_eq!(m.layout().strip_chart.row_height, 120.);
}

/// A VCA already named "VCA …" is not named twice, as the core names its
/// track (`vca_label`); learn titles keep that.
#[test]
fn a_vca_named_vca_is_not_named_twice() {
    let f = Arc::new(mixer_with(vec![vca_row(1, "VCA 1", &[1], 0.)]));
    let m = DocumentModel::new(f).unwrap();
    assert_eq!(
        vizdaw_app::learn::target_title(&T::VcaFader { vca: 1 }, &m),
        "VCA 1 Fader"
    );
}

/// Fix round 1 (review Minor 2, data loss): while the targets have never
/// been read, saved automation rows are unknown, not gone, and an edit
/// in that window keeps them.
#[test]
fn a_busy_first_read_keeps_saved_automation_rows_through_an_edit() {
    let f = Arc::new(mixer_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(chords(), Some(DetailEditorKind::StripChart));
    let saved = vec![
        auto(T::StripFader { strip: 1 }),
        auto(T::PluginParam { slot: 77, param: 1 }),
        StripLane::Controller(7),
    ];
    m.update_layout(|l| {
        if let Some(d) = l.detail.as_mut() {
            d.set_strip_rows(Some(saved.clone()));
        }
    });
    f.set_call_error("mixer", Some(busy()));
    assert_eq!(m.strip_rows(PANE), saved, "unknown yet, not gone");
    m.set_strip_row(PANE, 2, StripLane::PitchBend);
    let written = m.layout().detail.as_ref().and_then(|d| d.strip_rows());
    assert_eq!(
        written,
        Some(vec![
            auto(T::StripFader { strip: 1 }),
            auto(T::PluginParam { slot: 77, param: 1 }),
            StripLane::PitchBend,
        ])
    );
    f.set_call_error("mixer", None);
    assert_eq!(
        m.strip_rows(PANE),
        vec![auto(T::StripFader { strip: 1 }), StripLane::PitchBend],
        "once read, a gone target's row is dropped"
    );
}

// MARK: Strokes (Task 4)

const Q: i64 = 15_360;

fn pt(tick: i64, value: i64) -> StripPoint {
    StripPoint { tick, value }
}

/// `make(chords())` with the pane's seed 7 and no calls yet.
fn stroking() -> (Arc<FakeSession>, DocumentModel) {
    let (f, mut m) = make(chords());
    m.set_strip_seed_for_test(PANE, 7);
    f.clear_calls();
    (f, m)
}

fn gesture_label(m: &DocumentModel) -> Option<String> {
    m.gesture().map(|g| g.label.clone())
}

#[test]
fn a_draw_drag_is_one_gesture_on_the_shown_lane() {
    let (f, mut m) = stroking();
    m.strip_stroke_began(PANE, 0, pt(0, 100), false);
    assert!(
        f.calls().is_empty(),
        "nothing opens before the pointer moves"
    );
    m.strip_stroke_moved(PANE, pt(Q, 200));
    assert_eq!(m.selection().lanes, vec![LaneRef { seq: 3, lane: 31 }]);
    assert_eq!(gesture_label(&m).as_deref(), Some("Change Velocity"));
    assert_eq!(m.gesture().unwrap().origin, GestureOrigin::StripChart);
    let line = LineRow {
        from: 0,
        to: Q,
        start: 100,
        end: 200,
        step: Q / 8,
        shape: LineShapeRow::Straight,
    };
    assert_eq!(
        f.gesture_edits().last(),
        Some(&line_command(
            StripLane::Velocity,
            LineOpRow::Set,
            line,
            false
        ))
    );
    m.strip_stroke_ended(PANE, pt(Q, 200));
    assert!(m.gesture().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
    assert!(m.strip_stroke(PANE).is_none());
}

#[test]
fn a_click_in_draw_mode_draws_one_point() {
    let (f, mut m) = stroking();
    m.set_strip_row(PANE, 0, StripLane::Controller(1));
    f.clear_calls();
    m.strip_stroke_began(PANE, 0, pt(Q, 5), false);
    m.strip_stroke_ended(PANE, pt(Q, 5));
    let line = LineRow {
        from: Q,
        to: Q,
        start: 5,
        end: 5,
        step: Q / 8,
        shape: LineShapeRow::Straight,
    };
    assert_eq!(
        f.gesture_edits().last(),
        Some(&line_command(
            StripLane::Controller(1),
            LineOpRow::Draw,
            line,
            false
        ))
    );
    let calls = f.calls();
    assert_eq!(
        calls.first().map(String::as_str),
        Some("begin_edit(Draw Controllers)")
    );
    assert_eq!(calls.last().map(String::as_str), Some("end_edit"));
    // B-012: on the Velocity row a click sets the nearest note (the
    // chords' second, at Q): its line is that note's one tick.
    m.set_strip_row(PANE, 0, StripLane::Velocity);
    f.clear_calls();
    m.strip_stroke_began(PANE, 0, pt(3 * Q / 4, 5), false);
    m.strip_stroke_ended(PANE, pt(3 * Q / 4, 5));
    let line = LineRow {
        from: Q,
        to: Q,
        start: 5,
        end: 5,
        step: Q / 8,
        shape: LineShapeRow::Straight,
    };
    assert_eq!(
        f.gesture_edits().last(),
        Some(&line_command(
            StripLane::Velocity,
            LineOpRow::Set,
            line,
            false
        ))
    );
    assert_eq!(
        f.calls().first().map(String::as_str),
        Some("begin_edit(Change Velocity)")
    );
    // A click in Modify mode does nothing.
    m.update_strip_settings(|s| s.mode = StripMode::Modify);
    f.clear_calls();
    m.strip_stroke_began(PANE, 0, pt(Q, 5), false);
    m.strip_stroke_ended(PANE, pt(Q, 5));
    assert!(f.calls().is_empty(), "{:?}", f.calls());
    assert!(m.strip_stroke(PANE).is_none());
}

#[test]
fn a_modify_line_keeps_the_selected_lanes_and_option_refines() {
    let (f, mut m) = stroking();
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq: 3, lane: 32 }],
        events: vec![3],
    });
    let sets = f.count("set_selection");
    m.update_strip_settings(|s| {
        s.mode = StripMode::Modify;
        s.op = StripOp::Add;
    });
    m.strip_stroke_began(PANE, 0, pt(0, -5), true);
    m.strip_stroke_moved(PANE, pt(Q, 5));
    assert_eq!(f.count("set_selection"), sets, "the selection's lanes stay");
    let lanes: Vec<_> = m.gesture().unwrap().lanes.iter().copied().collect();
    assert_eq!(lanes, vec![(3, 32)]);
    match f.gesture_edits().last() {
        Some(EditCommand::SelectAndModify { mode, .. }) => assert_eq!(*mode, SelectModeRow::Refine),
        other => panic!("no line: {other:?}"),
    }
    m.strip_stroke_cancelled(PANE);
    assert!(m.gesture().is_none());
}

#[test]
fn a_refused_stroke_leaves_the_selection_alone() {
    // Another editor's gesture is open, so the draw is refused and the
    // selection keeps its tracks.
    let (f, mut m) = stroking();
    let before = SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq: 3, lane: 32 }],
        events: vec![3],
    };
    m.set_selection(before.clone());
    assert!(m.begin_gesture_from("Other", vec![(3, 32)], GestureOrigin::Notes));
    let sets = f.count("set_selection");
    m.strip_stroke_began(PANE, 0, pt(0, 100), false);
    m.strip_stroke_moved(PANE, pt(Q, 200));
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    assert_eq!(f.count("set_selection"), sets, "no selection change");
    assert_eq!(m.selection(), &before);
    assert_eq!(gesture_label(&m).as_deref(), Some("Other"));
    assert!(m.strip_stroke(PANE).is_none());
    // Its release ends nothing of the other gesture.
    m.strip_stroke_ended(PANE, pt(Q, 200));
    assert_eq!(gesture_label(&m).as_deref(), Some("Other"));
    m.cancel_gesture();
}

#[test]
fn a_new_stroke_cancels_one_whose_mouse_up_was_lost() {
    let (f, mut m) = stroking();
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_moved(PANE, pt(Q, 2));
    assert!(m.gesture().is_some());
    m.strip_stroke_began(PANE, 0, pt(2 * Q, 3), false);
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    assert!(m.gesture().is_none());
    m.strip_stroke_moved(PANE, pt(3 * Q, 4));
    assert_eq!(
        gesture_label(&m).as_deref(),
        Some("Change Velocity"),
        "the new stroke draws"
    );
    m.strip_stroke_ended(PANE, pt(3 * Q, 4));
    assert!(m.gesture().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
    assert!(!f.edit_is_open());
}

#[test]
fn escape_leaves_no_undo_step() {
    let (f, mut m) = stroking();
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_moved(PANE, pt(Q, 2));
    m.strip_stroke_cancelled(PANE);
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    assert!(m.gesture().is_none() && m.strip_stroke(PANE).is_none());
    assert!(!f.edit_is_open());
}

#[test]
fn erase_on_a_note_row_says_why() {
    let (f, mut m) = stroking();
    m.update_strip_settings(|s| s.mode = StripMode::Erase);
    f.clear_calls();
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_moved(PANE, pt(Q, 2));
    assert_eq!(m.status(), Some(ERASE_NOTES));
    assert_eq!(
        ERASE_NOTES,
        "Erase works on controller, program and automation rows."
    );
    assert!(f.calls().is_empty() && m.gesture().is_none());
    m.set_strip_row(PANE, 0, StripLane::Controller(7));
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_moved(PANE, pt(Q, 2));
    assert_eq!(gesture_label(&m).as_deref(), Some("Erase Events"));
    assert_eq!(
        f.gesture_edits().last(),
        erase_command(StripLane::Controller(7), 0, Q).as_ref()
    );
    m.strip_stroke_ended(PANE, pt(Q, 2));
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
}

#[test]
fn a_chart_that_stops_showing_drops_its_stroke() {
    let (f, mut m) = stroking();
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_moved(PANE, pt(Q, 2));
    assert!(m.gesture().is_some());
    m.show_detail(DetailEditorKind::List);
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    assert!(m.gesture().is_none() && m.strip_stroke(PANE).is_none());
    // A press while the pane shows another editor draws nothing.
    f.clear_calls();
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_moved(PANE, pt(Q, 2));
    assert!(m.strip_stroke(PANE).is_none() && f.calls().is_empty());

    m.show_detail(DetailEditorKind::StripChart);
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_moved(PANE, pt(Q, 2));
    assert!(m.gesture().is_some());
    m.close_detail();
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    assert!(m.gesture().is_none() && m.strip_stroke(PANE).is_none());
    assert!(!f.edit_is_open());

    // A stroke that never opened goes too.
    m.show_detail(DetailEditorKind::StripChart);
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    assert!(m.strip_stroke(PANE).is_some());
    m.open_detail(chords(), Some(DetailEditorKind::PianoRoll));
    assert!(m.strip_stroke(PANE).is_none());
}

// MARK: Torn-off windows (slice 10e Task 2)

#[test]
fn a_torn_window_has_its_own_strip_chart() {
    let (_, mut m) = make(chords());
    m.set_strip_row(PANE, 0, StripLane::Tempo);
    let w = m.tear_off(DetailEditorKind::StripChart).unwrap();
    let ws = ChartSlot::Window(w);
    assert_eq!(ChartSlot::from(DetailSlot::Window(w)), ws);
    assert_eq!(
        m.strip_rows(ws),
        [StripLane::Tempo],
        "a window starts with the pane's rows"
    );
    m.set_strip_row(ws, 0, StripLane::Program);
    assert_eq!(m.strip_rows(PANE), [StripLane::Tempo]);
    assert_eq!(m.strip_rows(ws), [StripLane::Program]);
    assert_eq!(
        m.detail_in(DetailSlot::Window(w)).unwrap().strip_rows(),
        Some(vec![StripLane::Program])
    );
    m.set_strip_seed_for_test(ws, 7);
    assert_eq!(m.strip_chart(ws).seed, Some(7));
    assert_eq!(m.strip_chart(PANE).seed, None);
    m.close_window(w);
    assert_eq!(m.strip_chart(ws).seed, None, "a closed window's chart goes");
    // A closed window's chart writes nothing.
    m.set_strip_row(ws, 0, StripLane::Velocity);
    m.set_strip_seed_for_test(ws, 9);
    assert_eq!(m.strip_chart(ws).seed, None);
    assert_eq!(m.strip_rows(PANE), [StripLane::Tempo]);
}

#[test]
fn a_chart_whose_slot_stops_showing_one_goes() {
    let (f, mut m) = stroking();
    let w = m.tear_off(DetailEditorKind::StripChart).unwrap();
    let ws = ChartSlot::Window(w);
    m.set_strip_seed_for_test(ws, 7);
    // The pane's press opens nothing before it moves.
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_began(ws, 0, pt(0, 1), false);
    m.strip_stroke_moved(ws, pt(Q, 2));
    assert!(m.gesture_open());
    m.set_window_kind(w, DetailEditorKind::List);
    assert!(!m.gesture_open(), "its stroke went with it");
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    assert!(m.strip_stroke(ws).is_none());
    m.set_window_kind(w, DetailEditorKind::StripChart);
    assert_eq!(m.strip_chart(ws).seed, None, "a fresh chart");
    m.set_strip_seed_for_test(ws, 8);
    m.close_window(w);
    assert_eq!(m.strip_chart(ws).seed, None, "closing drops it too");
    assert!(
        m.strip_stroke(PANE).is_some(),
        "the pane's stays while it shows the chart"
    );
    assert!(!f.edit_is_open());
}

#[test]
fn a_window_stroke_writes_to_its_own_target() {
    let (f, mut m) = stroking();
    let w = m.tear_off(DetailEditorKind::StripChart).unwrap();
    m.set_window_target(w, EditorTarget::Lane { seq: 3, lane: 32 });
    let ws = ChartSlot::Window(w);
    assert_eq!(m.strip_lane(ws), Some((3, 32)));
    assert_eq!(m.strip_lane(PANE), Some((3, 31)));
    m.set_strip_seed_for_test(ws, 7);
    m.strip_stroke_began(ws, 0, pt(0, 1), false);
    m.strip_stroke_moved(ws, pt(Q, 2));
    assert_eq!(
        m.gesture()
            .map(|g| g.lanes.iter().copied().collect::<Vec<_>>()),
        Some(vec![(3, 32)])
    );
    m.strip_stroke_ended(ws, pt(Q, 2));
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
    // A Strip Chart stroke on a closed window does nothing.
    m.close_window(w);
    f.clear_calls();
    m.strip_stroke_began(ws, 0, pt(0, 1), false);
    m.strip_stroke_moved(ws, pt(Q, 2));
    assert!(f.calls().is_empty() && m.strip_stroke(ws).is_none());
}

// MARK: Exact Mode (Task 7, `T/StripChartModelTests.swift`)

#[test]
fn exact_mode_opens_the_panel_instead_of_applying() {
    let (f, mut m) = stroking();
    m.set_exact_mode(true);
    m.set_strip_row(PANE, 0, StripLane::Controller(7));
    f.clear_calls();
    m.strip_stroke_began(PANE, 0, pt(0, 0), false);
    m.strip_stroke_moved(PANE, pt(Q, 99));
    m.strip_stroke_ended(PANE, pt(Q, 99));
    // The last edit call (the panel's selection follows it).
    let edit_calls: Vec<String> = f
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("begin_edit") || c == "edit_gesture" || c.ends_with("_edit"))
        .collect();
    assert_eq!(
        edit_calls.last().map(String::as_str),
        Some("abort_edit"),
        "previewed, then put back"
    );
    assert!(f.edits().is_empty() && !f.edit_is_open());
    assert!(m.gesture().is_none() && m.strip_stroke(PANE).is_none());
    assert!(m.take_modify_present());
    assert!(m.select_modify().is_open());
    assert_eq!(m.select_modify().task, PanelTask::Change);
    match m.select_modify().config.modification() {
        Some(ModifyRow::Line { target, op, line }) => {
            assert_eq!(
                target,
                LineTargetRow::Series {
                    series: SeriesRow::Controller { index: 7 }
                }
            );
            assert_eq!(op, LineOpRow::Draw);
            assert_eq!((line.from, line.to), (0, Q));
        }
        other => panic!("no line in the panel: {other:?}"),
    }
    // The selection is the stroke's range on the shown track.
    let sel = m.selection();
    assert_eq!(sel.lanes, vec![LaneRef { seq: 3, lane: 31 }]);
    assert_eq!(sel.time_range.map(|r| (r.start, r.end)), Some((0, Q + 1)));
}

#[test]
fn escape_during_an_exact_strip_stroke_opens_nothing() {
    let (f, mut m) = stroking();
    m.set_exact_mode(true);
    m.strip_stroke_began(PANE, 0, pt(0, 1), false);
    m.strip_stroke_moved(PANE, pt(Q, 2));
    m.strip_stroke_cancelled(PANE);
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    assert!(!m.take_modify_present());
    assert!(!m.select_modify().is_open());
    // The release that follows opens nothing either.
    m.strip_stroke_ended(PANE, pt(Q, 2));
    assert!(!m.take_modify_present() && !m.select_modify().is_open());
}

// MARK: Clicks and shapes on the real core (B-012, B-014)

/// A real session with a new track in its first sequence holding a note
/// (velocity 0x8000) at each of `ticks`, the pane's Strip Chart on it and
/// seed 7.
fn real_chart(ticks: &[i64]) -> (Arc<vizdaw_ffi::Session>, DocumentModel) {
    use vizdaw_app::DocSession;
    let session = vizdaw_ffi::Session::new_empty().unwrap();
    let mut d = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
    let seq = d.snapshot().sequences[0].id;
    assert!(d.edit(EditCommand::Lane {
        edit: LaneEdit::Add {
            seq,
            name: "Keys".into(),
            index: None,
        },
    }));
    let lane = d.lane_rows(seq)[0].id;
    let events = ticks
        .iter()
        .enumerate()
        .map(|(i, &t)| EventRow {
            pitch: 60 + i as u8,
            velocity: 0x8000,
            duration: Q / 4,
            ..EventRow::blank(0, t, EventKindRow::Note)
        })
        .collect();
    assert!(d.edit(EditCommand::Event {
        edit: EventEdit::Insert { seq, lane, events },
    }));
    d.open_detail(
        EditorTarget::Lane { seq, lane },
        Some(DetailEditorKind::StripChart),
    );
    d.set_strip_seed_for_test(PANE, 7);
    assert_eq!(d.strip_values(PANE, StripLane::Velocity).len(), ticks.len());
    (session, d)
}

/// The Velocity row's values, in time order.
fn velocities(d: &DocumentModel) -> Vec<i64> {
    d.strip_values(PANE, StripLane::Velocity)
        .iter()
        .map(|v| v.value)
        .collect()
}

fn click(d: &mut DocumentModel, p: StripPoint, view: Option<StripView>) {
    d.strip_stroke_began(PANE, 0, p, false);
    d.strip_stroke_ended_in(PANE, p, view);
}

/// B-012: a click on the Velocity row sets the note nearest the pointer
/// in time, as one "Change Velocity" step; halfway between two notes it
/// takes the earlier.
#[test]
fn a_click_on_the_velocity_row_sets_the_nearest_note() {
    let (session, mut d) = real_chart(&[0, Q]);
    let step = d.snapshot().step;
    click(&mut d, pt(5 * Q / 8, 0x3000), None);
    assert!(d.alert.is_none(), "{:?}", d.alert);
    assert_eq!(velocities(&d), [0x8000, 0x3000], "the nearer, second note");
    assert_eq!(d.snapshot().undo_label.as_deref(), Some("Change Velocity"));
    assert_eq!(d.snapshot().step, step + 1, "one undo step");
    click(&mut d, pt(Q / 2, 0x2000), None);
    assert_eq!(velocities(&d), [0x2000, 0x3000], "a tie takes the earlier");
    d.undo();
    assert_eq!(velocities(&d), [0x8000, 0x3000], "one step each");
    session.close().unwrap();
}

/// B-012: the view's pointer before the snap picks the note, among the
/// notes in view only.
#[test]
fn a_click_picks_among_the_notes_in_view_by_the_pointer() {
    let (session, mut d) = real_chart(&[0, Q]);
    // Snapped back to 0 (a bar snap), but the pointer is nearer Q.
    let view = StripView {
        from: 0,
        to: 2 * Q,
        pointer: 9 * Q / 10,
    };
    click(&mut d, pt(0, 0x3000), Some(view));
    assert_eq!(velocities(&d), [0x8000, 0x3000]);
    // Nearer the first note, which is scrolled out of view.
    let view = StripView {
        from: Q / 2,
        to: 3 * Q,
        pointer: Q / 2,
    };
    click(&mut d, pt(Q / 2, 0x1000), Some(view));
    assert_eq!(velocities(&d), [0x8000, 0x1000]);
    session.close().unwrap();
}

/// B-012: with ⌥ at the press a click picks the nearest selected note.
#[test]
fn an_option_click_sets_the_nearest_selected_note() {
    let (session, mut d) = real_chart(&[0, Q]);
    let first = d.strip_values(PANE, StripLane::Velocity)[0].id.unwrap();
    let (seq, lane) = d.strip_lane(PANE).unwrap();
    d.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq, lane }],
        events: vec![first],
    });
    d.strip_stroke_began(PANE, 0, pt(Q, 0x1000), true);
    d.strip_stroke_ended(PANE, pt(Q, 0x1000));
    assert!(d.alert.is_none(), "{:?}", d.alert);
    assert_eq!(velocities(&d), [0x1000, 0x8000], "the selected first note");
    session.close().unwrap();
}

/// B-012: with no note in view (or none on the track) a click changes
/// nothing and leaves no undo step.
#[test]
fn a_click_with_no_note_in_view_changes_nothing() {
    let (session, mut d) = real_chart(&[0, Q]);
    let (step, label) = (d.snapshot().step, d.snapshot().undo_label.clone());
    let view = StripView {
        from: 4 * Q,
        to: 8 * Q,
        pointer: 5 * Q,
    };
    click(&mut d, pt(5 * Q, 0x1000), Some(view));
    assert_eq!(velocities(&d), [0x8000, 0x8000]);
    assert_eq!(d.snapshot().step, step);
    assert_eq!(d.snapshot().undo_label, label);
    assert!(d.gesture().is_none() && d.strip_stroke(PANE).is_none());
    session.close().unwrap();
    let (session, mut d) = real_chart(&[]);
    let step = d.snapshot().step;
    click(&mut d, pt(Q, 0x1000), None);
    assert_eq!(d.snapshot().step, step, "an empty track");
    assert!(d.gesture().is_none());
    session.close().unwrap();
}

/// A click on a controller row still writes one point at the snapped
/// tick, as one "Draw Controllers" step.
#[test]
fn a_controller_row_click_writes_one_point() {
    let (session, mut d) = real_chart(&[0, Q]);
    d.set_strip_row(PANE, 0, StripLane::Controller(1));
    let step = d.snapshot().step;
    let view = StripView {
        from: 0,
        to: 4 * Q,
        pointer: 3 * Q - 5,
    };
    click(&mut d, pt(3 * Q, 0x8000_0000), Some(view));
    let points: Vec<_> = d
        .strip_values(PANE, StripLane::Controller(1))
        .iter()
        .map(|v| v.tick)
        .collect();
    assert_eq!(points, [3 * Q]);
    assert_eq!(d.snapshot().step, step + 1);
    assert_eq!(d.snapshot().undo_label.as_deref(), Some("Draw Controllers"));
    assert_eq!(velocities(&d), [0x8000, 0x8000]);
    session.close().unwrap();
}

/// Eight notes on eighths, bar 1.
fn eighths() -> Vec<i64> {
    (0..8).map(|i| i * Q / 2).collect()
}

fn drag(d: &mut DocumentModel, a: StripPoint, b: StripPoint) {
    d.strip_stroke_began(PANE, 0, a, false);
    d.strip_stroke_moved(PANE, b);
    d.strip_stroke_ended(PANE, b);
    assert!(d.alert.is_none(), "{:?}", d.alert);
}

/// B-014: a sideways drag with Oscillator, Curved or Random over eight
/// notes on eighths spreads their velocities over most of the row.
#[test]
fn a_sideways_shape_spreads_eighth_notes_over_the_row() {
    for k in [ShapeKind::Oscillator, ShapeKind::Curved, ShapeKind::Random] {
        let (session, mut d) = real_chart(&eighths());
        d.update_strip_settings(|s| s.shape = k);
        drag(&mut d, pt(0, 0x4000), pt(7 * Q / 2, 0x4000));
        let v = velocities(&d);
        let (lo, hi) = (v.iter().min().unwrap(), v.iter().max().unwrap());
        assert!(hi - lo >= 0xFFFF / 2, "{k:?}: {v:x?}");
        assert!(v.windows(2).any(|w| w[0] != w[1]), "{k:?}: {v:x?}");
        session.close().unwrap();
    }
}

/// The Length row's values, in time order.
fn lengths(d: &DocumentModel) -> Vec<i64> {
    d.strip_values(PANE, StripLane::Duration)
        .iter()
        .map(|v| v.value)
        .collect()
}

/// Fix round 1: a sideways shape on the Velocity row writes nothing below
/// velocity 1 (0x200).
#[test]
fn a_sideways_shape_writes_no_velocity_below_one() {
    for k in [ShapeKind::Oscillator, ShapeKind::Curved, ShapeKind::Random] {
        let (session, mut d) = real_chart(&eighths());
        d.update_strip_settings(|s| s.shape = k);
        drag(&mut d, pt(0, 0x4000), pt(7 * Q / 2, 0x4000));
        let v = velocities(&d);
        assert!(v.iter().all(|&x| x >= 0x200), "{k:?}: {v:x?}");
        session.close().unwrap();
    }
}

/// Fix round 1: a sideways shape on the Length row leaves no note of
/// length 0, and still spreads the lengths.
#[test]
fn a_sideways_shape_writes_no_zero_length() {
    for k in [ShapeKind::Oscillator, ShapeKind::Curved, ShapeKind::Random] {
        let (session, mut d) = real_chart(&eighths());
        d.set_strip_row(PANE, 0, StripLane::Duration);
        d.update_strip_settings(|s| s.shape = k);
        drag(&mut d, pt(0, Q), pt(7 * Q / 2, Q));
        let l = lengths(&d);
        assert!(l.iter().all(|&x| x >= 1), "{k:?}: {l:?}");
        assert!(
            l.iter().max().unwrap() - l.iter().min().unwrap() >= 2 * Q,
            "{k:?}: {l:?}"
        );
        session.close().unwrap();
    }
}

/// B-014: a diagonal Oscillator drag stays within its two ends, and the
/// notes on eighths alternate between them (the sine starts at its peak,
/// not on a zero crossing).
#[test]
fn a_diagonal_oscillator_alternates_eighth_notes_within_the_drag() {
    let (session, mut d) = real_chart(&eighths());
    d.update_strip_settings(|s| s.shape = ShapeKind::Oscillator);
    drag(&mut d, pt(0, 0x2000), pt(7 * Q / 2, 0x6000));
    assert_eq!(
        velocities(&d),
        [
            0x6000, 0x2000, 0x6000, 0x2000, 0x6000, 0x2000, 0x6000, 0x2000
        ]
    );
    session.close().unwrap();
}

// MARK: Segment shapes

/// Groove (track 30) holding `events`, shown in the pane's chart, with
/// its session.
fn groove_with(events: Vec<EventRow>) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(roll_fake());
    f.set_events(3, 30, events);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(
        EditorTarget::Lane { seq: 3, lane: 30 },
        Some(DetailEditorKind::StripChart),
    );
    f.clear_calls();
    (f, m)
}

fn curved(mut e: EventRow, shape: SegmentShapeRow) -> EventRow {
    e.automation.as_mut().unwrap().shape = shape;
    e
}

#[test]
fn strip_shape_menu_on_fader_segment() {
    let fader = T::StripFader { strip: 1 };
    let (_, m) = groove_with(vec![
        curved(
            auto_row(1, 0, fader, 0.2),
            SegmentShapeRow::EaseIn { bend: 300 },
        ),
        auto_row(2, Q, fader, 0.8),
    ]);
    let row = auto(fader);
    let menu = m.strip_shape_menu(PANE, row, pt(Q / 2, 0)).unwrap();
    assert_eq!(menu.current, SegmentShapeRow::EaseIn { bend: 300 });
    assert!(menu.enabled);
    assert_eq!(menu.items.len(), 5);
    // Before the first point and after the last there is no segment.
    assert!(m.strip_shape_menu(PANE, row, pt(-5, 0)).is_none());
    assert!(m.strip_shape_menu(PANE, row, pt(Q, 0)).is_none());
    // A row with no segments.
    assert!(
        m.strip_shape_menu(PANE, StripLane::Velocity, pt(5, 0))
            .is_none()
    );

    let mute = T::StripMute { strip: 1 };
    let (_, m) = groove_with(vec![auto_row(1, 0, mute, 0.0), auto_row(2, Q, mute, 1.0)]);
    let menu = m.strip_shape_menu(PANE, auto(mute), pt(5, 0)).unwrap();
    assert!(!menu.enabled);
}

#[test]
fn strip_set_shape_is_one_undo_step() {
    let fader = T::StripFader { strip: 1 };
    let (f, mut m) = groove_with(vec![auto_row(1, 0, fader, 0.2), auto_row(2, Q, fader, 0.8)]);
    let shape = SegmentShapeRow::SCurve { bend: 500 };
    assert!(m.strip_set_shape(PANE, auto(fader), pt(Q / 2, 0), shape));
    assert_eq!(
        f.edits(),
        vec![EditCommand::Event {
            edit: EventEdit::SetShape {
                events: vec![1],
                shape,
            },
        }]
    );
    assert!(m.gesture().is_none(), "one plain edit, no drag");
    // Outside a segment nothing is sent.
    assert!(!m.strip_set_shape(PANE, auto(fader), pt(Q * 2, 0), shape));
    assert_eq!(f.edits().len(), 1);
    // A row that cannot curve is refused.
    let mute = T::StripMute { strip: 1 };
    let (f, mut m) = groove_with(vec![auto_row(1, 0, mute, 0.0), auto_row(2, Q, mute, 1.0)]);
    assert!(!m.strip_set_shape(PANE, auto(mute), pt(5, 0), shape));
    assert!(f.edits().is_empty());
}

#[test]
fn strip_set_shape_on_the_tempo_row_sends_the_whole_map() {
    let (f, mut m) = groove_with(vec![]);
    let shape = SegmentShapeRow::EaseOut { bend: 500 };
    let info = m.sequence_info(3).unwrap().clone();
    let first = info.tempo[0].tick;
    // One tempo point has no segment; add a second through the session.
    let mut two = info.tempo.clone();
    two.push(TempoPointRow {
        tick: 4 * Q,
        bpm: 90.,
        shape: SegmentShapeRow::Straight,
    });
    assert!(m.edit(EditCommand::Sequence {
        edit: SequenceEdit::SetTempo {
            seq: 3,
            tempo: two.clone(),
        },
    }));
    f.clear_calls();
    assert!(m.strip_set_shape(PANE, StripLane::Tempo, pt(first + 1, 0), shape));
    let mut want = two;
    want[0].shape = shape;
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Sequence {
            edit: SequenceEdit::SetTempo {
                seq: 3,
                tempo: want
            },
        })
    );
}
