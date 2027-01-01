//! External MIDI destinations' strips in the Mix view (Swift
//! `MidiStripCells`), through GPUI's test platform with the scripted
//! session: the column's place and labels, fader and pan drags that
//! preview and commit once on release (and the press rules every drag
//! keeps), M, R, the typed boxes and the note-activity meter.

mod mixer_support;

use gpui::{TestAppContext, point, px};
use mixer_support::{Setup, setup};
use vizdaw_app::mixer::MidiStripMath;
use vizdaw_app::testing::{FakeSession, ext_dest, lane_row, mixer_fake};
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::mixer::{MidiLevelRow, MidiMixRow, MixerLevels};

/// Synth (1), Juno (7, external, unset), Bus 1 (2), Master.
fn fake() -> FakeSession {
    let f = mixer_fake();
    f.set_destinations(vec![ext_dest(7, "Juno", MidiMixRow::default())]);
    f
}

fn juno(cx: &mut TestAppContext) -> Setup {
    setup(cx, fake())
}

#[gpui::test]
fn a_midi_strip_sits_before_the_first_bus_with_the_swift_labels(cx: &mut TestAppContext) {
    let mut s = juno(cx);
    assert_eq!(
        s.fader_labels(),
        [
            "Fader of Synth",
            "Fader of Juno",
            "Fader of Bus 1",
            "Fader of Master"
        ]
    );
    assert!(s.find("text", "Juno").is_some());
    assert!(s.find("text", "MIDI").is_some(), "no channel");
    assert_eq!(s.value("slider", "Fader of Juno").as_deref(), Some("100"));
    assert_eq!(
        s.value("textfield", "Volume of Juno").as_deref(),
        Some("100")
    );
    assert_eq!(s.value("slider", "Pan knob of Juno").as_deref(), Some("C"));
    assert_eq!(s.value("textfield", "Pan of Juno").as_deref(), Some("C"));
    assert_eq!(s.value("button", "Mute Juno").as_deref(), Some("off"));
    let arm = s.element("button", "Record arm Juno");
    assert!(!arm.enabled, "no track plays Juno");
    assert!(s.find("button", "Solo Juno").is_none(), "no solo");
    assert!(s.find("menu", "Automation of Juno").is_none());
    s.faders_line_up();
    let drawn = s.view().read_with(&s.cx, |v, _| v.midi_drawn().to_vec());
    assert_eq!(drawn, [(7, 0.0)]);
}

#[gpui::test]
fn a_midi_fader_drag_previews_and_commits_once(cx: &mut TestAppContext) {
    let mut s = juno(cx);
    let at = s.fader_at("Fader of Juno");
    s.down(at);
    s.move_to(point(at.x, at.y - px(10.)), true);
    s.move_to(point(at.x, at.y - px(30.)), true);
    let previews = s.fake.midi_previews();
    assert!(!previews.is_empty());
    assert!(
        previews
            .iter()
            .all(|p| p.0 == 7 && p.1.is_some() && p.2.is_none()),
        "{previews:?}"
    );
    assert!(s.fake.midi_mixes().is_empty(), "nothing committed yet");
    let shown = s.value("slider", "Fader of Juno").unwrap();
    assert_ne!(shown, "100", "the draft shows");
    s.up(point(at.x, at.y - px(30.)), 1);
    let mixes = s.fake.midi_mixes();
    assert_eq!(mixes.len(), 1, "{mixes:?}");
    assert_eq!(mixes[0].0, 7);
    assert_eq!(mixes[0].1.volume.map(|v| v.to_string()), Some(shown));
    assert_eq!(mixes[0].1.pan, None);
    assert!(!s.pressed());
}

#[gpui::test]
fn a_midi_pan_drag_previews_the_pan_and_commits_once(cx: &mut TestAppContext) {
    let mut s = juno(cx);
    let at = s.element("slider", "Pan knob of Juno").bounds.center();
    s.drag_up(at);
    let previews = s.fake.midi_previews();
    assert!(!previews.is_empty());
    assert!(
        previews
            .iter()
            .all(|p| p.0 == 7 && p.1.is_none() && p.2.is_some()),
        "{previews:?}"
    );
    let mixes = s.fake.midi_mixes();
    assert_eq!(mixes.len(), 1, "{mixes:?}");
    assert!(
        mixes[0]
            .1
            .pan
            .is_some_and(|p| p > MidiStripMath::PAN_CENTRE)
    );
}

#[gpui::test]
fn midi_presses_and_releases_in_one_frame_leave_no_drag_open(cx: &mut TestAppContext) {
    let mut s = juno(cx);
    let fader = s.fader_at("Fader of Juno");
    s.press_and_release_in_one_frame(fader);
    assert!(!s.pressed(), "the fader's press is gone");
    let knob = s.element("slider", "Pan knob of Juno").bounds.center();
    s.press_and_release_in_one_frame(knob);
    assert!(!s.pressed(), "the knob's press is gone");
    assert!(s.fake.midi_previews().is_empty());
    assert!(s.fake.midi_mixes().is_empty());
}

#[gpui::test]
fn a_midi_drag_whose_mouse_up_was_lost_commits_at_the_next_press(cx: &mut TestAppContext) {
    let mut s = juno(cx);
    let at = s.fader_at("Fader of Juno");
    s.down(at);
    s.move_to(point(at.x, at.y - px(10.)), true);
    s.move_to(point(at.x, at.y - px(30.)), true);
    // The up never came. The next press, anywhere (here the bar), ends
    // the drag at once: its volume commits once, and dragging on from
    // there previews nothing.
    let elsewhere = s.element("button", "Add Bus").bounds.center();
    s.down(elsewhere);
    assert!(!s.pressed(), "the press ended the drag");
    assert_eq!(s.fake.midi_mixes().len(), 1);
    let previews = s.fake.midi_previews().len();
    s.move_to(point(elsewhere.x, elsewhere.y + px(40.)), true);
    s.up(point(elsewhere.x, elsewhere.y + px(40.)), 1);
    assert_eq!(s.fake.midi_previews().len(), previews, "nothing more moved");
    // A lost up followed by a click on M: the volume commits, then M
    // builds on it.
    let at = s.fader_at("Fader of Juno");
    s.down(at);
    s.move_to(point(at.x, at.y - px(10.)), true);
    s.move_to(point(at.x, at.y - px(20.)), true);
    s.click("button", "Mute Juno");
    assert!(!s.pressed());
    let mixes = s.fake.midi_mixes();
    assert_eq!(mixes.len(), 3, "{mixes:?}");
    assert!(!mixes[1].1.mute);
    assert!(mixes[2].1.mute);
}

#[gpui::test]
fn a_move_without_the_button_lifts_the_midi_drag(cx: &mut TestAppContext) {
    let mut s = juno(cx);
    let at = s.fader_at("Fader of Juno");
    s.down(at);
    s.move_to(point(at.x, at.y - px(10.)), true);
    s.move_to(point(at.x, at.y - px(30.)), true);
    s.move_to(point(at.x, at.y - px(40.)), false);
    assert!(!s.pressed());
    assert_eq!(s.fake.midi_mixes().len(), 1);
}

#[gpui::test]
fn mute_arm_and_the_typed_boxes_commit(cx: &mut TestAppContext) {
    let f = fake();
    let mut keys = lane_row(40, "Keys", false);
    keys.midi_dest = Some(7);
    f.set_lanes(3, vec![keys]);
    let mut s = setup(cx, f);
    s.click("button", "Mute Juno");
    assert!(s.fake.midi_mixes().last().unwrap().1.mute);
    assert_eq!(s.value("button", "Mute Juno").as_deref(), Some("on"));
    // R names and arms the track that plays Juno.
    s.click("button", "Record arm Keys");
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Lane {
            edit: LaneEdit::SetFlags {
                seq: 3,
                lane: 40,
                mute: None,
                solo: None,
                arm: Some(true),
            }
        })
    );
    s.click("textfield", "Volume of Juno");
    s.cx.simulate_input("90");
    s.cx.simulate_keystrokes("enter");
    s.cx.run_until_parked();
    assert_eq!(s.fake.midi_mixes().last().unwrap().1.volume, Some(90));
    s.click("textfield", "Pan of Juno");
    s.cx.simulate_input("L 10");
    s.cx.simulate_keystrokes("enter");
    s.cx.run_until_parked();
    assert_eq!(s.fake.midi_mixes().last().unwrap().1.pan, Some(54));
    let n = s.fake.midi_mixes().len();
    s.click("textfield", "Volume of Juno");
    s.cx.simulate_input("200");
    s.cx.simulate_keystrokes("enter");
    s.cx.run_until_parked();
    assert_eq!(s.fake.midi_mixes().len(), n);
    assert_eq!(s.status().as_deref(), Some(MidiStripMath::VOLUME_HINT));
}

#[gpui::test]
fn the_activity_meter_shows_the_notes_going_out(cx: &mut TestAppContext) {
    let mut s = juno(cx);
    s.fake.set_levels(MixerLevels {
        meters: vec![],
        dsp_load: 0.,
        dsp_peak: 0.,
        latency_frames: 0,
        faulted: vec![],
        midi: vec![MidiLevelRow {
            dest: 7,
            velocity: 127,
        }],
    });
    s.period();
    let drawn = s.view().read_with(&s.cx, |v, _| v.midi_drawn().to_vec());
    assert_eq!(drawn.len(), 1);
    assert!(drawn[0].1 > 0.9, "{drawn:?}");
}

// The MIDI FX section (Swift `StripMidiFx`, `MidiFxSlot`, `InputFxSettings`).

use vizdaw_app::input_fx::SECTION_ON_CHANNEL;
use vizdaw_ffi::input_fx::{InputFxKindRow, InputFxRow};

fn transpose(bypass: bool) -> InputFxRow {
    InputFxRow {
        kind: InputFxKindRow::Transpose { semitones: 12 },
        bypass,
    }
}

fn velocity() -> InputFxRow {
    InputFxRow {
        kind: InputFxKindRow::Velocity {
            scale: 100,
            offset: 0,
            min: 1,
            max: 127,
            fixed: None,
        },
        bypass: false,
    }
}

fn set_input_fx(lane: u64, chain: Vec<InputFxRow>) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetInputFx {
            seq: 3,
            lane,
            chain,
        },
    }
}

/// "Rack" (7, external) played by "Keys" (31), whose chain is
/// `[Transpose +12]`.
fn rack(chain: Vec<InputFxRow>) -> FakeSession {
    let f = mixer_fake();
    f.set_destinations(vec![ext_dest(7, "Rack", MidiMixRow::default())]);
    let mut keys = lane_row(31, "Keys", false);
    keys.midi_dest = Some(7);
    keys.input_fx = chain;
    f.set_lanes(3, vec![keys]);
    f
}

fn edits_of_chain(s: &Setup) -> Vec<EditCommand> {
    s.fake
        .edits()
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                EditCommand::Lane {
                    edit: LaneEdit::SetInputFx { .. }
                }
            )
        })
        .collect()
}

#[gpui::test]
fn the_midi_strip_shows_the_midi_fx_section(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false)]));
    assert_eq!(s.value("group", "MIDI FX of Keys").as_deref(), Some("on"));
    assert_eq!(s.value("button", "Transpose, +12").as_deref(), Some("on"));
    assert!(s.find("button", "Add a MIDI effect to Keys").is_some());
    // The section sits under the header, above the pan.
    let fx = s.element("button", "Transpose, +12").bounds;
    let pan = s.element("slider", "Pan knob of Rack").bounds;
    assert!(fx.bottom() <= pan.top(), "{fx:?} {pan:?}");
}

#[gpui::test]
fn the_bypass_dot_edits_once(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false)]));
    s.click("button", "Bypass Transpose");
    assert_eq!(s.fake.edits(), [set_input_fx(31, vec![transpose(true)])]);
}

#[gpui::test]
fn plus_opens_the_effect_menu_and_adds(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false)]));
    s.click("button", "Add a MIDI effect to Keys");
    assert_eq!(
        s.titles(),
        [
            "Arpeggiator",
            "Transpose",
            "Velocity",
            "Chord",
            "Input Quantize",
            "Euclidean"
        ]
    );
    s.click("menuitem", "Chord");
    assert_eq!(
        s.fake.edits(),
        [set_input_fx(
            31,
            vec![
                transpose(false),
                InputFxRow {
                    kind: InputFxKindRow::Chord {
                        intervals: vec![4, 7]
                    },
                    bypass: false
                }
            ]
        )]
    );
    assert!(s.titles().is_empty(), "the menu closed");
}

#[gpui::test]
fn a_slot_click_shows_its_popover_and_remove_removes(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false)]));
    s.click("button", "Transpose, +12");
    assert!(s.find("text", "Transpose").is_some(), "the popover's title");
    assert!(s.find("checkbox", "Bypass").is_some());
    s.click("button", "Remove Transpose");
    assert_eq!(s.fake.edits(), [set_input_fx(31, vec![])]);
    assert!(s.find("button", "Remove Transpose").is_none(), "closed");
    assert!(s.model(|d| d.input_fx().settings().is_none()));
}

#[gpui::test]
fn the_popovers_bypass_toggle_edits_and_a_click_outside_closes_it(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false)]));
    s.click("button", "Transpose, +12");
    s.click("checkbox", "Bypass");
    assert_eq!(s.fake.edits(), [set_input_fx(31, vec![transpose(true)])]);
    assert!(s.find("button", "Remove Transpose").is_some(), "still open");
    s.click("button", "Add Bus");
    assert!(s.find("button", "Remove Transpose").is_none(), "closed");
    assert!(s.model(|d| d.input_fx().settings().is_none()));
}

#[gpui::test]
fn under_the_channel_plus_and_a_slot_open_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false)]));
    s.cx.update(|_, cx| vizdaw_gpui::control::pump(&NoCalls, cx));
    s.click("button", "Add a MIDI effect to Keys");
    assert!(s.titles().is_empty(), "no menu");
    assert_eq!(s.status().as_deref(), Some(SECTION_ON_CHANNEL));
    s.show_status_cleared();
    s.click("button", "Transpose, +12");
    assert!(s.find("button", "Remove Transpose").is_none(), "no popover");
    assert_eq!(s.status().as_deref(), Some(SECTION_ON_CHANNEL));
    assert!(s.fake.edits().is_empty());
    // The dot is a plain toggle: it still edits.
    s.click("button", "Bypass Transpose");
    assert_eq!(s.fake.edits(), [set_input_fx(31, vec![transpose(true)])]);
}

#[gpui::test]
fn a_strip_with_no_track_disables_plus(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let plus = s.element("button", "Add a MIDI effect");
    assert!(!plus.enabled);
    s.click("button", "Add a MIDI effect");
    assert!(s.titles().is_empty());
    assert!(s.fake.edits().is_empty());
    assert_eq!(s.value("group", "MIDI FX of Juno").as_deref(), Some("off"));
}

/// Controller ruling 1: a click acts on the strip that was clicked, never
/// on the track that was open before.
#[gpui::test]
fn a_click_acts_on_its_own_strip_not_the_one_opened_before(cx: &mut TestAppContext) {
    let f = mixer_fake();
    f.set_destinations(vec![
        ext_dest(7, "Rack", MidiMixRow::default()),
        ext_dest(8, "Juno", MidiMixRow::default()),
    ]);
    let mut keys = lane_row(31, "Keys", false);
    keys.midi_dest = Some(7);
    keys.input_fx = vec![transpose(false)];
    let mut pad = lane_row(32, "Pad", false);
    pad.midi_dest = Some(8);
    pad.input_fx = vec![velocity()];
    f.set_lanes(3, vec![keys, pad]);
    let mut s = setup(cx, f);
    // Open strip A's chain (its slot's popover), close the popover, then
    // press strip B's dot.
    s.click("button", "Transpose, +12");
    assert_eq!(s.model(|d| d.input_fx().lane()), Some(31));
    s.click("button", "Add Bus");
    s.click("button", "Bypass Velocity");
    let mut v = velocity();
    v.bypass = true;
    assert_eq!(s.fake.edits(), [set_input_fx(32, vec![v])]);
    assert_eq!(s.model(|d| d.input_fx().lane()), Some(32));
    // The same for the menu: B's "+" adds to B.
    s.click("button", "Add a MIDI effect to Keys");
    s.click("menuitem", "Chord");
    let last = edits_of_chain(&s).pop().unwrap();
    let EditCommand::Lane {
        edit: LaneEdit::SetInputFx { lane, chain, .. },
    } = last
    else {
        unreachable!()
    };
    assert_eq!(lane, 31, "A's own plus adds to A");
    assert_eq!(chain.len(), 2);
    // The pad's popover removes from the pad.
    s.click("button", "Velocity, \u{D7}100% +0");
    s.click("button", "Remove Velocity");
    assert_eq!(edits_of_chain(&s).pop(), Some(set_input_fx(32, vec![])));
}

struct NoCalls;

impl vizdaw_gpui::control::CallSource for NoCalls {
    fn next_call(&self) -> Option<core_control::server::Call> {
        None
    }
    fn reply(&self, _: u64, _: Result<serde_json::Value, core_control::ControlError>) -> bool {
        true
    }
}

#[gpui::test]
fn escape_closes_the_midi_fx_plus_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false)]));
    s.click("button", "Add a MIDI effect to Keys");
    assert!(!s.titles().is_empty());
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    assert!(s.titles().is_empty(), "the menu closed");
    assert!(s.fake.edits().is_empty());
}

#[gpui::test]
fn escape_closes_the_midi_fx_popover(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false)]));
    s.click("button", "Transpose, +12");
    assert!(s.model(|d| d.input_fx().settings().is_some()));
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    assert!(s.model(|d| d.input_fx().settings().is_none()));
    assert!(s.find("button", "Remove Transpose").is_none(), "closed");
    assert!(s.fake.edits().is_empty());
    // A popover of a placement with no view here is left alone.
    let p = vizdaw_app::mixer::MixerPlacement::Pane;
    let key = s.model(|d| d.input_fx().lane()).unwrap();
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, _| {
        a.store.with_document(doc, |d, _| {
            d.midi_fx_click_slot(0, key, key, p, false);
        });
    });
    assert_eq!(
        s.model(|d| d.input_fx().settings().map(|x| x.placement)),
        Some(p)
    );
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    assert_eq!(
        s.model(|d| d.input_fx().settings().map(|x| x.placement)),
        Some(p)
    );
}

// Dragging a slot (Swift `MidiFxSlot`'s drag and drop): as the inserts'.

/// The slots' pitch: a drag moves an effect one place per this much.
const PITCH: f32 = 22.;

fn fx_drag(s: &mut Setup) -> Option<vizdaw_gpui::mixer_view::FxDrag> {
    s.view().read_with(&s.cx, |v, _| v.fx_drag())
}

/// A new snapshot in which Keys (31) holds `chain`, as an Undo or the
/// Co-Producer brings: not an edit of this view. In the caller's update,
/// so no frame comes between it and what follows there.
fn snapshot_with(s: &Setup, chain: Vec<InputFxRow>) -> impl FnOnce(&mut gpui::App) + use<> {
    let (fake, app, doc) = (s.fake.clone(), s.app.clone(), s.doc());
    move |cx| {
        let mut lanes = fake.lanes_of(3);
        lanes.iter_mut().find(|l| l.id == 31).unwrap().input_fx = chain;
        fake.set_lanes(3, lanes);
        let mut snap = fake.snap();
        app.update(cx, |a, cx| {
            a.store.with_document(doc, |d, _| {
                snap.version = snap.version.max(d.snapshot().version) + 1;
                d.apply(snap)
            });
            cx.notify();
        });
    }
}

#[gpui::test]
fn dragging_an_effect_moves_it_in_one_step(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false), velocity()]));
    let fx = s.element("button", "Transpose, +12").bounds.center();
    // A click is no drag: it shows the popover.
    s.down(fx);
    s.up(fx, 1);
    assert!(s.model(|d| d.input_fx().settings().is_some()), "a click");
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    s.down(fx);
    s.move_to(point(fx.x, fx.y + px(1.)), true);
    assert_eq!(
        fx_drag(&mut s).and_then(|d| d.over),
        None,
        "not moved far enough"
    );
    s.move_to(point(fx.x, fx.y + px(PITCH)), true);
    let d = fx_drag(&mut s).expect("a drag");
    assert_eq!((d.lane, d.from, d.over), (31, 0, Some(1)));
    assert!(edits_of_chain(&s).is_empty(), "nothing until the drop");
    // Far below: still the last place.
    s.move_to(point(fx.x, fx.y + px(200.)), true);
    assert_eq!(fx_drag(&mut s).and_then(|d| d.over), Some(1));
    s.up(point(fx.x, fx.y + px(200.)), 1);
    assert_eq!(
        edits_of_chain(&s),
        [set_input_fx(31, vec![velocity(), transpose(false)])]
    );
    assert!(fx_drag(&mut s).is_none());
    assert!(s.model(|d| d.input_fx().settings().is_none()), "no popover");
    let t = s.element("button", "Transpose, +12").bounds.origin.y;
    let v = s
        .element("button", "Velocity, \u{D7}100% +0")
        .bounds
        .origin
        .y;
    assert!(v < t, "moved");
    // That release was over no slot, so no click took it: the next
    // press starts afresh and its click shows the popover.
    s.click("button", "Transpose, +12");
    assert!(s.model(|d| d.input_fx().settings().is_some()));
}

#[gpui::test]
fn an_effect_dropped_where_it_was_moves_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false), velocity()]));
    let fx = s.element("button", "Transpose, +12").bounds.center();
    s.down(fx);
    s.move_to(point(fx.x, fx.y + px(PITCH)), true);
    s.move_to(point(fx.x, fx.y + px(1.)), true);
    s.up(point(fx.x, fx.y + px(1.)), 1);
    assert!(edits_of_chain(&s).is_empty(), "back in its place");
    // The release over its own slot came after a drag: no click.
    assert!(
        s.model(|d| d.input_fx().settings().is_none()),
        "a drag shows no popover"
    );
    // The mouse-up went elsewhere (a move without the button): the drag
    // ends and nothing moves.
    s.down(fx);
    s.move_to(point(fx.x, fx.y + px(PITCH)), true);
    s.move_to(point(fx.x, fx.y + px(PITCH)), false);
    assert!(fx_drag(&mut s).is_none());
    s.up(point(fx.x, fx.y + px(PITCH)), 1);
    assert!(edits_of_chain(&s).is_empty());
    // The up never came (something swallowed it): the next press, on the
    // strip's mute, ends the drag and drops nothing.
    s.down(fx);
    s.move_to(point(fx.x, fx.y + px(PITCH)), true);
    assert_eq!(fx_drag(&mut s).and_then(|d| d.over), Some(1));
    s.click("button", "Mute Rack");
    assert!(fx_drag(&mut s).is_none());
    assert!(edits_of_chain(&s).is_empty());
    let mutes = s.fake.edits().len();
    // A drag is no bypass either: dragged from the dot and back.
    let dot = s.element("button", "Bypass Transpose").bounds.center();
    s.down(dot);
    s.move_to(point(dot.x, dot.y + px(PITCH)), true);
    s.move_to(dot, true);
    s.up(dot, 1);
    assert_eq!(s.fake.edits().len(), mutes, "{:?}", s.fake.edits());
    // A click after all that still shows the popover.
    s.click("button", "Transpose, +12");
    assert!(s.model(|d| d.input_fx().settings().is_some()));
}

/// Pre-flight F4: a drag moves the effect it was pressed on. A snapshot
/// that brings another chain of the same length (an Undo, the
/// Co-Producer) ends it: the drop sends nothing.
#[gpui::test]
fn a_chain_changed_mid_drag_moves_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false), velocity()]));
    let fx = s.element("button", "Transpose, +12").bounds.center();
    // The snapshot and the drop with no frame between them: the drop
    // itself compares the chain.
    s.down(fx);
    s.move_to(point(fx.x, fx.y + px(PITCH)), true);
    assert_eq!(fx_drag(&mut s).and_then(|d| d.over), Some(1));
    let up = point(fx.x, fx.y + px(PITCH));
    let swap = snapshot_with(&s, vec![velocity(), transpose(false)]);
    s.cx.update(|w, cx| {
        swap(cx);
        w.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position: up,
                modifiers: gpui::Modifiers::none(),
                click_count: 1,
            }),
            cx,
        );
    });
    s.cx.run_until_parked();
    assert!(edits_of_chain(&s).is_empty(), "{:?}", s.fake.edits());
    assert!(fx_drag(&mut s).is_none());
    // A frame between them: the drag ends with the snapshot, and the
    // insertion mark goes.
    let fx = s
        .element("button", "Velocity, \u{D7}100% +0")
        .bounds
        .center();
    s.down(fx);
    s.move_to(point(fx.x, fx.y + px(PITCH)), true);
    assert!(fx_drag(&mut s).is_some());
    let bypassed = snapshot_with(&s, vec![transpose(true), velocity()]);
    s.cx.update(|_, cx| bypassed(cx));
    s.cx.run_until_parked();
    assert!(fx_drag(&mut s).is_none(), "ended by the snapshot");
    s.up(point(fx.x, fx.y + px(PITCH)), 1);
    assert!(edits_of_chain(&s).is_empty());
}

/// Two tracks play through the one strip, and the strip shows Keys (31)
/// until Pads (32) is armed. A slot drag pressed on Keys ends when the
/// strip shows Pads: its release reorders nothing, and Pads' own slots
/// are not marked.
#[gpui::test]
fn a_drag_ends_when_its_strip_shows_another_track(cx: &mut TestAppContext) {
    let f = mixer_fake();
    f.set_destinations(vec![ext_dest(7, "Rack", MidiMixRow::default())]);
    let mut keys = lane_row(31, "Keys", false);
    keys.midi_dest = Some(7);
    keys.input_fx = vec![transpose(false), velocity()];
    let mut pads = lane_row(32, "Pads", false);
    pads.midi_dest = Some(7);
    pads.input_fx = vec![velocity(), transpose(false)];
    f.set_lanes(3, vec![keys, pads]);
    let mut s = setup(cx, f);
    let fx = s.element("button", "Transpose, +12").bounds.center();
    s.down(fx);
    s.move_to(point(fx.x, fx.y + px(PITCH)), true);
    assert_eq!(fx_drag(&mut s).and_then(|d| d.over), Some(1));
    // Pads is armed: the strip shows it, with the key unchanged.
    let (fake, app, doc) = (s.fake.clone(), s.app.clone(), s.doc());
    s.cx.update(|_, cx| {
        let mut lanes = fake.lanes_of(3);
        lanes.iter_mut().find(|l| l.id == 32).unwrap().arm = true;
        fake.set_lanes(3, lanes);
        let mut snap = fake.snap();
        app.update(cx, |a, cx| {
            a.store.with_document(doc, |d, _| {
                snap.version = snap.version.max(d.snapshot().version) + 1;
                d.apply(snap)
            });
            cx.notify();
        });
    });
    s.cx.run_until_parked();
    assert!(fx_drag(&mut s).is_none(), "ended with the strip's track");
    s.up(point(fx.x, fx.y + px(PITCH)), 1);
    assert!(edits_of_chain(&s).is_empty(), "{:?}", s.fake.edits());
}

#[gpui::test]
fn the_mode_toggle_flips_acts_on_once_and_shows_the_mode(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::FxActsOnRow;
    let mut s = setup(cx, rack(vec![transpose(false)]));
    assert_eq!(
        s.value("button", "MIDI FX mode of Keys").as_deref(),
        Some("input")
    );
    s.click("button", "MIDI FX mode of Keys");
    assert_eq!(
        s.fake.edits(),
        [EditCommand::Lane {
            edit: LaneEdit::SetFxActsOn {
                seq: 3,
                lane: 31,
                acts_on: FxActsOnRow::Playback,
            }
        }]
    );
    assert_eq!(
        s.value("button", "MIDI FX mode of Keys").as_deref(),
        Some("playback")
    );
    s.click("button", "MIDI FX mode of Keys");
    assert_eq!(s.fake.edits().len(), 2);
}

#[gpui::test]
fn the_heading_draws_the_play_icon_only_in_playback_mode(cx: &mut TestAppContext) {
    use vizdaw_app::app_icon::AppIcon;
    fn plays(s: &mut Setup) -> usize {
        let icons = s
            .window
            .read_with(&s.cx, |v, _| v.registry().borrow().icons().to_vec())
            .unwrap();
        let heading = s.element("group", "MIDI FX of Keys").bounds;
        icons
            .iter()
            .filter(|i| i.icon == AppIcon::Play && heading.contains(&i.bounds.center()))
            .count()
    }
    let mut s = setup(cx, rack(vec![transpose(false)]));
    assert_eq!(plays(&mut s), 0, "input mode: no icon");
    s.click("button", "MIDI FX mode of Keys");
    assert_eq!(plays(&mut s), 1, "playback mode: the Play icon");
    s.click("button", "MIDI FX mode of Keys");
    assert_eq!(plays(&mut s), 0, "back to input mode");
}

/// The strip hides in the same frame as the drop (hide and lock, Task 9):
/// no draw ended the drag yet, and the drop itself moves nothing.
#[gpui::test]
fn an_effect_dropped_in_the_frame_its_strip_hides_moves_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![transpose(false), velocity()]));
    let fx = s.element("button", "Transpose, +12").bounds.center();
    let to = point(fx.x, fx.y + px(PITCH));
    s.down(fx);
    s.move_to(to, true);
    assert_eq!(fx_drag(&mut s).and_then(|d| d.over), Some(1));
    let mut lanes = s.fake.lanes_of(3);
    lanes.iter_mut().find(|l| l.id == 31).unwrap().hidden = true;
    s.fake.set_lanes(3, lanes);
    let mut snap = s.fake.snap();
    let (app, doc) = (s.app.clone(), s.doc());
    s.cx.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.store.with_document(doc, |d, _| {
                snap.version = snap.version.max(d.snapshot().version) + 1;
                d.apply(snap);
                d.with_mixer(|m, d| m.refresh_if_needed(d));
            });
            cx.notify();
        });
        let up = gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position: to,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
        };
        w.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
    });
    s.cx.run_until_parked();
    assert!(edits_of_chain(&s).is_empty(), "{:?}", s.fake.edits());
}

/// Rack stays for a track of another sequence: a MIDI effect menu left
/// open when Keys hides is closed, and does not come back with it.
#[gpui::test]
fn a_midi_effect_menu_closes_when_its_track_hides(cx: &mut TestAppContext) {
    for slot in [false, true] {
        let f = rack(vec![transpose(false)]);
        let mut other = lane_row(10, "Pads", false);
        other.midi_dest = Some(7);
        f.set_lanes(1, vec![other]);
        let mut s = setup(cx, f);
        if slot {
            s.right_click("button", "Transpose, +12");
        } else {
            s.click("button", "Add a MIDI effect to Keys");
        }
        assert!(!s.titles().is_empty(), "open");
        for hidden in [true, false] {
            let doc = s.doc();
            s.app.update(&mut s.cx, |a, cx| {
                a.store.with_document(doc, |d, _| {
                    d.edit(EditCommand::Lane {
                        edit: LaneEdit::SetHidden {
                            seq: 3,
                            lanes: vec![31],
                            hidden,
                        },
                    });
                    d.with_mixer(|m, d| m.refresh_if_needed(d));
                });
                cx.notify();
            });
            s.cx.run_until_parked();
            assert!(s.find("slider", "Fader of Rack").is_some());
            let shown = s.find("button", "Transpose, +12").is_some();
            assert_eq!(shown, !hidden);
            assert!(s.titles().is_empty(), "slot {slot}, hidden {hidden}");
        }
    }
}
