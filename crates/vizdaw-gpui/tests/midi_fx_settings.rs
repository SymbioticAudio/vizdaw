//! The MIDI FX settings popover's controls (Swift `InputFxSettings`,
//! `S/InputFxSettings.swift:72-316`), through GPUI's test platform with
//! the scripted session: each effect's controls, lists that edit once and
//! close, steppers that stop at their ends, sliders that drag a draft and
//! edit once at their end (also when the release is lost), and edits that
//! land only on the track the popover was opened on.

mod mixer_support;

use gpui::{Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, point, px, size};
use mixer_support::{Setup, setup};
use vizdaw_app::input_fx::{InputFxName, default_kind, summary, title};
use vizdaw_app::testing::{FakeSession, ext_dest, lane_row, mixer_fake};
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::input_fx::{
    ArpModeRow, EuclidOrderRow, EuclidSourceRow, FeelRow, InputFxKindRow as K, InputFxRow,
};
use vizdaw_ffi::mixer::MidiMixRow;

fn row(kind: K) -> InputFxRow {
    InputFxRow {
        kind,
        bypass: false,
    }
}

fn arp() -> K {
    default_kind(InputFxName::Arpeggiator)
}

/// "Rack" (7, external) played by "Keys" (31), whose chain is `chain`.
fn rack(chain: Vec<K>) -> FakeSession {
    let f = mixer_fake();
    f.set_destinations(vec![ext_dest(7, "Rack", MidiMixRow::default())]);
    let mut keys = lane_row(31, "Keys", false);
    keys.midi_dest = Some(7);
    keys.input_fx = chain.into_iter().map(row).collect();
    f.set_lanes(3, vec![keys]);
    f
}

/// The chains sent (`SetInputFx`): each one's track and effects.
fn sent(s: &Setup) -> Vec<(u64, Vec<K>)> {
    s.fake
        .edits()
        .into_iter()
        .filter_map(|e| match e {
            EditCommand::Lane {
                edit: LaneEdit::SetInputFx { lane, chain, .. },
            } => Some((lane, chain.into_iter().map(|r| r.kind).collect())),
            _ => None,
        })
        .collect()
}

/// The slot's face: "<title>, <summary>".
fn slot(k: &K) -> String {
    format!("{}, {}", title(k), summary(k))
}

fn has(s: &mut Setup, role: &str, label: &str) -> bool {
    s.find(role, label).is_some()
}

fn escape(s: &mut Setup) {
    s.cx.simulate_keystrokes("escape");
    s.cx.run_until_parked();
}

/// The point at `share` of the slider `label`'s track, at its middle.
fn on_slider(s: &mut Setup, label: &str, share: f32) -> Point<Pixels> {
    let b = s.element("slider", label).bounds;
    point(b.origin.x + b.size.width * share, b.center().y)
}

fn draft(s: &mut Setup) -> Option<K> {
    s.model(|d| d.input_fx().draft().cloned())
}

#[gpui::test]
fn each_effect_shows_its_controls(cx: &mut TestAppContext) {
    let mut kinds: Vec<K> = InputFxName::ALL.iter().map(|&n| default_kind(n)).collect();
    kinds.push(K::Arpeggiator {
        mode: ArpModeRow::Down,
        division: 16,
        feel: FeelRow::Straight,
        octaves: 1,
        gate: 50,
        velocity: Some(90),
        latch: true,
    });
    let mut s = setup(cx, rack(kinds.clone()));

    // Arpeggiator.
    s.click("button", &slot(&kinds[0]));
    assert_eq!(s.value("menu", "Mode").as_deref(), Some("Up"));
    assert_eq!(s.value("menu", "Rate").as_deref(), Some("1/16"));
    assert_eq!(s.value("menu", "Feel").as_deref(), Some("Straight"));
    assert!(has(&mut s, "text", "Octaves 1"));
    assert!(has(&mut s, "button", "Decrease Octaves"));
    assert!(has(&mut s, "button", "Increase Octaves"));
    assert!(has(&mut s, "text", "Gate 50%"));
    assert_eq!(s.value("slider", "Gate").as_deref(), Some("50"));
    assert_eq!(s.value("menu", "Velocity").as_deref(), Some("As Played"));
    assert!(
        !has(&mut s, "button", "Increase Fixed velocity"),
        "as played"
    );
    let latch = s.element("checkbox", "Latch");
    assert!(!latch.selected);
    escape(&mut s);
    assert!(!has(&mut s, "menu", "Mode"), "closed");

    // Transpose.
    s.click("button", &slot(&kinds[1]));
    assert!(has(&mut s, "text", "Semitones +12"));
    assert!(has(&mut s, "button", "Decrease Semitones"));
    assert!(has(&mut s, "button", "Increase Semitones"));
    escape(&mut s);

    // Velocity.
    s.click("button", &slot(&kinds[2]));
    assert!(has(&mut s, "text", "Scale 100%"));
    assert_eq!(s.value("slider", "Scale").as_deref(), Some("100"));
    assert!(has(&mut s, "text", "Offset +0"));
    assert_eq!(s.value("slider", "Offset").as_deref(), Some("0"));
    assert!(has(&mut s, "text", "Min 1"));
    assert!(has(&mut s, "button", "Increase Min"));
    assert!(has(&mut s, "text", "Max 127"));
    assert!(has(&mut s, "button", "Decrease Max"));
    assert!(!s.element("checkbox", "Fixed").selected);
    assert!(
        !has(&mut s, "button", "Increase Fixed velocity"),
        "not fixed"
    );
    escape(&mut s);

    // Chord.
    s.click("button", &slot(&kinds[3]));
    assert!(has(&mut s, "text", "Interval 1: +4"));
    assert!(has(&mut s, "text", "Interval 2: +7"));
    assert!(has(&mut s, "button", "Increase Interval 1"));
    assert!(has(&mut s, "button", "Decrease Interval 2"));
    assert!(s.element("button", "Remove interval 1").enabled);
    assert!(s.element("button", "Remove interval 2").enabled);
    assert!(s.element("button", "Add an interval").enabled);
    escape(&mut s);

    // Input Quantize.
    s.click("button", &slot(&kinds[4]));
    assert_eq!(s.value("menu", "Grid").as_deref(), Some("1/16"));
    assert!(has(&mut s, "text", "Strength 100%"));
    assert_eq!(s.value("slider", "Strength").as_deref(), Some("100"));
    escape(&mut s);

    // A fixed velocity shows its stepper.
    s.click("button", &slot(&kinds[6]));
    assert_eq!(s.value("menu", "Velocity").as_deref(), Some("Fixed"));
    assert!(has(&mut s, "text", "90"));
    assert!(has(&mut s, "button", "Increase Fixed velocity"));
    assert!(s.element("checkbox", "Latch").selected);
    escape(&mut s);
    assert!(sent(&s).is_empty(), "looking edits nothing");
}

#[gpui::test]
fn a_picker_edits_once_and_closes(cx: &mut TestAppContext) {
    let quantize = default_kind(InputFxName::InputQuantize);
    let mut s = setup(cx, rack(vec![arp(), quantize.clone()]));
    s.click("button", &slot(&arp()));

    s.click("menu", "Mode");
    assert_eq!(
        s.titles(),
        [
            "Up",
            "Down",
            "Up/Down",
            "Down/Up",
            "As Played",
            "Random",
            "Chord"
        ]
    );
    assert_eq!(s.items()[0], ("Up".into(), true, true), "the mode checked");
    s.click("menuitem", "Down");
    let mut want = arp();
    let K::Arpeggiator { mode, .. } = &mut want else {
        unreachable!()
    };
    *mode = ArpModeRow::Down;
    assert_eq!(sent(&s), [(31, vec![want.clone(), quantize.clone()])]);
    assert!(s.titles().is_empty(), "the list closed");
    assert_eq!(
        s.value("menu", "Mode").as_deref(),
        Some("Down"),
        "still open"
    );

    s.click("menu", "Rate");
    assert_eq!(
        s.titles(),
        ["1/1", "1/2", "1/4", "1/8", "1/16", "1/32", "1/64"]
    );
    s.click("menuitem", "1/8");
    let K::Arpeggiator { division, .. } = &mut want else {
        unreachable!()
    };
    *division = 8;
    assert_eq!(sent(&s).len(), 2);
    assert_eq!(sent(&s)[1], (31, vec![want.clone(), quantize.clone()]));
    assert!(s.titles().is_empty());

    s.click("menu", "Feel");
    assert_eq!(s.titles(), ["Straight", "Dotted", "Triplet"]);
    s.click("menuitem", "Triplet");
    let K::Arpeggiator { feel, .. } = &mut want else {
        unreachable!()
    };
    *feel = FeelRow::Triplet;
    assert_eq!(sent(&s).len(), 3);
    assert_eq!(sent(&s)[2], (31, vec![want.clone(), quantize.clone()]));

    s.click("menu", "Velocity");
    assert_eq!(s.titles(), ["As Played", "Fixed"]);
    s.click("menuitem", "Fixed");
    let K::Arpeggiator { velocity, .. } = &mut want else {
        unreachable!()
    };
    *velocity = Some(100);
    assert_eq!(sent(&s).len(), 4);
    assert_eq!(sent(&s)[3], (31, vec![want.clone(), quantize.clone()]));
    assert!(has(&mut s, "text", "100"), "the fixed velocity's stepper");

    // The same choice again edits nothing.
    s.click("menu", "Velocity");
    s.click("menuitem", "Fixed");
    assert_eq!(sent(&s).len(), 4);
    assert!(s.titles().is_empty());

    escape(&mut s);
    s.click("button", &slot(&quantize));
    s.click("menu", "Grid");
    assert_eq!(s.titles().len(), 15);
    s.click("menuitem", "1/8T");
    assert_eq!(sent(&s).len(), 5);
    assert_eq!(
        sent(&s)[4],
        (
            31,
            vec![
                want,
                K::InputQuantize {
                    grid: 5120,
                    strength: 100
                }
            ]
        )
    );
    assert!(s.titles().is_empty());
}

#[gpui::test]
fn steppers_stop_at_their_ends(cx: &mut TestAppContext) {
    let with_octaves = |o: u8| {
        let mut k = arp();
        let K::Arpeggiator { octaves, .. } = &mut k else {
            unreachable!()
        };
        *octaves = o;
        k
    };
    let velocity = K::Velocity {
        scale: 100,
        offset: 0,
        min: 126,
        max: 127,
        fixed: None,
    };
    let mut s = setup(cx, rack(vec![with_octaves(3), velocity]));
    s.click("button", &slot(&with_octaves(3)));
    s.click("button", "Increase Octaves");
    assert_eq!(sent(&s).last().unwrap().1[0], with_octaves(4));
    assert!(has(&mut s, "text", "Octaves 4"));
    assert!(
        !s.element("button", "Increase Octaves").enabled,
        "4 at most"
    );
    s.click("button", "Increase Octaves");
    assert_eq!(sent(&s).len(), 1, "the disabled button edits nothing");
    for o in [3, 2, 1] {
        s.click("button", "Decrease Octaves");
        assert_eq!(sent(&s).last().unwrap().1[0], with_octaves(o));
    }
    assert!(
        !s.element("button", "Decrease Octaves").enabled,
        "1 at least"
    );
    s.click("button", "Decrease Octaves");
    assert_eq!(sent(&s).len(), 4);
    escape(&mut s);

    // Min can't pass Max, nor Max Min.
    s.click("button", "Velocity, \u{D7}100% +0 126\u{2013}127");
    s.click("button", "Increase Min");
    assert_eq!(
        sent(&s).last().unwrap().1[1],
        K::Velocity {
            scale: 100,
            offset: 0,
            min: 127,
            max: 127,
            fixed: None
        }
    );
    assert!(!s.element("button", "Increase Min").enabled);
    assert!(!s.element("button", "Decrease Max").enabled);
    s.click("button", "Increase Min");
    s.click("button", "Decrease Max");
    assert_eq!(sent(&s).len(), 5);
}

#[gpui::test]
fn a_gate_drag_is_one_edit_at_its_end(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![arp()]));
    s.click("button", &slot(&arp()));
    let at = on_slider(&mut s, "Gate", 0.2);
    s.down(at);
    // 5 + 0.2 × 195 = 44.
    assert!(has(&mut s, "text", "Gate 44%"), "the press takes its value");
    let at = on_slider(&mut s, "Gate", 0.4);
    s.move_to(at, true);
    let at = on_slider(&mut s, "Gate", 0.6);
    s.move_to(at, true);
    assert!(sent(&s).is_empty(), "no edit while held");
    let mut want = arp();
    let K::Arpeggiator { gate, .. } = &mut want else {
        unreachable!()
    };
    *gate = 122;
    assert_eq!(draft(&mut s), Some(want.clone()));
    assert!(
        has(&mut s, "button", &slot(&want)),
        "the slot shows the draft"
    );
    assert!(has(&mut s, "text", "Gate 122%"));
    let end = on_slider(&mut s, "Gate", 0.6);
    s.up(end, 1);
    assert_eq!(sent(&s), [(31, vec![want.clone()])]);
    assert_eq!(draft(&mut s), None);
    assert!(has(&mut s, "button", &slot(&want)));
    // A move after the release edits nothing.
    let at = on_slider(&mut s, "Gate", 0.9);
    s.move_to(at, true);
    assert_eq!(sent(&s).len(), 1);
}

#[gpui::test]
fn a_slider_press_whose_release_was_lost_commits_once(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![arp()]));
    let gate_of = |g: u16| {
        let mut k = arp();
        let K::Arpeggiator { gate, .. } = &mut k else {
            unreachable!()
        };
        *gate = g;
        k
    };
    s.click("button", &slot(&arp()));
    // A move without the button ends it: one edit at the value it had.
    let at = on_slider(&mut s, "Gate", 0.2);
    s.down(at);
    let at = on_slider(&mut s, "Gate", 0.4);
    s.move_to(at, true);
    let at = on_slider(&mut s, "Gate", 0.8);
    s.move_to(at, false);
    assert_eq!(sent(&s), [(31, vec![gate_of(83)])]);
    assert_eq!(draft(&mut s), None);
    let at = on_slider(&mut s, "Gate", 0.6);
    s.move_to(at, true);
    assert_eq!(sent(&s).len(), 1, "the slider is no longer held");

    // Hiding the placement ends it the same way.
    let at = on_slider(&mut s, "Gate", 0.8);
    s.down(at);
    // 5 + 0.8 × 195 = 161.
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_arrange"));
    s.cx.run_until_parked();
    assert_eq!(sent(&s).len(), 2);
    assert_eq!(sent(&s)[1], (31, vec![gate_of(161)]));
    assert_eq!(draft(&mut s), None);
    s.move_to(point(px(400.), px(300.)), true);
    s.up(point(px(400.), px(300.)), 1);
    assert_eq!(sent(&s).len(), 2);
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("ui.view_mix"));
    s.cx.run_until_parked();

    // Closing the popover: one edit, and the moves after it none.
    if !has(&mut s, "slider", "Gate") {
        s.click("button", &slot(&gate_of(161)));
    }
    let at = on_slider(&mut s, "Gate", 0.2);
    s.down(at);
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store
            .with_document(doc, |d, _| d.midi_fx_close_settings());
        cx.notify();
    });
    s.cx.run_until_parked();
    assert_eq!(sent(&s).len(), 3);
    assert_eq!(sent(&s)[2], (31, vec![gate_of(44)]));
    s.move_to(point(px(400.), px(300.)), true);
    s.move_to(point(px(420.), px(300.)), true);
    s.up(point(px(420.), px(300.)), 1);
    assert_eq!(
        sent(&s).len(),
        3,
        "no edit per move after the draft is gone"
    );

    // A press while the release was lost ends the old drag first.
    s.click("button", &slot(&gate_of(44)));
    let at = on_slider(&mut s, "Gate", 0.4);
    s.down(at);
    let at = on_slider(&mut s, "Gate", 0.8);
    s.down(at);
    assert_eq!(sent(&s).len(), 4);
    assert_eq!(sent(&s)[3], (31, vec![gate_of(83)]));
    s.up(at, 1);
    assert_eq!(sent(&s).len(), 5);
    assert_eq!(sent(&s)[4], (31, vec![gate_of(161)]));
}

/// Pre-flight F2: Escape while a slider is held commits once; the moves
/// after it send nothing.
#[gpui::test]
fn escape_during_a_slider_drag_is_one_edit(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![arp()]));
    s.click("button", &slot(&arp()));
    let start = on_slider(&mut s, "Gate", 0.2);
    let mid = on_slider(&mut s, "Gate", 0.4);
    s.down(start);
    s.move_to(mid, true);
    escape(&mut s);
    assert!(s.model(|d| d.input_fx().settings().is_none()), "closed");
    assert_eq!(sent(&s).len(), 1);
    s.move_to(point(mid.x + px(20.), mid.y), true);
    s.move_to(point(mid.x + px(40.), mid.y), true);
    s.up(point(mid.x + px(40.), mid.y), 1);
    assert_eq!(sent(&s).len(), 1, "one edit in all");
}

#[gpui::test]
fn chord_intervals_step_add_and_remove(cx: &mut TestAppContext) {
    let chord = |v: &[i8]| K::Chord {
        intervals: v.to_vec(),
    };
    let mut s = setup(cx, rack(vec![chord(&[4, 7])]));
    let last = |s: &Setup| sent(s).last().unwrap().1[0].clone();
    s.click("button", &slot(&chord(&[4, 7])));
    s.click("button", "Increase Interval 1");
    assert_eq!(last(&s), chord(&[5, 7]), "4 -> 5");
    s.click("button", "Add an interval");
    assert_eq!(last(&s), chord(&[5, 7, 8]));
    s.click("button", "Decrease Interval 3");
    assert_eq!(last(&s), chord(&[5, 7, 6]), "over the 7");
    s.click("button", "Decrease Interval 1");
    s.click("button", "Decrease Interval 3");
    assert_eq!(last(&s), chord(&[4, 7, 5]));
    s.click("button", "Increase Interval 1");
    assert_eq!(last(&s), chord(&[6, 7, 5]), "4 -> 6 over a 5");
    assert!(has(&mut s, "text", "Interval 1: +6"));
    for _ in 0..3 {
        s.click("button", "Add an interval");
    }
    assert_eq!(last(&s), chord(&[6, 7, 5, 8, 9, 10]));
    assert!(
        !s.element("button", "Add an interval").enabled,
        "six at most"
    );
    let n = sent(&s).len();
    s.click("button", "Add an interval");
    assert_eq!(sent(&s).len(), n);
    for _ in 0..5 {
        s.click("button", "Remove interval 1");
    }
    assert_eq!(last(&s), chord(&[10]));
    assert!(
        !s.element("button", "Remove interval 1").enabled,
        "one at least"
    );
    s.click("button", "Remove interval 1");
    assert_eq!(sent(&s).len(), n + 5);
    assert!(sent(&s).iter().all(|(lane, _)| *lane == 31));
}

#[gpui::test]
fn escape_closes_an_open_list_before_the_popover(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![arp()]));
    s.click("button", &slot(&arp()));
    s.click("menu", "Mode");
    assert!(!s.titles().is_empty());
    escape(&mut s);
    assert!(s.titles().is_empty(), "the list closed");
    assert!(
        s.model(|d| d.input_fx().settings().is_some()),
        "not the popover"
    );
    assert!(has(&mut s, "menu", "Mode"));
    escape(&mut s);
    assert!(s.model(|d| d.input_fx().settings().is_none()));
    assert!(!has(&mut s, "menu", "Mode"));
    // Opened again, its list is closed.
    s.click("button", &slot(&arp()));
    assert!(s.titles().is_empty());
    // Also when the popover closed some other way with its list open.
    s.click("menu", "Mode");
    assert!(!s.titles().is_empty());
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store
            .with_document(doc, |d, _| d.midi_fx_close_settings());
        cx.notify();
    });
    s.cx.run_until_parked();
    assert!(s.titles().is_empty());
    s.click("button", &slot(&arp()));
    assert!(s.titles().is_empty(), "a new popover's lists start closed");
    assert!(sent(&s).is_empty());
}

/// Pre-flight F3: two tracks play through one strip. The popover belongs
/// to the track it was opened on: while the strip shows the other one it
/// is not drawn, and a click where it was edits nothing.
#[gpui::test]
fn the_settings_edit_their_own_track(cx: &mut TestAppContext) {
    let f = mixer_fake();
    f.set_destinations(vec![ext_dest(7, "Rack", MidiMixRow::default())]);
    let transpose = |n: i8| K::Transpose { semitones: n };
    let mut keys = lane_row(31, "Keys", false);
    keys.midi_dest = Some(7);
    keys.input_fx = vec![row(transpose(12))];
    let mut lead = lane_row(32, "Lead", false);
    lead.midi_dest = Some(7);
    lead.input_fx = vec![row(transpose(-5))];
    f.set_lanes(3, vec![keys, lead]);
    let mut s = setup(cx, f);
    s.click("button", &slot(&transpose(12)));
    let up = s.element("button", "Increase Semitones").bounds.center();
    // The strip now shows Lead (armed first).
    let arm = |s: &mut Setup, on: bool| {
        let doc = s.doc();
        s.app.update(&mut s.cx, |a, cx| {
            a.store.with_document(doc, |d, _| {
                d.edit(EditCommand::Lane {
                    edit: LaneEdit::SetFlags {
                        seq: 3,
                        lane: 32,
                        mute: None,
                        solo: None,
                        arm: Some(on),
                    },
                })
            });
            cx.notify();
        });
        s.cx.run_until_parked();
    };
    arm(&mut s, true);
    assert!(has(&mut s, "button", &slot(&transpose(-5))), "Lead's chain");
    assert!(
        !has(&mut s, "button", "Increase Semitones"),
        "Keys' popover is not drawn over Lead's slot"
    );
    s.click_at(up);
    assert!(sent(&s).is_empty(), "nothing edited");
    // Shown again, it edits Keys.
    arm(&mut s, false);
    s.click("button", "Increase Semitones");
    assert_eq!(sent(&s), [(31, vec![transpose(13)])]);
}

#[gpui::test]
fn the_popover_fits_a_low_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![arp()]));
    s.cx.simulate_resize(size(px(1152.), px(720.)));
    s.cx.run_until_parked();
    s.click("button", &slot(&arp()));
    let viewport = s.cx.update(|window, _| window.viewport_size());
    let latch = s.element("checkbox", "Latch").bounds;
    assert!(
        latch.bottom() <= viewport.height && latch.top() >= px(0.),
        "{latch:?} in {viewport:?}"
    );
    let top = s.element("button", "Remove Arpeggiator").bounds;
    assert!(top.top() >= px(0.), "{top:?}");

    // In a window lower than the card, the card starts in the window and
    // scrolls to its last control.
    s.cx.simulate_resize(size(px(1152.), px(240.)));
    s.cx.run_until_parked();
    let low = s.cx.update(|window, _| window.viewport_size()).height;
    let title = s.element("text", "Arpeggiator").bounds;
    assert!(title.top() >= px(0.), "{title:?}");
    assert!(
        s.element("checkbox", "Latch").bounds.bottom() > low,
        "below"
    );
    s.cx.simulate_event(ScrollEvent {
        position: title.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-1000.))),
        ..ScrollEvent::default()
    });
    s.cx.run_until_parked();
    let latch = s.element("checkbox", "Latch").bounds;
    assert!(
        latch.bottom() <= low,
        "{latch:?} after the scroll, in {low:?}"
    );
}

/// Task 6's review: `midi_fx_chain` shows the draft only over the row it
/// began from, also when it is handed a stale copy of the track.
#[gpui::test]
fn a_stale_row_never_shows_the_draft(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![arp()]));
    s.click("button", &slot(&arp()));
    let stale = s.model(|d| d.lanes().iter().find(|l| l.id == 31).cloned().unwrap());
    s.click("button", "Increase Octaves");
    assert_eq!(sent(&s).len(), 1);
    let at = on_slider(&mut s, "Gate", 0.2);
    s.down(at);
    assert!(draft(&mut s).is_some());
    let shown = s.model(|d| d.midi_fx_chain(&stale));
    assert_eq!(shown, stale.input_fx, "not over the row as it was before");
    let fresh = s.model(|d| d.lanes().iter().find(|l| l.id == 31).cloned().unwrap());
    let shown = s.model(|d| d.midi_fx_chain(&fresh));
    assert_ne!(shown, fresh.input_fx, "over its own row it shows");
    let end = on_slider(&mut s, "Gate", 0.2);
    s.up(end, 1);
}

/// Task 9's review (a wrong edit): Keys holds [Transpose, Arp, Arp] and
/// Gate is held on an Arpeggiator when a snapshot (an Undo, the
/// Co-Producer) brings [Arp, Arp, Transpose]. The release never writes
/// into the other Arpeggiator: it edits nothing, and the popover goes.
#[gpui::test]
fn a_held_gate_never_lands_on_the_other_arpeggiator(cx: &mut TestAppContext) {
    held_gate_over_a_reorder(cx, 0);
}

#[gpui::test]
fn a_held_gate_on_the_second_arpeggiator_never_lands_on_the_first(cx: &mut TestAppContext) {
    held_gate_over_a_reorder(cx, 1);
}

/// Gate held on Arpeggiator `held` (0 or 1) of [Transpose, Arp, Arp]
/// while a snapshot brings [Arp, Arp, Transpose].
fn held_gate_over_a_reorder(cx: &mut TestAppContext, held: usize) {
    let up = K::Transpose { semitones: 12 };
    let mut s = setup(cx, rack(vec![up.clone(), arp(), arp()]));
    let arps = s.all("button", &slot(&arp()));
    assert_eq!(arps.len(), 2);
    s.click_at(arps[held].bounds.center());
    let at = on_slider(&mut s, "Gate", 0.2);
    s.down(at);
    assert!(draft(&mut s).is_some(), "held");
    let (fake, app, doc) = (s.fake.clone(), s.app.clone(), s.doc());
    s.cx.update(|_, cx| {
        let mut lanes = fake.lanes_of(3);
        lanes[0].input_fx = vec![row(arp()), row(arp()), row(up.clone())];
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
    let at = on_gate_or_last(&mut s, at);
    s.move_to(at, true);
    s.up(at, 1);
    assert!(sent(&s).is_empty(), "slot {held}: {:?}", sent(&s));
    assert!(!has(&mut s, "slider", "Gate"), "slot {held}: closed");
    assert!(s.model(|d| d.input_fx().settings().is_none()));
}

/// Where Gate is now, or `at` once the popover is gone.
fn on_gate_or_last(s: &mut Setup, at: Point<Pixels>) -> Point<Pixels> {
    if has(s, "slider", "Gate") {
        on_slider(s, "Gate", 0.8)
    } else {
        point(at.x + px(40.), at.y)
    }
}

fn euclid() -> K {
    default_kind(InputFxName::Euclidean)
}

/// `k` as a Euclidean effect edited by `f`.
fn edited(k: K, f: impl FnOnce(&mut K)) -> K {
    let mut k = k;
    f(&mut k);
    k
}

#[gpui::test]
fn euclidean_shows_its_controls_and_edits_once_each(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![euclid()]));
    s.click("button", &slot(&euclid()));
    assert!(has(&mut s, "text", "Steps 8"));
    assert!(has(&mut s, "text", "Hits 3"));
    assert!(has(&mut s, "text", "Rotate 0"));
    assert_eq!(s.value("menu", "Rate").as_deref(), Some("1/16"));
    assert_eq!(s.value("menu", "Feel").as_deref(), Some("Straight"));
    assert_eq!(s.value("slider", "Gate").as_deref(), Some("50"));
    assert_eq!(s.value("menu", "Velocity").as_deref(), Some("As Played"));
    assert_eq!(s.value("menu", "Plays").as_deref(), Some("Held notes"));
    assert_eq!(s.value("menu", "Order").as_deref(), Some("All at once"));
    assert!(!s.element("checkbox", "Latch").selected);
    assert!(!has(&mut s, "button", "Increase Pitch"), "held");
    assert!(has(&mut s, "text", "Pattern x..x..x."));
    assert!(sent(&s).is_empty(), "looking edits nothing");

    // Steppers.
    s.click("button", "Increase Rotate");
    assert_eq!(
        sent(&s).last().unwrap().1[0],
        edited(euclid(), |k| {
            if let K::Euclidean { rotation, .. } = k {
                *rotation = 1;
            }
        })
    );
    assert!(has(&mut s, "text", "Pattern .x..x..x"));
    s.click("button", "Decrease Hits");
    assert!(has(&mut s, "text", "Hits 2"));
    assert_eq!(sent(&s).len(), 2);

    // Order menu and latch.
    s.click("menu", "Order");
    assert_eq!(s.titles(), ["All at once", "Up", "Down", "As played"]);
    s.click("menuitem", "Down");
    assert_eq!(sent(&s).len(), 3);
    s.click("checkbox", "Latch");
    let K::Euclidean { source, .. } = sent(&s).last().unwrap().1[0].clone() else {
        unreachable!()
    };
    assert_eq!(
        source,
        EuclidSourceRow::Held {
            order: EuclidOrderRow::Down,
            latch: true
        }
    );

    // Plays: On its own.
    s.click("menu", "Plays");
    assert_eq!(s.titles(), ["Held notes", "On its own"]);
    s.click("menuitem", "On its own");
    let K::Euclidean {
        source, velocity, ..
    } = sent(&s).last().unwrap().1[0].clone()
    else {
        unreachable!()
    };
    assert_eq!(source, EuclidSourceRow::Own { pitch: 36 });
    assert_eq!(velocity, Some(100));
    assert!(has(&mut s, "text", "C2 (36)"));
    assert!(has(&mut s, "button", "Increase Pitch"));
    assert!(!has(&mut s, "menu", "Order"), "own has no order");
    assert!(!has(&mut s, "checkbox", "Latch"));
    assert!(has(&mut s, "button", "Increase Fixed velocity"));
    s.click("button", "Increase Pitch");
    let K::Euclidean { source, .. } = sent(&s).last().unwrap().1[0].clone() else {
        unreachable!()
    };
    assert_eq!(source, EuclidSourceRow::Own { pitch: 37 });
}

#[gpui::test]
fn euclidean_gate_drag_is_one_edit_and_steps_clamp(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![euclid()]));
    s.click("button", &slot(&euclid()));
    let at = on_slider(&mut s, "Gate", 0.2);
    s.down(at);
    assert!(has(&mut s, "text", "Gate 44%"));
    assert!(sent(&s).is_empty());
    s.up(at, 1);
    assert_eq!(sent(&s).len(), 1);
    let K::Euclidean { gate, .. } = sent(&s)[0].1[0].clone() else {
        unreachable!()
    };
    assert_eq!(gate, 44);
    // Steps shrink: hits follow.
    for _ in 0..7 {
        s.click("button", "Decrease Steps");
    }
    assert!(has(&mut s, "text", "Steps 1"));
    assert!(has(&mut s, "text", "Hits 1"));
    assert!(!s.element("button", "Decrease Steps").enabled);
}

/// The track hides while a slider is held: the popover closes with one
/// edit where the slider was, and the moves after it send nothing.
#[gpui::test]
fn a_slider_held_as_its_strip_hides_is_one_edit(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![arp()]));
    s.click("button", &slot(&arp()));
    let start = on_slider(&mut s, "Gate", 0.2);
    let mid = on_slider(&mut s, "Gate", 0.4);
    s.down(start);
    s.move_to(mid, true);
    let held = draft(&mut s).expect("a draft");
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store.with_document(doc, |d, _| {
            d.edit(EditCommand::Lane {
                edit: LaneEdit::SetHidden {
                    seq: 3,
                    lanes: vec![31],
                    hidden: true,
                },
            });
            d.with_mixer(|m, d| m.refresh_if_needed(d));
        });
        cx.notify();
    });
    s.cx.run_until_parked();
    assert!(s.model(|d| d.input_fx().settings().is_none()), "closed");
    assert_eq!(sent(&s), [(31, vec![held])]);
    s.move_to(point(mid.x + px(40.), mid.y), true);
    s.up(point(mid.x + px(40.), mid.y), 1);
    assert_eq!(sent(&s).len(), 1, "one edit in all");
}

/// The track hidden by a Redo, with a step still to redo: the slider's
/// own edit would end that, so the popover closes with none.
#[gpui::test]
fn a_slider_held_as_a_redo_hides_its_strip_is_no_edit(cx: &mut TestAppContext) {
    let mut s = setup(cx, rack(vec![arp()]));
    s.click("button", &slot(&arp()));
    let start = on_slider(&mut s, "Gate", 0.2);
    let mid = on_slider(&mut s, "Gate", 0.4);
    s.down(start);
    s.move_to(mid, true);
    assert!(draft(&mut s).is_some());
    let mut lanes = s.fake.lanes_of(3);
    lanes[0].hidden = true;
    s.fake.set_lanes(3, lanes);
    let mut next = s.fake.snap();
    next.redo_label = Some("Rename Track".into());
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store.with_document(doc, |d, _| {
            next.version = next.version.max(d.snapshot().version) + 1;
            d.apply(next);
            d.with_mixer(|m, d| m.refresh_if_needed(d));
        });
        cx.notify();
    });
    s.cx.run_until_parked();
    assert!(s.model(|d| d.input_fx().settings().is_none()), "closed");
    s.move_to(point(mid.x + px(40.), mid.y), true);
    s.up(point(mid.x + px(40.), mid.y), 1);
    assert!(sent(&s).is_empty(), "{:?}", sent(&s));
    assert!(draft(&mut s).is_none());
}
