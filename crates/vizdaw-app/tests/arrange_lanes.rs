//! Automation lanes in the arrange window, the model (Task 10, Rulings
//! L1, L2, R2): display rows, opening and closing lanes, the value
//! picker, saving, and the Arrow, Pencil and Eraser on a lane.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use support::{
    FakeSession, block_row, dest_row, ext_dest, roll_fake, slot_row, strip_row, vca_row,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{
    ArrangementFrame, ArrangementHit, BlockDragState, DisplayRow, Geometry, LanePress, Modifiers,
    Point, TimeAxis, ToolMachine, display_rows,
};
use vizdaw_app::automation_lane::{LaneHit, LaneView, automation_points};
use vizdaw_app::editor::{EditorLayout, Tool, controllers_key};
use vizdaw_app::strip_chart::{StripLane, erase_command, v32};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow as T, EventKindRow, EventRow, SegmentShapeRow as S,
};
use vizdaw_ffi::mixer::{BusRow, MixerSnapshot, SendRow, StripKindRow};
use vizdaw_ffi::modify::ModifyRow;
use vizdaw_ffi::snapshot::ParamRow;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const NONE: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..Modifiers::NONE
};
const OPTION: Modifiers = Modifiers::OPTION;

const FADER: T = T::StripFader { strip: 1 };
const PAN: T = T::StripPan { strip: 1 };
const MUTE: T = T::StripMute { strip: 1 };
const SOLO: T = T::StripSolo { strip: 1 };
const SEND: T = T::SendLevel { strip: 1, send: 0 };
const GAIN: T = T::PluginParam { slot: 10, param: 4 };
const VCA: T = T::VcaFader { vca: 7 };
const MASTER: T = T::StripFader { strip: 0 };

fn param(id: u64, name: &str) -> ParamRow {
    ParamRow {
        id,
        name: name.into(),
        module: String::new(),
        min: 0.,
        max: 2.,
        default: 1.,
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

/// `roll_fake` (Song 3: Groove 30 with no destination, Chords 31 on the
/// Piano 5, Bass 32 on the external destination 6) with a mixer: Synth
/// (1, the built-in synth Chords plays through) with its instrument slot
/// "Gain" (10) and a send to Bus 1 (2), Master (0) and a VCA (7).
fn lanes_fake() -> FakeSession {
    let f = roll_fake();
    f.set_destinations(vec![
        dest_row(5, "Piano"),
        ext_dest(6, "Outboard", Default::default()),
    ]);
    let mut synth = strip_row(1, "Synth", StripKindRow::BuiltinSynth);
    let mut gain = slot_row(10, "Gain");
    gain.instrument = true;
    synth.instrument = Some(gain);
    synth.gain_db = 0.;
    synth.pan = 0.5;
    synth.sends = vec![SendRow {
        target: 2,
        level_db: -6.,
        pre_fader: false,
        enabled: true,
    }];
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
        vcas: vec![vca_row(7, "Drums", &[1], 0.)],
    });
    f.set_params(10, vec![param(4, "Gain")]);
    f
}

fn auto_row(id: u64, tick: i64, target: T, v: f64, shape: S) -> EventRow {
    EventRow {
        automation: Some(AutomationRow {
            target,
            value: v,
            shape,
        }),
        value: v32(v),
        duration: 0,
        ..EventRow::blank(id, tick, EventKindRow::Automation)
    }
}

fn model(f: &Arc<FakeSession>) -> DocumentModel {
    DocumentModel::new(f.clone()).unwrap()
}

/// The fake with Chords holding `events`, a model on it, the calls so far
/// cleared, and snap off (the drags' ticks are exact).
fn chords_with(events: Vec<EventRow>) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(lanes_fake());
    f.set_events(3, 31, events);
    let mut m = model(&f);
    m.update_layout(|l| l.snap.enabled = false);
    f.clear_calls();
    (f, m)
}

/// Chords with lane 0 open on `target`.
fn lane_on(target: T, events: Vec<EventRow>) -> (Arc<FakeSession>, DocumentModel) {
    let (f, mut m) = chords_with(events);
    m.update_layout(|l| {
        l.automation_lanes
            .insert(controllers_key(3, 31), vec![target]);
    });
    (f, m)
}

/// A lane 100 points tall at the top of the canvas, 384 ticks a point.
fn view() -> LaneView {
    LaneView {
        axis: TimeAxis::new(384., 0),
        top: 0.,
        height: 100.,
        min: 0.,
        max: 1.,
    }
}

fn press(hit: LaneHit, from: (f32, f32), tool: Tool, modifiers: Modifiers) -> LanePress {
    LanePress {
        hit,
        from,
        tool,
        modifiers,
    }
}

/// The edit-like calls: single edits and `edit_all`s.
fn edit_calls(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c == "edit" || c.starts_with("edit_all") || c.starts_with("begin_edit"))
        .collect()
}

#[test]
fn display_rows_interleave() {
    let open = BTreeMap::from([(controllers_key(3, 1), vec![FADER, PAN])]);
    assert_eq!(
        display_rows(&[1, 2], &open, 3),
        vec![
            DisplayRow::Track { lane: 1 },
            DisplayRow::Automation {
                lane: 1,
                slot: 0,
                target: FADER
            },
            DisplayRow::Automation {
                lane: 1,
                slot: 1,
                target: PAN
            },
            DisplayRow::Track { lane: 2 },
        ]
    );
    assert_eq!(
        display_rows(&[1, 2], &open, 4),
        vec![DisplayRow::Track { lane: 1 }, DisplayRow::Track { lane: 2 }],
        "another sequence's lanes are not these"
    );
}

#[test]
fn first_expand_picks_automated_target_else_fader() {
    let (_, mut m) = chords_with(vec![]);
    m.toggle_arrange_lanes(3, 31);
    assert_eq!(
        m.arrange_lanes(3, 31),
        vec![FADER],
        "no automation: the fader"
    );
    assert_eq!(
        m.arrange_rows(),
        vec![
            DisplayRow::Track { lane: 30 },
            DisplayRow::Track { lane: 31 },
            DisplayRow::Automation {
                lane: 31,
                slot: 0,
                target: FADER
            },
            DisplayRow::Track { lane: 32 },
        ]
    );
    m.add_arrange_lane(3, 31);
    assert_eq!(m.arrange_lanes(3, 31), vec![FADER, PAN]);
    m.toggle_arrange_lanes(3, 31);
    assert!(m.arrange_lanes(3, 31).is_empty(), "collapsed");
    assert!(m.layout().automation_lanes.is_empty());
    m.toggle_arrange_lanes(3, 31);
    assert_eq!(
        m.arrange_lanes(3, 31),
        vec![FADER],
        "collapsing remembers nothing: rebuilt on the next expand"
    );

    let (_, mut m) = chords_with(vec![
        EventRow::blank(1, 0, EventKindRow::Note),
        auto_row(2, Q, PAN, 0.5, S::Straight),
        auto_row(3, BAR, MUTE, 1., S::Hold),
    ]);
    m.toggle_arrange_lanes(3, 31);
    assert_eq!(
        m.arrange_lanes(3, 31),
        vec![PAN],
        "the first target it automates"
    );
}

#[test]
fn track_without_strip_offers_velocity_scale_first() {
    let (_, mut m) = chords_with(vec![]);
    let velocity = T::VelocityScale { dest: 6 };
    let picker = m.lane_picker(3, 32);
    assert_eq!(picker.len(), 3, "then the master and the VCAs");
    assert_eq!(picker[0].title, "Velocity Scale");
    assert_eq!(
        picker[0]
            .entries
            .iter()
            .map(|e| e.target)
            .collect::<Vec<_>>(),
        vec![velocity]
    );
    m.toggle_arrange_lanes(3, 32);
    assert_eq!(m.arrange_lanes(3, 32), vec![velocity]);
    m.add_arrange_lane(3, 32);
    assert_eq!(m.arrange_lanes(3, 32), vec![velocity, MASTER]);
    // Groove has no strip and no destination: it opens on the master.
    m.toggle_arrange_lanes(3, 30);
    assert_eq!(m.arrange_lanes(3, 30), vec![MASTER]);
}

#[test]
fn picker_lists_automated_first_with_dot_and_also_on() {
    let f = Arc::new(lanes_fake());
    f.set_events(3, 31, vec![auto_row(1, 0, MUTE, 1., S::Hold)]);
    f.set_events(3, 30, vec![auto_row(2, 0, SOLO, 1., S::Hold)]);
    let m = model(&f);
    let picker = m.lane_picker(3, 31);
    assert_eq!(
        picker.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(),
        ["Synth", "Gain", "Master", "VCAs"]
    );
    let strip = &picker[0].entries;
    assert_eq!(
        strip.iter().map(|e| e.target).collect::<Vec<_>>(),
        vec![MUTE, FADER, PAN, SOLO, SEND],
        "the automated mute first, then the strip's order"
    );
    assert_eq!(
        strip.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(),
        ["Mute", "Fader", "Pan", "Solo", "Send 1 to Bus 1"]
    );
    assert!(strip[0].automated && strip[0].also_on.is_none());
    assert!(!strip[1].automated);
    assert_eq!(strip[3].also_on.as_deref(), Some("also on Groove"));
    assert!(!strip[3].automated);
    assert_eq!(
        picker[1].entries,
        vec![vizdaw_app::arrangement::PickerEntry {
            target: GAIN,
            label: "Gain".into(),
            automated: false,
            also_on: None,
        }]
    );
    // Ruling L2: an empty lane's flat line is the mixer's value now.
    assert_eq!(m.arrange_lane_level(PAN), Some(0.75));
    assert_eq!(
        m.arrange_lane_level(FADER),
        Some(core_model::automation::fader_norm(0.))
    );
    assert_eq!(
        m.arrange_lane_level(SEND),
        Some(core_model::automation::fader_norm(-6.))
    );
    assert_eq!(m.arrange_lane_level(MUTE), Some(0.));
    assert_eq!(m.arrange_lane_level(GAIN), Some(0.25));
}

/// The master's own controls (it has no pan) and every VCA's fader are
/// offered on any track, after the track's own values.
#[test]
fn picker_lists_the_master_and_vcas_after_the_tracks_own() {
    let (_, mut m) = chords_with(vec![auto_row(1, 0, VCA, 0.5, S::Straight)]);
    let picker = m.lane_picker(3, 31);
    assert_eq!(
        picker.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(),
        ["Synth", "Gain", "Master", "VCAs"]
    );
    assert_eq!(
        picker[2]
            .entries
            .iter()
            .map(|e| (e.target, e.label.as_str()))
            .collect::<Vec<_>>(),
        [
            (MASTER, "Fader"),
            (T::StripMute { strip: 0 }, "Mute"),
            (T::StripSolo { strip: 0 }, "Solo"),
        ]
    );
    assert_eq!(picker[3].entries.len(), 1);
    assert_eq!(picker[3].entries[0].target, VCA);
    assert_eq!(picker[3].entries[0].label, "VCA Drums Fader");
    assert!(picker[3].entries[0].automated);
    assert_eq!(
        m.lane_picker(3, 30)[1].entries[0].also_on.as_deref(),
        Some("also on Chords")
    );

    // The track's first automated value is the VCA's: it opens on it.
    m.toggle_arrange_lanes(3, 31);
    assert_eq!(m.arrange_lanes(3, 31), vec![VCA]);
    m.set_arrange_lane_target(3, 31, 0, MASTER);
    assert_eq!(m.arrange_lanes(3, 31), vec![MASTER]);
    // The master has no pan: nothing changes, nothing opens.
    let pan = T::StripPan { strip: 0 };
    m.set_arrange_lane_target(3, 31, 0, pan);
    assert_eq!(m.arrange_lanes(3, 31), vec![MASTER]);
    assert!(m.show_arrange_lane(3, 31, pan).is_err());
    assert_eq!(m.show_arrange_lane(3, 31, VCA), Ok(()));
    assert_eq!(m.arrange_lanes(3, 31), vec![MASTER, VCA]);
    // A VCA the song does not have has no lane.
    assert!(m.show_arrange_lane(3, 31, T::VcaFader { vca: 99 }).is_err());
}

/// An empty VCA or master lane rests at the fader's level now.
#[test]
fn vca_and_master_lanes_rest_at_their_faders() {
    let (_, m) = chords_with(vec![]);
    let unity = core_model::automation::fader_norm(0.);
    assert_eq!(m.arrange_lane_level(VCA), Some(unity));
    assert_eq!(m.arrange_lane_level(MASTER), Some(unity));
    assert_eq!(m.arrange_lane_level(T::VcaFader { vca: 99 }), None);
}

/// A lane's mode is that of what it drives, not of the track's strip.
#[test]
fn a_lanes_mode_is_its_targets() {
    use vizdaw_app::arrangement::ModeOwner;
    let (_, mut m) = chords_with(vec![]);
    m.with_mixer(|_, _| ());
    let owner = |t| m.lane_mode(t).map(|(o, _)| o);
    assert_eq!(owner(FADER), Some(ModeOwner::Strip(1)));
    assert_eq!(owner(GAIN), Some(ModeOwner::Strip(1)));
    assert_eq!(owner(MASTER), Some(ModeOwner::Strip(0)));
    assert_eq!(owner(VCA), Some(ModeOwner::Vca(7)));
    assert_eq!(owner(T::VelocityScale { dest: 6 }), None);
    assert_eq!(owner(T::VcaFader { vca: 99 }), None);
}

/// The Pencil on a VCA lane writes a VCA fader point into the track.
#[test]
fn pencil_on_a_vca_lane_adds_a_vca_point() {
    let (f, mut m) = chords_with(vec![]);
    m.show_arrange_lane(3, 31, VCA).unwrap();
    m.lane_click(
        3,
        31,
        0,
        LaneHit::Empty {
            tick: Q,
            value: 0.5,
        },
        Tool::Pencil,
        NONE,
    );
    let edits = f.edits();
    assert!(
        format!("{edits:?}").contains("VcaFader { vca: 7 }"),
        "{edits:?}"
    );
}

#[test]
fn close_lane_keeps_events() {
    let events = vec![
        auto_row(1, 0, FADER, 0.2, S::Straight),
        auto_row(2, BAR, FADER, 0.8, S::Straight),
    ];
    let (f, mut m) = chords_with(events.clone());
    m.toggle_arrange_lanes(3, 31);
    m.add_arrange_lane(3, 31);
    assert_eq!(m.arrange_lanes(3, 31), vec![FADER, PAN]);
    m.lane_click(3, 31, 0, LaneHit::Point(1), Tool::Arrow, NONE);
    assert_eq!(m.lane_selection().iter().copied().collect::<Vec<_>>(), [2]);
    m.close_arrange_lane(3, 31, 0);
    assert_eq!(m.arrange_lanes(3, 31), vec![PAN]);
    assert!(
        m.lane_selection().is_empty(),
        "closing clears the selection"
    );
    m.close_arrange_lane(3, 31, 5);
    assert_eq!(m.arrange_lanes(3, 31), vec![PAN], "no such lane: no change");
    m.close_arrange_lane(3, 31, 0);
    assert!(m.arrange_lanes(3, 31).is_empty());
    assert!(edit_calls(&f).is_empty(), "hiding sends nothing");
    assert_eq!(&*m.lane_events(3, 31), &events[..]);
}

#[test]
fn lanes_survive_save_and_reopen() {
    let (f, mut m) = chords_with(vec![]);
    m.toggle_arrange_lanes(3, 31);
    m.add_arrange_lane(3, 31);
    m.toggle_arrange_lanes(3, 32);
    m.save_as(std::path::Path::new("/tmp/x/a.vizdaw")).unwrap();
    let text = f.layout().unwrap();
    let written: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        written["automationLanes"],
        serde_json::json!({
            "3:31": [{"fader": {"strip": 1}}, {"pan": {"strip": 1}}],
            "3:32": [{"velocityScale": {"dest": 6}}],
        })
    );
    let decoded = EditorLayout::decode(Some(&text));
    assert_eq!(decoded.automation_lanes, m.layout().automation_lanes);
    let reopened = model(&f);
    assert_eq!(reopened.arrange_lanes(3, 31), vec![FADER, PAN]);
    assert_eq!(reopened.arrange_rows(), m.arrange_rows());

    // No lane open: the key goes.
    m.toggle_arrange_lanes(3, 31);
    m.toggle_arrange_lanes(3, 32);
    m.save_as(std::path::Path::new("/tmp/x/a.vizdaw")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&f.layout().unwrap()).unwrap();
    assert!(written.get("automationLanes").is_none());
}

#[test]
fn a_lanes_height_is_its_own() {
    let (f, mut m) = chords_with(vec![]);
    m.toggle_arrange_lanes(3, 31);
    m.add_arrange_lane(3, 31);
    assert_eq!(m.arrange_lane_height(3, 31, 0), 48.);
    m.set_arrange_lane_height(3, 31, 0, 120.);
    assert_eq!(m.arrange_lane_height(3, 31, 0), 120.);
    assert_eq!(
        m.arrange_lane_height(3, 31, 1),
        48.,
        "the other lane keeps its own"
    );
    // Rows: Groove 0, Chords 1, its lanes 2 and 3, Bass 4.
    let g = Geometry {
        tall: m.arrange_row_heights(),
        ..Geometry::default()
    };
    assert_eq!(
        [g.row_top(2), g.row_top(3), g.row_top(4)],
        [96., 216., 264.]
    );
    let frame = ArrangementFrame {
        geometry: g,
        axis: TimeAxis::new(384., 0),
    };
    let view = m.arrange_lane_view(&frame, 2);
    assert_eq!((view.top, view.height), (100., 112.));
    assert!(matches!(
        m.arrange_hit(&frame, Point { x: 10., y: 210. }),
        ArrangementHit::Lane {
            row: 2,
            slot: 0,
            ..
        }
    ));
    // Held to a range a header fits in; nonsense changes nothing.
    m.set_arrange_lane_height(3, 31, 0, 5.);
    assert_eq!(m.arrange_lane_height(3, 31, 0), 48.);
    m.set_arrange_lane_height(3, 31, 0, 9_000.);
    assert_eq!(m.arrange_lane_height(3, 31, 0), 400.);
    m.set_arrange_lane_height(3, 31, 0, f32::NAN);
    m.set_arrange_lane_height(3, 31, 7, 100.);
    assert_eq!(m.arrange_lane_height(3, 31, 0), 400.);
    assert!(edit_calls(&f).is_empty(), "a view setting, not an edit");
}

#[test]
fn a_lanes_height_follows_the_lane() {
    let (_f, mut m) = chords_with(vec![]);
    m.toggle_arrange_lanes(3, 31);
    m.add_arrange_lane(3, 31);
    m.set_arrange_lane_height(3, 31, 1, 90.);
    // Closing the lane above moves it up a slot; it stays as tall.
    m.close_arrange_lane(3, 31, 0);
    assert_eq!(m.arrange_lanes(3, 31), vec![PAN]);
    assert_eq!(m.arrange_lane_height(3, 31, 0), 90.);
    // Another value in the same lane: as tall.
    m.set_arrange_lane_target(3, 31, 0, GAIN);
    assert_eq!(m.arrange_lane_height(3, 31, 0), 90.);
    // A closed lane opens again at the usual height.
    m.close_arrange_lane(3, 31, 0);
    assert!(m.layout().automation_lane_heights.is_empty());
    m.toggle_arrange_lanes(3, 31);
    assert_eq!(m.arrange_lane_height(3, 31, 0), 48.);
}

#[test]
fn lane_heights_survive_save_and_reopen() {
    let (f, mut m) = chords_with(vec![]);
    m.toggle_arrange_lanes(3, 31);
    m.add_arrange_lane(3, 31);
    m.set_arrange_lane_height(3, 31, 1, 90.);
    m.save_as(std::path::Path::new("/tmp/x/a.vizdaw")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&f.layout().unwrap()).unwrap();
    assert_eq!(
        written["automationLaneHeights"],
        serde_json::json!({"3:31": [{"target": {"pan": {"strip": 1}}, "height": 90.0}]})
    );
    let mut reopened = model(&f);
    assert_eq!(reopened.arrange_lane_height(3, 31, 1), 90.);
    // Back to the usual height: the key goes.
    reopened.set_arrange_lane_height(3, 31, 1, 48.);
    reopened
        .save_as(std::path::Path::new("/tmp/x/a.vizdaw"))
        .unwrap();
    let written: serde_json::Value = serde_json::from_str(&f.layout().unwrap()).unwrap();
    assert!(written.get("automationLaneHeights").is_none());
}

#[test]
fn damaged_lane_heights_are_dropped_or_held() {
    let l = EditorLayout::decode(Some(
        r#"{"automationLaneHeights": {
            "3:31": [{"target": {"fader": {"strip": 1}}, "height": 1e30},
                     {"target": {"bogus": 1}, "height": 90},
                     {"target": {"pan": {"strip": 1}}, "height": "tall"},
                     {"target": {"mute": {"strip": 1}}, "height": -4}],
            "3:30": 5
        }}"#,
    ));
    assert_eq!(l.automation_lane_heights.get("3:30"), None);
    assert_eq!(l.automation_lane_heights["3:31"], vec![(FADER, 400.)]);
}

#[test]
fn stale_lane_target_is_dropped() {
    let f = Arc::new(lanes_fake());
    f.set_layout(Some(
        r#"{"automationLanes": {
            "3:31": [{"param": {"slot": 99, "param": 1}}, {"bogus": 1}, {"fader": {"strip": 1}}],
            "3:99": [{"fader": {"strip": 1}}],
            "3:30": 5
        }}"#,
    ));
    let mut m = model(&f);
    assert_eq!(
        m.layout().automation_lanes.get("3:30"),
        None,
        "an entry that is not a list is dropped"
    );
    assert_eq!(
        m.arrange_lanes(3, 31),
        vec![FADER],
        "the missing slot's lane is skipped"
    );
    assert_eq!(
        m.arrange_rows(),
        vec![
            DisplayRow::Track { lane: 30 },
            DisplayRow::Track { lane: 31 },
            DisplayRow::Automation {
                lane: 31,
                slot: 0,
                target: FADER
            },
            DisplayRow::Track { lane: 32 },
        ],
        "the deleted track's lanes are not shown"
    );

    // The slot goes while its lane is open.
    m.set_arrange_lane_target(3, 31, 0, GAIN);
    assert_eq!(m.arrange_lanes(3, 31), vec![GAIN]);
    f.set_mixer(MixerSnapshot {
        version: 1,
        strips: vec![strip_row(1, "Synth", StripKindRow::BuiltinSynth)],
        buses: vec![],
        groups: vec![],
        vcas: vec![],
    });
    f.set_idle_slots_changed();
    m.idle();
    assert!(m.arrange_lanes(3, 31).is_empty());
    assert_eq!(m.arrange_rows().len(), 3);
    assert!(!m.lane_click(3, 31, 0, LaneHit::Point(0), Tool::Eraser, NONE));
    assert!(m.lane_points(3, 31, 0).is_empty());
    m.lane_drag(
        3,
        31,
        0,
        press(LaneHit::Point(0), (0., 0.), Tool::Arrow, NONE),
        (10., 10.),
        &view(),
    );
    assert!(!m.lane_release((10., 10.), &view()));
    m.close_arrange_lane(3, 31, 0);
}

#[test]
fn pencil_click_adds_point_with_copied_shape() {
    let curve = S::EaseIn { bend: 700 };
    let (f, mut m) = lane_on(
        FADER,
        vec![
            auto_row(50, 0, FADER, 0.2, curve),
            auto_row(51, BAR, FADER, 0.8, S::Straight),
        ],
    );
    let hit = LaneHit::Empty {
        tick: Q,
        value: 0.5,
    };
    assert!(m.lane_click(3, 31, 0, hit, Tool::Pencil, NONE));
    assert_eq!(edit_calls(&f), ["edit"], "one undo step");
    let Some(EditCommand::Event {
        edit: EventEdit::Insert { seq, lane, events },
    }) = f.edits().last().cloned()
    else {
        panic!("expected an insert, got {:?}", f.edits());
    };
    assert_eq!((seq, lane), (3, 31));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].tick, Q);
    assert_eq!(
        events[0].automation,
        Some(AutomationRow {
            target: FADER,
            value: 0.5,
            shape: curve,
        }),
        "inside a curved segment the new point copies its shape"
    );
    // Outside every segment it is straight; the Pencil on a point adds
    // nothing.
    let after = LaneHit::Empty {
        tick: 2 * BAR,
        value: 0.1,
    };
    assert!(m.lane_click(3, 31, 0, after, Tool::Pencil, NONE));
    let Some(EditCommand::Event {
        edit: EventEdit::Insert { events, .. },
    }) = f.edits().last().cloned()
    else {
        panic!("expected an insert");
    };
    assert_eq!(events[0].automation.unwrap().shape, S::Straight);
    assert!(!m.lane_click(3, 31, 0, LaneHit::Point(0), Tool::Pencil, NONE));
    // The Eraser deletes a point.
    assert!(m.lane_click(3, 31, 0, LaneHit::Point(1), Tool::Eraser, NONE));
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![51] }
        })
    );
}

#[test]
fn arrow_drag_moves_points_one_undo_step() {
    let curve = S::SCurve { bend: 300 };
    let (f, mut m) = lane_on(
        FADER,
        vec![
            auto_row(50, 0, FADER, 0.2, curve),
            auto_row(51, BAR, FADER, 0.8, S::Hold),
            auto_row(52, 2 * BAR, FADER, 0.4, S::Straight),
        ],
    );
    m.lane_click(3, 31, 0, LaneHit::Point(0), Tool::Arrow, NONE);
    m.lane_click(3, 31, 0, LaneHit::Point(1), Tool::Arrow, SHIFT);
    assert_eq!(
        m.lane_selection().iter().copied().collect::<Vec<_>>(),
        [50, 51]
    );
    // From point 51 (x 160, value 0.8 at y 20) right 40 points (a quarter)
    // and up 10 (0.1).
    let p = press(LaneHit::Point(1), (160., 20.), Tool::Arrow, NONE);
    m.lane_drag(3, 31, 0, p, (180., 15.), &view());
    m.lane_drag(3, 31, 0, p, (200., 10.), &view());
    assert!(edit_calls(&f).is_empty(), "nothing sent while dragging");
    let shown = m.lane_points(3, 31, 0);
    assert_eq!(
        shown.iter().map(|q| q.tick).collect::<Vec<_>>(),
        [Q, BAR + Q, 2 * BAR],
        "the preview"
    );
    assert!(m.lane_release((200., 10.), &view()));
    assert_eq!(edit_calls(&f), ["edit_all(Move Points)"], "one undo step");
    let (_, cmds) = f.edit_alls().last().cloned().unwrap();
    let rows: Vec<(u64, i64, f64, S)> = cmds
        .iter()
        .map(|c| match c {
            EditCommand::Event {
                edit: EventEdit::Replace { event, row },
            } => {
                let a = row.automation.unwrap();
                (*event, row.tick, (a.value * 1000.).round() / 1000., a.shape)
            }
            other => panic!("expected a replace, got {other:?}"),
        })
        .collect();
    assert_eq!(
        rows,
        [(50, Q, 0.3, curve), (51, BAR + Q, 0.9, S::Hold)],
        "each point keeps its shape"
    );
    assert!(m.lane_drag_state().is_none());
}

#[test]
fn moving_a_point_past_its_neighbour_keeps_order() {
    let curve = S::EaseIn { bend: 700 };
    let (f, mut m) = lane_on(
        FADER,
        vec![
            auto_row(50, 0, FADER, 0.2, curve),
            auto_row(51, Q, FADER, 0.8, S::Hold),
            auto_row(52, BAR, FADER, 0.4, S::Straight),
        ],
    );
    // Point 50 (x 0, y 80) right 60 points: 1.5 quarters, past point 51.
    let p = press(LaneHit::Point(0), (0., 80.), Tool::Arrow, NONE);
    m.lane_drag(3, 31, 0, p, (60., 80.), &view());
    assert_eq!(
        m.lane_points(3, 31, 0)
            .iter()
            .map(|q| (q.id, q.shape))
            .collect::<Vec<_>>(),
        [
            (Some(51), S::Hold),
            (Some(50), curve),
            (Some(52), S::Straight)
        ],
        "the preview re-sorts"
    );
    assert!(m.lane_release((60., 80.), &view()));
    assert_eq!(edit_calls(&f), ["edit"], "one undo step");
    let points = automation_points(&m.lane_events(3, 31), FADER);
    assert_eq!(
        points
            .iter()
            .map(|q| (q.id, q.tick, q.shape))
            .collect::<Vec<_>>(),
        [
            (Some(51), Q, S::Hold),
            (Some(50), Q + Q / 2, curve),
            (Some(52), BAR, S::Straight),
        ],
        "re-sorted by tick; each segment's shape stays with the point that starts it"
    );
}

#[test]
fn option_drag_bends_one_undo_step() {
    let (f, mut m) = lane_on(
        FADER,
        vec![
            auto_row(50, 0, FADER, 0.2, S::Straight),
            auto_row(51, BAR, FADER, 0.8, S::Straight),
        ],
    );
    let p = press(LaneHit::Segment(0), (80., 50.), Tool::Arrow, OPTION);
    m.lane_drag(3, 31, 0, p, (80., 40.), &view());
    m.lane_drag(3, 31, 0, p, (80., 30.), &view());
    assert_eq!(
        m.lane_points(3, 31, 0)[0].shape,
        S::EaseOut { bend: 400 },
        "up 20 of a 100-point lane eases out, previewed"
    );
    assert!(edit_calls(&f).is_empty(), "nothing sent while dragging");
    assert!(m.lane_release((80., 30.), &view()));
    assert_eq!(edit_calls(&f), ["edit"], "one undo step");
    assert_eq!(
        f.edits(),
        vec![EditCommand::Event {
            edit: EventEdit::SetShape {
                events: vec![50],
                shape: S::EaseOut { bend: 400 },
            }
        }]
    );
    // A plain drag on the segment moves both its ends.
    let p = press(LaneHit::Segment(0), (80., 50.), Tool::Arrow, NONE);
    m.lane_drag(3, 31, 0, p, (80., 60.), &view());
    assert!(m.lane_release((80., 60.), &view()));
    let (label, cmds) = f.edit_alls().last().cloned().unwrap();
    assert_eq!(label, "Move Segment");
    let values: Vec<(u64, f64)> = cmds
        .iter()
        .map(|c| match c {
            EditCommand::Event {
                edit: EventEdit::Replace { event, row },
            } => (
                *event,
                (row.automation.unwrap().value * 1000.).round() / 1000.,
            ),
            other => panic!("expected a replace, got {other:?}"),
        })
        .collect();
    assert_eq!(values, [(50, 0.1), (51, 0.7)]);
    // The shape menu on that segment, and a shape set from it.
    let menu = m.lane_shape_menu(3, 31, 0, Q).unwrap();
    assert!(menu.enabled);
    assert!(
        m.lane_shape_menu(3, 31, 0, 2 * BAR).is_none(),
        "after the last point"
    );
    assert!(m.lane_set_shape(3, 31, 0, Q, S::Hold));
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::SetShape {
                events: vec![50],
                shape: S::Hold,
            }
        })
    );
}

#[test]
fn option_drag_on_mute_lane_writes_nothing() {
    let (f, mut m) = lane_on(
        MUTE,
        vec![
            auto_row(50, 0, MUTE, 0., S::Hold),
            auto_row(51, BAR, MUTE, 1., S::Hold),
        ],
    );
    let p = press(LaneHit::Segment(0), (80., 99.), Tool::Arrow, OPTION);
    m.lane_drag(3, 31, 0, p, (80., 60.), &view());
    assert_eq!(m.lane_points(3, 31, 0)[0].shape, S::Hold, "no preview");
    assert!(!m.lane_release((80., 60.), &view()));
    assert!(edit_calls(&f).is_empty());
    assert!(f.edits().is_empty() && f.edit_alls().is_empty());
    let menu = m.lane_shape_menu(3, 31, 0, Q).unwrap();
    assert!(!menu.enabled, "a switch cannot curve");
    assert!(!m.lane_set_shape(3, 31, 0, Q, S::EaseIn { bend: 500 }));
}

#[test]
fn eraser_drag_erases_range() {
    let (f, mut m) = lane_on(
        FADER,
        vec![
            auto_row(50, 0, FADER, 0.2, S::Straight),
            auto_row(51, BAR, FADER, 0.8, S::Straight),
        ],
    );
    let p = press(
        LaneHit::Empty { tick: 0, value: 0. },
        (100., 50.),
        Tool::Eraser,
        NONE,
    );
    m.lane_drag(3, 31, 0, p, (60., 50.), &view());
    m.lane_drag(3, 31, 0, p, (10., 50.), &view());
    assert!(edit_calls(&f).is_empty());
    assert!(m.lane_release((10., 50.), &view()));
    assert_eq!(edit_calls(&f), ["edit"], "one undo step");
    let expected = erase_command(StripLane::Automation(FADER), 100 * 384, 10 * 384).unwrap();
    assert_eq!(f.edits().last(), Some(&expected));
    assert!(matches!(
        expected,
        EditCommand::SelectAndModify {
            modify: Some(ModifyRow::Delete),
            ..
        }
    ));
    assert_eq!(
        m.selection().lanes,
        [LaneRef { seq: 3, lane: 31 }],
        "the erase works on the lane's track"
    );
    // The Pencil drags a free line over the dragged range.
    let p = press(
        LaneHit::Empty { tick: 0, value: 0. },
        (10., 50.),
        Tool::Pencil,
        NONE,
    );
    m.lane_drag(3, 31, 0, p, (20., 40.), &view());
    assert!(m.lane_release((30., 30.), &view()));
    let Some(EditCommand::SelectAndModify {
        modify: Some(ModifyRow::Line { line, .. }),
        ..
    }) = f.edits().last().cloned()
    else {
        panic!("expected a line, got {:?}", f.edits().last());
    };
    assert_eq!((line.from, line.to), (10 * 384, 30 * 384));
    assert!(matches!(
        line.shape,
        vizdaw_ffi::strip::LineShapeRow::Free { ref points } if points.len() == 3
    ));
}

#[test]
fn block_drag_ignores_lane_rows() {
    let (f, mut m) = chords_with(vec![]);
    f.set_blocks(3, 31, vec![block_row(0, BAR, &[1])]);
    f.set_blocks(3, 32, vec![block_row(0, BAR, &[3])]);
    m.toggle_arrange_lanes(3, 31);
    f.clear_calls();
    let frame = ArrangementFrame {
        geometry: Geometry::default(),
        axis: TimeAxis::new(384., 0),
    };
    let at = |x: f32, y: f32| Point { x, y };
    // Rows: Groove 0, Chords 1, Chords' fader lane 2, Bass 3.
    assert!(matches!(
        m.arrange_hit(&frame, at(10., 2. * 48. + 20.)),
        ArrangementHit::Lane {
            row: 2,
            lane: 31,
            slot: 0,
            hit: LaneHit::Empty { .. }
        }
    ));
    assert_eq!(
        m.arrange_hit(&frame, at(10., 3. * 48. + 10.)),
        ArrangementHit::Block { lane: 32, index: 0 },
        "Bass's block is a row lower"
    );
    assert_eq!(
        m.arrange_hit(&frame, at(10., 4. * 48. + 10.)),
        ArrangementHit::Empty {
            lane: None,
            tick: 3_840
        }
    );

    // A press on the lane row starts no block drag.
    let mut machine: ToolMachine<ArrangementHit> = ToolMachine::new();
    let mut drag: Option<BlockDragState> = None;
    let lane_at = at(10., 2. * 48. + 20.);
    let fx = machine.down(m.arrange_hit(&frame, lane_at), lane_at, 1, NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    let fx = machine.drag(at(200., 2. * 48. + 20.), NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    let fx = machine.up(at(200., 2. * 48. + 20.), NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    assert!(drag.is_none());
    assert!(edit_calls(&f).is_empty(), "{:?}", f.calls());

    // Chords' block dropped on its lane's row stays on Chords (moved in
    // time), not on the track below.
    let chords = at(10., 48. + 10.);
    let fx = machine.down(m.arrange_hit(&frame, chords), chords, 1, NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    let fx = machine.drag(at(200., 2. * 48. + 20.), NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    let fx = machine.up(at(200., 2. * 48. + 20.), NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    let Some(EditCommand::Event {
        edit: EventEdit::Move {
            events, to_lane, ..
        },
    }) = f.gesture_edits().last().cloned()
    else {
        panic!("expected a move, got {:?}", f.gesture_edits());
    };
    assert_eq!(events, [1]);
    assert_eq!(to_lane, None, "never onto a lane row");

    // Bass's block, a row lower, merges into Chords on Chords' row.
    let bass = at(10., 3. * 48. + 10.);
    let fx = machine.down(m.arrange_hit(&frame, bass), bass, 1, NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    let fx = machine.drag(at(200., 48. + 20.), NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    let fx = machine.up(at(200., 48. + 20.), NONE);
    m.block_drag_events(&mut drag, &fx, &frame);
    let Some(EditCommand::Event {
        edit: EventEdit::Move { to_lane, .. },
    }) = f.gesture_edits().last().cloned()
    else {
        panic!("expected a move, got {:?}", f.gesture_edits());
    };
    assert_eq!(to_lane, Some(LaneRef { seq: 3, lane: 31 }));
}

/// `view()` scrolled right by `points`, as auto-scroll moves it mid-drag.
fn scrolled(points: f32) -> LaneView {
    LaneView {
        axis: TimeAxis::new(384., (points * 384.) as i64),
        ..view()
    }
}

/// Task 11 review: the Eraser's range starts at the tick pressed, not at
/// the press's body point read through the view after an auto-scroll.
#[test]
fn eraser_range_keeps_the_pressed_tick_through_an_auto_scroll() {
    let (f, mut m) = lane_on(
        FADER,
        vec![
            auto_row(50, 10 * 384, FADER, 0.5, S::Straight),
            auto_row(51, 120 * 384, FADER, 0.5, S::Straight),
            auto_row(52, 200 * 384, FADER, 0.5, S::Straight),
        ],
    );
    // Pressed at x 100 (tick 100·384); the view then scrolls 100 points
    // and the release is at x 50 (tick 150·384).
    let p = press(
        LaneHit::Empty { tick: 0, value: 0. },
        (100., 50.),
        Tool::Eraser,
        NONE,
    );
    m.lane_drag(3, 31, 0, p, (120., 50.), &view());
    m.lane_drag(3, 31, 0, p, (50., 50.), &scrolled(100.));
    assert!(m.lane_release((50., 50.), &scrolled(100.)));
    let expected = erase_command(StripLane::Automation(FADER), 100 * 384, 150 * 384).unwrap();
    assert_eq!(f.edits().last(), Some(&expected));
}

/// Task 11 review: the rubber band starts at the tick and value pressed,
/// and its corner on screen follows the scroll.
#[test]
fn band_keeps_the_pressed_tick_through_an_auto_scroll() {
    let (_, mut m) = lane_on(
        FADER,
        vec![
            auto_row(50, 10 * 384, FADER, 0.5, S::Straight),
            auto_row(51, 120 * 384, FADER, 0.5, S::Straight),
            auto_row(52, 180 * 384, FADER, 0.5, S::Straight),
        ],
    );
    // Values 0.7 (y 30) down to 0.3 (y 70) around the points' 0.5.
    let p = press(
        LaneHit::Empty { tick: 0, value: 0. },
        (100., 30.),
        Tool::Arrow,
        NONE,
    );
    m.lane_drag(3, 31, 0, p, (120., 70.), &view());
    m.lane_drag(3, 31, 0, p, (50., 70.), &scrolled(100.));
    let d = m.lane_drag_state().unwrap();
    assert_eq!(d.press.0, 100 * 384);
    assert!((d.press.1 - 0.7).abs() < 1e-6, "{:?}", d.press);
    assert_eq!(d.shown_from.0, 0., "the pressed tick is at x 0 now");
    assert!((d.shown_from.1 - 30.).abs() < 1e-3, "{:?}", d.shown_from);
    assert!(!m.lane_release((50., 70.), &scrolled(100.)));
    assert_eq!(m.lane_selection().iter().copied().collect::<Vec<_>>(), [51]);
}

#[test]
fn a_tracks_height_is_its_own() {
    let (f, mut m) = chords_with(vec![]);
    m.toggle_arrange_lanes(3, 31);
    assert_eq!(m.track_row_height(3, 31), 48.);
    m.set_track_row_height(3, 31, 120.);
    m.set_arrange_lane_height(3, 31, 0, 90.);
    assert_eq!(m.track_row_height(3, 31), 120.);
    assert_eq!(m.track_row_height(3, 30), 48., "the others keep theirs");
    // Rows: Groove 0, Chords 1, its lane 2, Bass 3.
    let g = Geometry {
        tall: m.arrange_row_heights(),
        ..Geometry::default()
    };
    assert_eq!(
        [g.row_top(1), g.row_top(2), g.row_top(3)],
        [48., 168., 258.]
    );
    m.set_track_row_height(3, 31, 5.);
    assert_eq!(m.track_row_height(3, 31), 48.);
    m.set_track_row_height(3, 31, 9_000.);
    m.set_track_row_height(3, 31, f32::NAN);
    m.set_track_row_height(3, 99, 100.);
    assert_eq!(m.track_row_height(3, 31), 400.);
    assert_eq!(m.layout().track_heights.len(), 1);
    assert!(edit_calls(&f).is_empty(), "a view setting, not an edit");
}

#[test]
fn track_and_tempo_heights_survive_save_and_reopen() {
    let (f, mut m) = chords_with(vec![]);
    m.set_track_row_height(3, 31, 90.);
    m.set_tempo_lane_height(130.);
    let save = |m: &mut DocumentModel| -> serde_json::Value {
        m.save_as(std::path::Path::new("/tmp/x/a.vizdaw")).unwrap();
        serde_json::from_str(&f.layout().unwrap()).unwrap()
    };
    let written = save(&mut m);
    assert_eq!(written["trackHeights"], serde_json::json!({"3:31": 90.0}));
    assert_eq!(written["tempoLaneHeight"], serde_json::json!(130.0));
    let mut again = model(&f);
    assert_eq!(again.track_row_height(3, 31), 90.);
    assert_eq!(again.arrange_top_band(), 0., "the lane is hidden");
    again.set_tempo_lane_shown(true);
    assert_eq!(again.arrange_top_band(), 130.);
    // The usual heights are not written.
    again.set_track_row_height(3, 31, 48.);
    again.set_tempo_lane_height(64.);
    let written = save(&mut again);
    assert!(written.get("trackHeights").is_none());
    assert!(written.get("tempoLaneHeight").is_none());
}

#[test]
fn damaged_track_and_tempo_heights_are_dropped_or_held() {
    let l = EditorLayout::decode(Some(
        r#"{"trackHeights": {"3:31": 1e30, "3:30": "tall", "3:32": -4}, "tempoLaneHeight": 1e30}"#,
    ));
    assert_eq!(l.track_heights.len(), 1);
    assert_eq!(l.track_heights["3:31"], 400.);
    assert_eq!(l.tempo_lane_height, 400.);
    let l = EditorLayout::decode(Some(r#"{"trackHeights": 5, "tempoLaneHeight": "tall"}"#));
    assert!(l.track_heights.is_empty());
    assert_eq!(l.tempo_lane_height, 64.);
}
