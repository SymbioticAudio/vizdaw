//! The left pane's Channel Strip in the Arrange view (Swift
//! `LeftStripPane`, `StripFocus`), through GPUI's test platform with the
//! scripted session: the strip follows the focused track (the selection,
//! else the armed tracks) and shows its audio path's, instrument's,
//! Built-in Synth's or MIDI strip; the Swift note with nothing focused and
//! the inspector's placeholder for a track with no strip; one strip sized
//! to the pane, scrolling down when the pane is too short; and its drags,
//! through the shared controls, keep the mixer's placement rules.

mod mixer_support;

use gpui::{Entity, TestAppContext, point, px};
use mixer_support::{Setup, setup};
use vizdaw_app::commands;
use vizdaw_app::mixer::MixerPlacement;
use vizdaw_app::testing::{FakeSession, dest_row, ext_dest, lane_row, mixer_fake, strip_row};
use vizdaw_ffi::automation::GesturePhaseRow as G;
use vizdaw_ffi::events::AutomationTargetRow as T;
use vizdaw_ffi::mixer::{BusRow, MidiMixRow, MixerSnapshot, StripKindRow};
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_gpui::mixer_view::MixerView;

const NOTE: &str = "Select a track to see its channel strip.";

/// Song (3): Keys (40, the built-in synth, 5), Vox (41, audio path 9),
/// Juno 2 (45, external Juno 7), Juno track (42, Juno too), Chords (43,
/// MIDI, no destination), Empty (44, an audio track with no path). Strips: Synth (1, built-in
/// synth), Audio 1 (3, path 9), Bus 1 (2), Master.
fn fake() -> FakeSession {
    let f = mixer_fake();
    f.set_mixer(MixerSnapshot {
        version: 0,
        strips: vec![
            strip_row(1, "Synth", StripKindRow::BuiltinSynth),
            strip_row(3, "Audio 1", StripKindRow::AudioPath { path: 9 }),
            strip_row(2, "Bus 1", StripKindRow::Bus),
            strip_row(0, "Master", StripKindRow::Master),
        ],
        buses: vec![BusRow {
            id: 2,
            name: "Bus 1".into(),
        }],
        groups: vec![],
        vcas: vec![],
    });
    f.set_destinations(vec![
        dest_row(5, "Built-in Synth"),
        ext_dest(7, "Juno", MidiMixRow::default()),
    ]);
    let mut keys = lane_row(40, "Keys", false);
    keys.midi_dest = Some(5);
    let mut vox = lane_row(41, "Vox", false);
    vox.kind = TrackKindRow::Audio;
    vox.audio_out = Some(9);
    let mut juno2 = lane_row(45, "Juno 2", false);
    juno2.midi_dest = Some(7);
    let mut juno = lane_row(42, "Juno track", false);
    juno.midi_dest = Some(7);
    let chords = lane_row(43, "Chords", false);
    let mut empty = lane_row(44, "Empty", false);
    empty.kind = TrackKindRow::Audio;
    f.set_lanes(3, vec![keys, vox, juno2, juno, chords, empty]);
    f
}

/// The demo window in the Arrange view (the left pane shows the Channel
/// Strip), nothing selected or armed.
fn arrange(cx: &mut TestAppContext) -> Setup {
    let mut s = setup(cx, fake());
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_arrange"));
    s.cx.run_until_parked();
    s.fake.clear_gestures();
    s
}

fn select(s: &mut Setup, lane: u64) {
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store
            .with_document(doc, |d, _| d.select_track(lane, false));
        cx.notify();
    });
    s.cx.run_until_parked();
}

fn strip_view(s: &mut Setup) -> Option<Entity<MixerView>> {
    s.window
        .read_with(&s.cx, |v, _| v.mixer_view(MixerPlacement::Strip))
        .unwrap()
}

fn left(s: &mut Setup) -> gpui::Bounds<gpui::Pixels> {
    s.element("group", "Left Pane").bounds
}

/// The left pane's strip has a press open.
fn strip_pressed(s: &mut Setup) -> bool {
    s.model(|d| {
        d.mixer().is_some_and(|m| {
            m.pressed(MixerPlacement::Strip).is_some()
                || m.midi_pressed(MixerPlacement::Strip).is_some()
        })
    })
}

#[gpui::test]
fn nothing_focused_shows_the_swift_note(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    assert!(s.find("text", NOTE).is_some());
    assert!(
        !s.elements()
            .iter()
            .any(|e| e.label.starts_with("Level of ")),
        "no strip"
    );
    assert!(strip_view(&mut s).is_none(), "no placement");
}

#[gpui::test]
fn a_selected_track_shows_the_strip_it_plays_through(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    // The built-in synth's track: the one Built-in Synth strip.
    select(&mut s, 40);
    assert!(s.find("text", NOTE).is_none());
    assert_eq!(s.fader_labels(), ["Fader of Synth"]);
    assert!(s.find("textfield", "Level of Synth").is_some());
    assert!(s.find("button", "Add Bus").is_none(), "no bar");
    let pane = left(&mut s);
    let fader = s.element("slider", "Fader of Synth").bounds;
    assert!(
        pane.contains(&fader.origin) && pane.contains(&fader.bottom_right()),
        "the strip {fader:?} is in the pane {pane:?}"
    );
    assert!(strip_view(&mut s).is_some());
    // An audio track: its path's strip.
    select(&mut s, 41);
    assert_eq!(s.fader_labels(), ["Fader of Audio 1"]);
    // A track with no strip: the inspector's placeholder.
    select(&mut s, 44);
    assert!(s.fader_labels().is_empty());
    assert_eq!(s.value("text", "Name").as_deref(), Some("Empty"));
}

/// A new track is selected before the mixer was read again (the read came
/// back busy, or simply later): the pane shows its strip once the mixer
/// has it, whatever was shown before.
#[gpui::test]
fn a_new_track_picked_before_the_mixer_is_read_gets_its_strip(cx: &mut TestAppContext) {
    for from in [40, 44] {
        let mut s = arrange(cx);
        // The mixer is read, then the pane shows `from`.
        select(&mut s, 40);
        select(&mut s, from);
        s.fake.edit_mixer(|m| {
            m.strips.insert(
                2,
                strip_row(8, "Audio 2", StripKindRow::AudioPath { path: 10 }),
            )
        });
        let mut lanes = s.model(|d| d.lanes().to_vec());
        let mut new = lane_row(46, "New", false);
        new.kind = TrackKindRow::Audio;
        new.audio_out = Some(10);
        lanes.push(new);
        s.fake.set_lanes(3, lanes);
        let mut next = s.fake.snap();
        next.version += 1;
        s.fake.bump(next);
        let doc = s.doc();
        s.app.update(&mut s.cx, |a, cx| {
            a.store.with_document(doc, |d, _| {
                commands::run("track.new_midi", &[], d).unwrap();
                d.select_track(46, false);
            });
            cx.notify();
        });
        s.cx.run_until_parked();
        s.cx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        s.cx.run_until_parked();
        assert_eq!(s.fader_labels(), ["Fader of Audio 2"], "from {from:?}");
    }
}

#[gpui::test]
fn the_armed_tracks_lead_when_nothing_is_selected(cx: &mut TestAppContext) {
    let f = fake();
    let mut keys = lane_row(40, "Keys", false);
    keys.midi_dest = Some(5);
    let mut vox = lane_row(41, "Vox", false);
    vox.kind = TrackKindRow::Audio;
    vox.audio_out = Some(9);
    vox.arm = true;
    f.set_lanes(3, vec![keys, vox]);
    let mut s = setup(cx, f);
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_arrange"));
    s.cx.run_until_parked();
    assert_eq!(s.fader_labels(), ["Fader of Audio 1"]);
    // The selection wins over the armed tracks.
    select(&mut s, 40);
    assert_eq!(s.fader_labels(), ["Fader of Synth"]);
}

#[gpui::test]
fn a_midi_track_shows_its_destination_strip(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 42);
    assert_eq!(s.fader_labels(), ["Fader of Juno"]);
    // The name is the destination menu (the tests below).
    assert_eq!(
        strip_menu_value(&mut s, "Destination of Juno track").as_deref(),
        Some("Juno")
    );
    assert!(s.find("text", "Juno").is_none());
    // R arms the focused track (the mixer's would arm Juno 2, the first
    // that plays Juno).
    assert!(s.find("button", "Record arm Juno 2").is_none());
    let arm = s.element("button", "Record arm Juno track");
    assert!(arm.enabled);
    s.click("button", "Record arm Juno track");
    assert!(
        s.fake.edits().iter().any(|e| matches!(
            e,
            vizdaw_ffi::edit::EditCommand::Lane {
                edit: vizdaw_ffi::edit::LaneEdit::SetFlags {
                    lane: 42,
                    arm: Some(true),
                    ..
                }
            }
        )),
        "{:?}",
        s.fake.edits()
    );
    // No destination: the "No Destination" strip, only R works.
    select(&mut s, 43);
    assert_eq!(s.fader_labels(), ["Fader of No Destination"]);
    assert_eq!(
        strip_menu_value(&mut s, "Destination of Chords").as_deref(),
        Some("No Destination")
    );
    assert!(s.find("text", "No Destination").is_none());
    assert!(!s.element("slider", "Fader of No Destination").enabled);
    assert!(!s.element("slider", "Pan knob of No Destination").enabled);
    assert!(!s.element("button", "Mute No Destination").enabled);
    assert!(s.element("button", "Record arm Chords").enabled);
}

#[gpui::test]
fn the_strip_fills_the_pane_height_less_16(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 40);
    let view = strip_view(&mut s).unwrap();
    let fits = view.read_with(&s.cx, |v, _| v.fits().to_vec());
    let (strip, area) = *fits.last().unwrap();
    assert!(
        (strip - area).abs() < 0.5,
        "strip {strip} tall (padding of 8 + 8 included) in an area {area} tall"
    );
    assert_eq!(view.read_with(&s.cx, |v, _| v.room()).1, 0.);
    // Centred across the pane (the name's line spans the strip).
    let pane = left(&mut s);
    let name = s.element("text", "Synth").bounds;
    let gap = (name.left() - pane.left(), pane.right() - name.right());
    assert!(
        (gap.0 - gap.1).abs() < px(1.),
        "the name {name:?} in the pane {pane:?}"
    );
}

#[gpui::test]
fn a_short_pane_scrolls_the_strip_down(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 40);
    s.cx.simulate_resize(gpui::size(px(1440.), px(420.)));
    s.cx.run_until_parked();
    let view = strip_view(&mut s).unwrap();
    let room = view.read_with(&s.cx, |v, _| v.room());
    assert!(room.1 > 0., "the strip is taller than the pane: {room:?}");
    let before = s.element("slider", "Fader of Synth").bounds.origin.y;
    let at = left(&mut s).center();
    s.cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-40.))),
        modifiers: gpui::Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        ..Default::default()
    });
    s.cx.run_until_parked();
    assert!(view.read_with(&s.cx, |v, _| v.scroll()).1 > 0.);
    let after = s.element("slider", "Fader of Synth").bounds.origin.y;
    assert!(after < before, "{before:?} -> {after:?}");
}

#[gpui::test]
fn a_fader_drag_in_the_pane_is_a_strip_gesture(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 40);
    let at = s.fader_at("Fader of Synth");
    s.drag_up(at);
    let t = T::StripFader { strip: 1 };
    let phases = s.of(t);
    assert!(
        matches!(phases.first(), Some(G::Touch { .. })),
        "{phases:?}"
    );
    assert_eq!(phases.last(), Some(&G::Release), "{phases:?}");
    assert!(phases.iter().any(|p| matches!(p, G::Value { .. })));
    assert!(!strip_pressed(&mut s));
}

#[gpui::test]
fn a_press_and_release_in_one_frame_leaves_no_drag_open(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 40);
    let at = s.fader_at("Fader of Synth");
    s.press_and_release_in_one_frame(at);
    assert!(!strip_pressed(&mut s), "the press is gone");
    assert!(s.fake.gestures().is_empty(), "{:?}", s.fake.gestures());
}

#[gpui::test]
fn hiding_the_pane_ends_its_drag(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 40);
    let at = s.fader_at("Fader of Synth");
    s.down(at);
    s.move_to(point(at.x, at.y - px(10.)), true);
    assert!(strip_pressed(&mut s));
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.toggle_left"));
    s.cx.run_until_parked();
    assert!(strip_view(&mut s).is_none(), "the placement went");
    assert!(!strip_pressed(&mut s));
    let phases = s.of(T::StripFader { strip: 1 });
    assert_eq!(phases.last(), Some(&G::Release), "{phases:?}");
}

/// Review fix round 1: focus moving mid-drag (to another strip) ends the
/// drag, released once, at once.
#[gpui::test]
fn a_focus_change_mid_drag_ends_the_drag(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 40);
    let at = s.fader_at("Fader of Synth");
    s.down(at);
    s.move_to(point(at.x, at.y - px(10.)), true);
    assert!(strip_pressed(&mut s));
    select(&mut s, 41);
    assert_eq!(s.fader_labels(), ["Fader of Audio 1"]);
    assert!(!strip_pressed(&mut s), "the drag ended");
    let phases = s.of(T::StripFader { strip: 1 });
    let releases = phases.iter().filter(|p| **p == G::Release).count();
    assert_eq!(releases, 1, "{phases:?}");
    assert_eq!(phases.last(), Some(&G::Release), "{phases:?}");
}

/// Review fix round 1: focus moving mid-drag to a track with no strip
/// drops the placement (no poll left running) and ends the drag once.
#[gpui::test]
fn a_focus_change_to_the_inspector_mid_drag_drops_the_placement(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 40);
    let at = s.fader_at("Fader of Synth");
    s.down(at);
    s.move_to(point(at.x, at.y - px(10.)), true);
    select(&mut s, 44);
    assert_eq!(s.value("text", "Name").as_deref(), Some("Empty"));
    assert!(strip_view(&mut s).is_none(), "the placement went");
    assert!(!strip_pressed(&mut s), "the drag ended");
    let phases = s.of(T::StripFader { strip: 1 });
    let releases = phases.iter().filter(|p| **p == G::Release).count();
    assert_eq!(releases, 1, "{phases:?}");
    // Back to a strip: the placement comes again.
    select(&mut s, 40);
    assert!(strip_view(&mut s).is_some());
    assert_eq!(s.fader_labels(), ["Fader of Synth"]);
}

// The MIDI FX section's two placements.

use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::input_fx::{InputFxKindRow, InputFxRow};

fn semitones(n: i8, bypass: bool) -> InputFxRow {
    InputFxRow {
        kind: InputFxKindRow::Transpose { semitones: n },
        bypass,
    }
}

fn chain_edit(lane: u64, chain: Vec<InputFxRow>) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetInputFx {
            seq: 3,
            lane,
            chain,
        },
    }
}

/// Two tracks on the Built-in Synth: A (40) and B (46, armed), each with
/// a Transpose of its own.
fn two_on_the_synth() -> FakeSession {
    let f = fake();
    let mut a = lane_row(40, "A", false);
    a.midi_dest = Some(5);
    a.input_fx = vec![semitones(12, false)];
    let mut b = lane_row(46, "B", false);
    b.midi_dest = Some(5);
    b.arm = true;
    b.input_fx = vec![semitones(7, false)];
    f.set_lanes(3, vec![a, b]);
    f
}

/// Review Focus 4: the left pane's section edits the focused track, the
/// Mix view's the armed one.
#[gpui::test]
fn a_bypass_in_the_left_pane_edits_the_focused_track(cx: &mut TestAppContext) {
    let mut s = setup(cx, two_on_the_synth());
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_arrange"));
    s.cx.run_until_parked();
    select(&mut s, 40);
    assert_eq!(
        s.value("group", "MIDI FX of A").as_deref(),
        Some("on"),
        "{:?}",
        s.elements()
    );
    s.click("button", "Bypass Transpose");
    assert_eq!(
        s.fake.edits(),
        [chain_edit(40, vec![semitones(12, true)])],
        "A's chain"
    );
    // The Mix view's strip follows the armed track.
    s.fake.clear_calls();
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_mix"));
    s.cx.run_until_parked();
    assert!(s.find("group", "MIDI FX of B").is_some());
    s.click("button", "Bypass Transpose");
    assert_eq!(
        s.fake.edits().last(),
        Some(&chain_edit(46, vec![semitones(7, true)])),
        "B's chain"
    );
}

/// An instrument track's effect opens and goes from the left pane.
#[gpui::test]
fn a_left_pane_slot_click_opens_settings_and_removes(cx: &mut TestAppContext) {
    let mut s = setup(cx, two_on_the_synth());
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_arrange"));
    s.cx.run_until_parked();
    select(&mut s, 40);
    s.click("button", "Transpose, +12");
    s.click("button", "Remove Transpose");
    assert_eq!(s.fake.edits(), [chain_edit(40, vec![])]);
}

/// A slot's right-click menu changes the effect in its place (its bypass
/// kept), bypasses it and removes it.
#[gpui::test]
fn a_slot_menu_changes_bypasses_and_removes(cx: &mut TestAppContext) {
    let f = two_on_the_synth();
    let mut a = lane_row(40, "A", false);
    a.midi_dest = Some(5);
    a.input_fx = vec![semitones(12, true), semitones(7, false)];
    f.set_lanes(3, vec![a]);
    let mut s = setup(cx, f);
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_arrange"));
    s.cx.run_until_parked();
    select(&mut s, 40);
    let chord = InputFxRow {
        kind: InputFxKindRow::Chord {
            intervals: vec![4, 7],
        },
        bypass: true,
    };

    s.right_click("button", "Transpose, +12");
    s.click("menuitem", "Change To");
    s.click("menuitem", "Chord");
    assert_eq!(
        s.fake.edits(),
        [chain_edit(40, vec![chord, semitones(7, false)])]
    );
    assert!(s.titles().is_empty(), "the menu closed");

    s.right_click("button", "Transpose, +7");
    s.click("menuitem", "Bypass");
    let last = |s: &Setup| s.fake.edits().last().cloned();
    match last(&s) {
        Some(EditCommand::Lane {
            edit: LaneEdit::SetInputFx { chain, .. },
        }) => assert_eq!(chain[1], semitones(7, true)),
        e => panic!("{e:?}"),
    }
    s.right_click("button", "Transpose, +7");
    s.click("menuitem", "Remove Transpose");
    match last(&s) {
        Some(EditCommand::Lane {
            edit: LaneEdit::SetInputFx { chain, .. },
        }) => assert_eq!(chain.len(), 1),
        e => panic!("{e:?}"),
    }
    assert_eq!(s.fake.edits().len(), 3, "one edit each");
}

/// 10e Outcome 5: a click in one window opens and edits that window's
/// document only.
#[gpui::test]
fn the_midi_fx_section_acts_on_its_own_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, two_on_the_synth());
    let other = cx
        .update(vizdaw_gpui::new_document)
        .expect("a second window");
    cx.run_until_parked();
    let b_doc = other.read_with(cx, |v, _| v.doc()).unwrap();
    assert_ne!(b_doc, s.doc());
    // The Mix view's strip follows the armed track B.
    s.click("button", "Transpose, +7");
    assert_eq!(s.model(|d| d.input_fx().lane()), Some(46));
    let (lane, settings) = s.app.read_with(&s.cx, |a, _| {
        let d = a.store.document(b_doc).unwrap();
        (d.input_fx().lane(), d.input_fx().settings())
    });
    assert_eq!((lane, settings), (None, None), "the other window's own");
}

/// The menus called `label` in the left pane (the strip's) and outside it
/// (the track headers').
fn menus_named(
    s: &mut Setup,
    label: &str,
) -> (
    Vec<gpui::Point<gpui::Pixels>>,
    Vec<gpui::Point<gpui::Pixels>>,
) {
    let pane = left(s);
    let (mut inside, mut outside) = (vec![], vec![]);
    for e in s.all("menu", label) {
        if pane.contains(&e.bounds.center()) {
            inside.push(e.bounds.center());
        } else {
            outside.push(e.bounds.center());
        }
    }
    (inside, outside)
}

/// The value of the left pane's menu `label`.
fn strip_menu_value(s: &mut Setup, label: &str) -> Option<String> {
    let pane = left(s);
    s.all("menu", label)
        .into_iter()
        .find(|e| pane.contains(&e.bounds.center()))
        .and_then(|e| e.value)
}

/// Clicks the strip's (`strip`) or the track header's menu `label`.
fn click_menu(s: &mut Setup, label: &str, strip: bool) {
    let (inside, outside) = menus_named(s, label);
    let at = if strip { inside } else { outside };
    assert_eq!(at.len(), 1, "{label}: {at:?}");
    s.click_at(at[0]);
}

fn set_dest(lane: u64, dest: Option<u64>) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetDest { seq: 3, lane, dest },
    }
}

#[gpui::test]
fn the_left_strips_name_is_its_tracks_destination_menu(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 42);
    assert_eq!(
        strip_menu_value(&mut s, "Destination of Juno track").as_deref(),
        Some("Juno")
    );
    assert!(s.find("text", "Juno").is_none(), "no plain name");
    let (inside, _) = menus_named(&mut s, "Destination of Juno track");
    assert_eq!(inside.len(), 1, "one in the left pane");
    // Its items and checks are the track header's picker's.
    click_menu(&mut s, "Destination of Juno track", false);
    let header = s.items();
    assert!(header.len() >= 3, "{header:?}");
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    assert!(s.items().is_empty());
    click_menu(&mut s, "Destination of Juno track", true);
    assert_eq!(s.items(), header);
    assert!(header.contains(&("Juno".into(), true, true)), "{header:?}");
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    // No destination.
    select(&mut s, 43);
    assert_eq!(
        strip_menu_value(&mut s, "Destination of Chords").as_deref(),
        Some("No Destination")
    );
    click_menu(&mut s, "Destination of Chords", true);
    assert!(s.items().contains(&("No Destination".into(), true, true)));
}

#[gpui::test]
fn a_pick_in_the_left_strip_sets_the_destination(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 42);
    click_menu(&mut s, "Destination of Juno track", true);
    s.click("menuitem", "Built-in Synth");
    assert_eq!(s.fake.edits(), [set_dest(42, Some(5))]);
    assert!(s.items().is_empty(), "the menu closed");
    // No Destination sends None.
    click_menu(&mut s, "Destination of Juno track", true);
    s.click("menuitem", "No Destination");
    assert_eq!(s.fake.edits(), [set_dest(42, Some(5)), set_dest(42, None)]);
    // The checked one (the track still plays Juno in the session) sends
    // nothing.
    click_menu(&mut s, "Destination of Juno track", true);
    s.click("menuitem", "Juno");
    assert_eq!(s.fake.edits().len(), 2, "{:?}", s.fake.edits());
    assert!(s.items().is_empty(), "the menu closed");
}

#[gpui::test]
fn the_strips_destination_pick_stays_with_its_track(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    // Two tracks play Juno: the menu opened on one is not the other's.
    select(&mut s, 42);
    click_menu(&mut s, "Destination of Juno track", true);
    assert!(!s.items().is_empty());
    select(&mut s, 45);
    assert!(s.items().is_empty(), "{:?}", s.items());
    assert_eq!(
        strip_view(&mut s)
            .unwrap()
            .read_with(&s.cx, |v, _| v.menu()),
        None
    );
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    // The other track's own menu opens and edits that track.
    click_menu(&mut s, "Destination of Juno 2", true);
    s.click("menuitem", "Built-in Synth");
    assert_eq!(s.fake.edits(), [set_dest(45, Some(5))]);
}

#[gpui::test]
fn the_mixers_midi_strips_have_no_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    assert!(s.find("text", "Juno").is_some(), "{:?}", s.elements());
    assert!(
        !s.elements()
            .iter()
            .any(|e| e.role == "menu" && e.label.starts_with("Destination of")),
        "the Mix view"
    );
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("window.mixer"));
    s.cx.run_until_parked();
    let doc = s.doc();
    let w: gpui::WindowHandle<vizdaw_gpui::DocumentWindow> = s
        .app
        .read_with(&s.cx, |a, _| {
            a.mixer_window_of(doc).and_then(|w| w.document_window())
        })
        .expect("a Mixer window");
    let mcx = gpui::VisualTestContext::from_window(w.into(), &s.cx);
    mcx.run_until_parked();
    let all = w
        .read_with(&mcx, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap();
    assert!(
        all.iter().any(|e| e.role == "text" && e.label == "Juno"),
        "{all:?}"
    );
    assert!(
        !all.iter()
            .any(|e| e.role == "menu" && e.label.starts_with("Destination of")),
        "the Mixer window"
    );
}

#[gpui::test]
fn escape_closes_the_destination_menu(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    select(&mut s, 42);
    click_menu(&mut s, "Destination of Juno track", true);
    assert!(!s.items().is_empty(), "the menu is open");
    let before = (s.fake.calls(), s.fake.edits());
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
    assert!(s.items().is_empty(), "items left");
    let view = strip_view(&mut s).unwrap();
    assert_eq!(view.read_with(&s.cx, |v, _| v.menu()), None);
    assert_eq!((s.fake.calls(), s.fake.edits()), before, "edited");
}

/// Moves track `lane` to `dest` in the session and the document, as an
/// Undo or the Co-Producer would.
fn move_track(s: &mut Setup, lane: u64, dest: Option<u64>) {
    let mut lanes = s.fake.lanes_of(3);
    lanes.iter_mut().find(|l| l.id == lane).unwrap().midi_dest = dest;
    s.fake.set_lanes(3, lanes);
    let mut n = s.fake.snap();
    n.version += 10;
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, _| {
        a.store.with_document(doc, |d, _| d.apply(n));
    });
}

/// A pick the menu hands over is judged against the destination the track
/// has when it is picked, not the one the menu was read with (the menu
/// closes at the next frame once the track moved, so the pick is made
/// on the document directly).
#[gpui::test]
fn a_pick_reads_the_destination_as_it_is_when_picked(cx: &mut TestAppContext) {
    use vizdaw_app::track_routing::RoutingPick;
    let mut s = arrange(cx);
    select(&mut s, 42);
    let pick = |s: &mut Setup, dest: u64| {
        let doc = s.doc();
        s.app.update(&mut s.cx, |a, _| {
            a.store.with_document(doc, |d, _| {
                vizdaw_gpui::mixer_view::pick_destination(d, 3, 42, &RoutingPick::Dest(Some(dest)))
            })
        })
    };
    // The track moved from Juno to the Built-in Synth: Juno is a change.
    move_track(&mut s, 42, Some(5));
    assert_eq!(pick(&mut s, 7), Some(true));
    assert_eq!(s.fake.edits(), [set_dest(42, Some(7))]);
    // The current destination sends nothing.
    assert_eq!(pick(&mut s, 5), Some(false));
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
    // The track moved back to Juno: the Built-in Synth is a change again.
    move_track(&mut s, 42, Some(7));
    assert_eq!(pick(&mut s, 5), Some(true));
    assert_eq!(s.fake.edits().len(), 2, "{:?}", s.fake.edits());
    assert_eq!(pick(&mut s, 7), Some(false));
}

/// A pick edits the sequence `seq` it was opened on, so it reads the
/// destination from that sequence, not from the shown one's tracks.
#[gpui::test]
fn a_pick_reads_the_destination_from_the_sequence_it_edits(cx: &mut TestAppContext) {
    use vizdaw_app::track_routing::RoutingPick;
    let mut s = arrange(cx);
    select(&mut s, 42);
    // Sequence 4 holds the same track, on the Built-in Synth; the shown
    // sequence (3) has it on Juno.
    let mut other = s.fake.lanes_of(3);
    other.iter_mut().find(|l| l.id == 42).unwrap().midi_dest = Some(5);
    s.fake.set_lanes(4, other);
    let pick = |s: &mut Setup, seq: u64, dest: u64| {
        let doc = s.doc();
        s.app.update(&mut s.cx, |a, _| {
            a.store.with_document(doc, |d, _| {
                vizdaw_gpui::mixer_view::pick_destination(
                    d,
                    seq,
                    42,
                    &RoutingPick::Dest(Some(dest)),
                )
            })
        })
    };
    // Sequence 4's track is on 5: picking 5 there edits nothing, and
    // picking 7 (the shown sequence's own) is a change.
    assert_eq!(pick(&mut s, 4, 5), Some(false));
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    assert_eq!(pick(&mut s, 4, 7), Some(true));
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
}

#[gpui::test]
fn the_destination_menu_closes_when_another_sequence_is_shown(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    // The same tracks in a second sequence.
    s.fake.set_lanes(4, s.fake.lanes_of(3));
    select(&mut s, 42);
    click_menu(&mut s, "Destination of Juno track", true);
    assert!(!s.items().is_empty());
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store.with_document(doc, |d, _| d.select(Some(4)));
        cx.notify();
    });
    s.cx.run_until_parked();
    assert!(s.items().is_empty(), "{:?}", s.items());
    // The strip may be gone with the selection; if it shows, no menu.
    let open = strip_view(&mut s).and_then(|v| v.read_with(&s.cx, |v, _| v.menu()));
    assert_eq!(open, None);
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
}

#[gpui::test]
fn the_channel_strip_pane_reports_nothing(cx: &mut TestAppContext) {
    // The setup showed the Mix view first, then left it for Arrange.
    let mut s = arrange(cx);
    let before = s.fake.surface_mixers();
    assert_eq!(before.last().copied().flatten(), None, "no mixer counts");
    select(&mut s, 40);
    assert!(strip_view(&mut s).is_some());
    assert_eq!(
        s.fake.surface_mixers(),
        before,
        "the pane's strip says nothing"
    );
}

/// Up and Down in the Arrange window select the track above and below, and
/// the strip follows; at either end the track stays. With an editor's or
/// a text field's keyboard they are not the tracks'.
#[gpui::test]
fn up_and_down_step_the_selected_track(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    let doc = s.doc();
    let picked = |s: &mut Setup| {
        s.model(|d| {
            d.selection()
                .lanes
                .iter()
                .map(|l| l.lane)
                .collect::<Vec<_>>()
        })
    };
    s.cx.simulate_keystrokes("down");
    assert_eq!(picked(&mut s), [40], "none selected: the first");
    assert_eq!(s.fader_labels(), ["Fader of Synth"]);
    s.cx.simulate_keystrokes("up");
    assert_eq!(picked(&mut s), [40], "the top");
    s.cx.simulate_keystrokes("down");
    assert_eq!(picked(&mut s), [41]);
    assert_eq!(s.fader_labels(), ["Fader of Audio 1"]);
    s.cx.simulate_keystrokes("down down down down down down down");
    assert_eq!(picked(&mut s), [44], "the bottom");
    s.cx.simulate_keystrokes("up");
    assert_eq!(picked(&mut s), [43]);
    // Several selected: from the end the key points at.
    s.app.update(&mut s.cx, |a, cx| {
        a.store.with_document(doc, |d, _| {
            d.select_track(41, false);
            d.select_track(45, true);
        });
        cx.notify();
    });
    s.cx.run_until_parked();
    s.cx.simulate_keystrokes("down");
    assert_eq!(picked(&mut s), [42]);
    // The Piano Roll has the keyboard: its arrows are its own.
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("editors.piano_roll"));
    s.cx.run_until_parked();
    let before = picked(&mut s);
    s.cx.simulate_keystrokes("up");
    assert_eq!(picked(&mut s), before);
}

/// A track out of view is scrolled to, down and up.
#[gpui::test]
fn stepping_to_a_track_out_of_view_scrolls_to_it(cx: &mut TestAppContext) {
    let mut s = arrange(cx);
    s.cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(320.)));
    s.cx.run_until_parked();
    let offset = |s: &mut Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.arrangement().vertical_offset())
            .unwrap()
    };
    s.cx.simulate_keystrokes("down");
    assert_eq!(offset(&mut s), 0.);
    s.cx.simulate_keystrokes("down down down down down down");
    assert!(offset(&mut s) > 0., "the last track is scrolled to");
    s.cx.simulate_keystrokes("up up up up up up");
    assert_eq!(offset(&mut s), 0., "and the first");
}
