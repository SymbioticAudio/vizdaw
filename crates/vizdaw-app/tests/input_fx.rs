//! The MIDI FX section's model (Swift `InputFxModelTests`): add, remove,
//! reorder, bypass and settings are one lane edit each; a slider drag is
//! one edit at its end, and never on a row that changed while it was held
//! (Ruling 5); the chain is bounded; the section lights; the editor
//! follows the document. The settings' sliders and interval steps.

mod support;

use std::sync::Arc;

use support::{FakeSession, editor_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::input_fx::settings::{
    DIVISIONS, FEELS, FxSlider, added_interval, euclid_dots, euclid_hits, euclid_own,
    euclid_rotation, euclid_steps, next_interval, pitch_title,
};
use vizdaw_app::input_fx::{self, ADD_FIRST, CHAIN_FULL, InputFxName as N, ONE_QUANTIZE};
use vizdaw_app::mixer::MixerPlacement as P;
use vizdaw_app::mixer::layout::RowHeights;
use vizdaw_ffi::edit::{EditCommand, FxActsOnRow, LaneEdit};
use vizdaw_ffi::input_fx::{
    ArpModeRow, EuclidOrderRow, EuclidSourceRow, FeelRow, InputFxKindRow, InputFxRow,
};
use vizdaw_ffi::tracks::TrackKindRow;

fn row(kind: InputFxKindRow, bypass: bool) -> InputFxRow {
    InputFxRow { kind, bypass }
}

fn up12() -> InputFxRow {
    row(InputFxKindRow::Transpose { semitones: 12 }, false)
}

fn arp() -> InputFxRow {
    row(input_fx::default_kind(N::Arpeggiator), false)
}

/// Song's Chords lane (31) with `chain`, the editor open on it.
fn model(chain: Vec<InputFxRow>) -> (Arc<FakeSession>, DocumentModel) {
    let f = editor_fake();
    let mut lanes = f.lanes_of(3);
    lanes[1].input_fx = chain;
    f.set_lanes(3, lanes);
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.select(Some(3));
    m.midi_fx_open(31);
    (f, m)
}

/// A new snapshot in which lane 31 holds `chain`, as an Undo brings.
fn set_chain(f: &FakeSession, m: &mut DocumentModel, lane: u64, chain: Vec<InputFxRow>) {
    let mut lanes = f.lanes_of(3);
    let l = lanes.iter_mut().find(|l| l.id == lane).unwrap();
    l.input_fx = chain;
    f.set_lanes(3, lanes);
    let mut s = f.snap();
    s.version = s.version.max(m.snapshot().version) + 1;
    m.apply(s);
}

fn velocity(scale: u16) -> InputFxKindRow {
    InputFxKindRow::Velocity {
        scale,
        offset: 0,
        min: 1,
        max: 127,
        fixed: None,
    }
}

/// Selects slot `i` of lane 31, as a click on it does.
fn select(m: &mut DocumentModel, i: usize) {
    m.midi_fx_click_slot(i, 31, 1, P::Window, false);
}

/// Lane 31 as the document shows it now.
fn shown(m: &DocumentModel) -> Vec<InputFxRow> {
    let lane = m.lanes().iter().find(|l| l.id == 31).unwrap().clone();
    m.midi_fx_chain(&lane)
}

fn last(f: &FakeSession) -> Option<Vec<InputFxRow>> {
    match f.edits().last() {
        Some(EditCommand::Lane {
            edit:
                LaneEdit::SetInputFx {
                    seq: 3,
                    lane: 31,
                    chain,
                },
        }) => Some(chain.clone()),
        _ => None,
    }
}

/// The one step a chain's first effect is: the chain, and Playback.
fn first_add(chain: Vec<InputFxRow>) -> Vec<(String, Vec<EditCommand>)> {
    let (seq, lane) = (3, 31);
    let edits = [
        LaneEdit::SetInputFx { seq, lane, chain },
        LaneEdit::SetFxActsOn {
            seq,
            lane,
            acts_on: FxActsOnRow::Playback,
        },
    ];
    let cmds = edits.map(|edit| EditCommand::Lane { edit }).to_vec();
    vec![(ADD_FIRST.to_owned(), cmds)]
}

/// Owner 2026-12-21: the first effect is heard on the notes already
/// there; a chain that has effects keeps its mode.
#[test]
fn the_first_effect_turns_to_playback_and_later_ones_do_not() {
    let (f, mut m) = model(vec![]);
    m.midi_fx_add(N::Transpose);
    assert_eq!(f.edit_alls(), first_add(vec![up12()]));
    assert!(f.edits().is_empty(), "one step");
    let (f, mut m) = model(vec![up12()]);
    m.midi_fx_add(N::Transpose);
    assert!(f.edit_alls().is_empty());
    assert_eq!(last(&f), Some(vec![up12(), up12()]));
}

#[test]
fn add_remove_reorder_and_bypass_are_one_edit_each() {
    let (f, mut m) = model(vec![]);
    m.midi_fx_add(N::Arpeggiator);
    assert_eq!(f.edit_alls(), first_add(vec![arp()]));
    assert_eq!(m.input_fx().selected(), Some(0));
    let (f, mut m) = model(vec![arp()]);
    m.midi_fx_add(N::Transpose);
    assert_eq!(last(&f), Some(vec![arp(), up12()]));
    let (f, mut m) = model(vec![arp(), up12()]);
    let before = f.edits().len();
    assert!(m.midi_fx_reorder(31, 1, 0));
    assert_eq!(f.edits().len(), before + 1);
    assert_eq!(last(&f), Some(vec![up12(), arp()]));
    let (f, mut m) = model(vec![up12(), arp()]);
    let before = f.edits().len();
    m.midi_fx_set_bypass(0, true);
    assert_eq!(f.edits().len(), before + 1);
    let bypassed = row(up12().kind, true);
    assert_eq!(last(&f), Some(vec![bypassed, arp()]));
    let (f, mut m) = model(vec![up12(), arp()]);
    m.midi_fx_remove(0);
    assert_eq!(last(&f), Some(vec![arp()]));
    let (f, mut m) = model(vec![up12()]);
    m.midi_fx_update(0, InputFxKindRow::Transpose { semitones: -7 });
    let down7 = row(InputFxKindRow::Transpose { semitones: -7 }, false);
    assert_eq!(last(&f), Some(vec![down7]));
    let before = f.edits().len();
    m.midi_fx_update(0, InputFxKindRow::Transpose { semitones: -7 });
    m.midi_fx_update(1, InputFxKindRow::Transpose { semitones: 1 });
    assert_eq!(
        f.edits().len(),
        before,
        "the same settings, or no row: no edit"
    );
}

#[test]
fn a_slider_drag_is_one_edit_at_its_end() {
    let (f, mut m) = model(vec![row(input_fx::default_kind(N::Velocity), false)]);
    select(&mut m, 0);
    let before = f.edits().len();
    m.midi_fx_begin_draft();
    for scale in [110, 120, 130, 140] {
        m.midi_fx_set_draft(velocity(scale));
        assert_eq!(shown(&m)[0].kind, velocity(scale));
    }
    assert_eq!(f.edits().len(), before, "no edit while dragging");
    m.midi_fx_commit_draft();
    assert_eq!(f.edits().len(), before + 1);
    assert_eq!(last(&f).unwrap()[0].kind, velocity(140));
    m.midi_fx_begin_draft();
    m.midi_fx_commit_draft();
    assert_eq!(
        f.edits().len(),
        before + 1,
        "an unchanged drag edits nothing"
    );
}

/// Final review m1 (Task 9 m1): a keyboard arrow changes a slider without
/// a drag; each such change is one edit. The view never takes this path
/// (pre-flight F2): it is the model's rule for a change with no draft.
#[test]
fn a_slider_change_without_a_drag_is_one_edit_each() {
    let (f, mut m) = model(vec![row(input_fx::default_kind(N::Velocity), false)]);
    select(&mut m, 0);
    let before = f.edits().len();
    m.midi_fx_set_draft(velocity(110));
    assert_eq!(
        f.edits().len(),
        before + 1,
        "the change is kept, not snapped back"
    );
    assert_eq!(last(&f).unwrap()[0].kind, velocity(110));
    assert!(m.input_fx().draft().is_none(), "no draft is left behind");
    m.midi_fx_set_draft(velocity(120));
    assert_eq!(f.edits().len(), before + 2, "one edit per change");
    assert_eq!(last(&f).unwrap()[0].kind, velocity(120));
    m.midi_fx_open(31);
    m.midi_fx_set_draft(velocity(130));
    assert_eq!(f.edits().len(), before + 2, "nothing selected: no edit");
}

#[test]
fn a_draft_belongs_to_its_row() {
    let (f, mut m) = model(vec![up12(), arp()]);
    select(&mut m, 0);
    m.midi_fx_begin_draft();
    assert_eq!(
        m.input_fx().draft_slot(),
        Some((31, 0)),
        "its track and slot"
    );
    m.midi_fx_set_draft(InputFxKindRow::Transpose { semitones: 5 });
    let before = f.edits().len();
    select(&mut m, 1);
    assert!(m.input_fx().draft().is_none());
    assert_eq!(m.input_fx().draft_slot(), None);
    assert_eq!(shown(&m), vec![up12(), arp()]);
    m.midi_fx_commit_draft();
    assert_eq!(f.edits().len(), before);
}

/// Review Focus 3: the chain changed while the slider was held.
#[test]
fn a_draft_never_lands_on_a_changed_row() {
    for now in [
        vec![arp()],
        vec![],
        vec![row(InputFxKindRow::Transpose { semitones: 3 }, false)],
    ] {
        let (f, mut m) = model(vec![up12()]);
        m.midi_fx_open(31);
        m.midi_fx_click_slot(0, 31, 1, P::Window, false);
        m.midi_fx_begin_draft();
        m.midi_fx_set_draft(InputFxKindRow::Transpose { semitones: 5 });
        assert_eq!(
            shown(&m),
            vec![row(InputFxKindRow::Transpose { semitones: 5 }, false)]
        );
        set_chain(&f, &mut m, 31, now.clone()); // a new snapshot, as an Undo brings
        assert_eq!(shown(&m), now, "the new chain shows, not the draft");
        assert!(
            m.input_fx().draft().is_none(),
            "the snapshot drops the draft, so a held slider sees none"
        );
        let before = f.edits().len();
        m.midi_fx_commit_draft();
        assert_eq!(f.edits().len(), before, "{now:?}");
        assert!(m.input_fx().draft().is_none());
    }
}

/// A snapshot that leaves the drafted row as it was keeps the draft: a
/// bypass on another row, say.
#[test]
fn a_draft_outlives_a_snapshot_that_keeps_its_row() {
    let (f, mut m) = model(vec![up12(), arp()]);
    select(&mut m, 0);
    m.midi_fx_begin_draft();
    m.midi_fx_set_draft(InputFxKindRow::Transpose { semitones: 5 });
    m.midi_fx_set_bypass(1, true);
    let five = InputFxKindRow::Transpose { semitones: 5 };
    assert_eq!(m.input_fx().draft(), Some(&five));
    let before = f.edits().len();
    m.midi_fx_commit_draft();
    assert_eq!(f.edits().len(), before + 1);
    assert_eq!(
        last(&f),
        Some(vec![row(five, false), row(arp().kind, true)])
    );
}

#[test]
fn reorder_is_one_edit_and_the_selection_follows() {
    let t = |s| row(InputFxKindRow::Transpose { semitones: s }, false);
    let (f, mut m) = model(vec![t(1), t(2), t(3)]);
    select(&mut m, 0);
    let before = f.edits().len();
    assert!(m.midi_fx_reorder(31, 0, 2));
    assert_eq!(f.edits().len(), before + 1);
    assert_eq!(last(&f), Some(vec![t(2), t(3), t(1)]), "slot 0 lands at 2");
    assert_eq!(m.input_fx().selected(), Some(2), "the moved row");
    assert!(m.midi_fx_reorder(31, 0, 1));
    assert_eq!(last(&f), Some(vec![t(3), t(2), t(1)]));
    assert_eq!(m.input_fx().selected(), Some(2), "another row: kept");
    assert!(m.midi_fx_reorder(31, 2, 0));
    assert_eq!(last(&f), Some(vec![t(1), t(3), t(2)]));
    assert_eq!(m.input_fx().selected(), Some(0), "the moved row, again");
    assert!(m.midi_fx_reorder(31, 1, 2));
    assert_eq!(m.input_fx().selected(), Some(0), "a row on neither side");
    // A reorder drops a slider's draft.
    m.midi_fx_begin_draft();
    m.midi_fx_set_draft(InputFxKindRow::Transpose { semitones: 9 });
    assert!(m.midi_fx_reorder(31, 2, 1));
    assert!(m.input_fx().draft().is_none());
}

#[test]
fn a_reorder_of_another_tracks_slot_is_refused() {
    let (f, mut m) = model(vec![up12(), arp()]);
    let before = f.edits().len();
    assert!(!m.midi_fx_reorder(99, 1, 0), "a track not shown");
    assert_eq!(m.input_fx().lane(), Some(31), "the editor stays");
    assert!(!m.midi_fx_reorder(31, 2, 0), "no slot 2");
    assert!(!m.midi_fx_reorder(31, 0, 2), "no place 2");
    assert!(!m.midi_fx_reorder(31, 1, 1), "nothing moved");
    assert_eq!(f.edits().len(), before);
}

#[test]
fn sliders_keep_the_other_settings() {
    let arp = |gate| InputFxKindRow::Arpeggiator {
        mode: ArpModeRow::Up,
        division: 16,
        feel: FeelRow::Straight,
        octaves: 1,
        gate,
        velocity: None,
        latch: false,
    };
    let vel = |scale, offset| InputFxKindRow::Velocity {
        scale,
        offset,
        min: 1,
        max: 127,
        fixed: None,
    };
    let q = |strength| InputFxKindRow::InputQuantize {
        grid: 3840,
        strength,
    };
    let cases = [
        (FxSlider::Gate, N::Arpeggiator, 50, arp(5), arp(200)),
        (FxSlider::Scale, N::Velocity, 100, vel(0, 0), vel(400, 0)),
        (
            FxSlider::Offset,
            N::Velocity,
            0,
            vel(100, -127),
            vel(100, 127),
        ),
        (FxSlider::Strength, N::InputQuantize, 100, q(0), q(100)),
    ];
    for (s, n, default, low, high) in cases {
        let k = input_fx::default_kind(n);
        let (lo, hi) = s.range();
        assert_eq!(s.of(&k), Some(default), "{s:?}");
        assert_eq!(s.with(&k, lo), low, "{s:?} at its low end");
        assert_eq!(s.with(&k, lo - 1), low, "{s:?} one below");
        assert_eq!(s.with(&k, hi), high, "{s:?} at its high end");
        assert_eq!(s.with(&k, hi + 1), high, "{s:?} one above");
        assert_eq!(s.of(&s.with(&k, hi)), Some(hi));
        let other = input_fx::default_kind(N::Transpose);
        assert_eq!(s.of(&other), None, "{s:?} on another effect");
        assert_eq!(s.with(&other, lo), other, "{s:?}: another effect is kept");
    }
    assert_eq!(FxSlider::Gate.range(), (5, 200));
    assert_eq!(FxSlider::Scale.range(), (0, 400));
    assert_eq!(FxSlider::Offset.range(), (-127, 127));
    assert_eq!(FxSlider::Strength.range(), (0, 100));
    assert_eq!(FxSlider::Gate.text(50), "Gate 50%");
    assert_eq!(FxSlider::Scale.text(100), "Scale 100%");
    assert_eq!(FxSlider::Offset.text(0), "Offset +0");
    assert_eq!(FxSlider::Offset.text(-5), "Offset \u{2212}5");
    assert_eq!(FxSlider::Strength.text(100), "Strength 100%");
    let labels = [
        FxSlider::Gate,
        FxSlider::Scale,
        FxSlider::Offset,
        FxSlider::Strength,
    ]
    .map(FxSlider::label);
    assert_eq!(labels, ["Gate", "Scale", "Offset", "Strength"]);
    assert_eq!(DIVISIONS, [1, 2, 4, 8, 16, 32, 64]);
    assert_eq!(
        FEELS,
        [
            (FeelRow::Straight, "Straight"),
            (FeelRow::Dotted, "Dotted"),
            (FeelRow::Triplet, "Triplet")
        ]
    );
}

#[test]
fn intervals_step_over_zero_and_each_other() {
    assert_eq!(next_interval(-1, 1, &[]), Some(1));
    assert_eq!(next_interval(4, 1, &[5, 7]), Some(6));
    assert_eq!(next_interval(48, 1, &[]), None);
    assert_eq!(added_interval(&[4, 7]), Some(8));
    assert_eq!(added_interval(&[48]), Some(-1));
    assert_eq!(added_interval(&[1, 2, 3, 4, 5, 6]), None);
}

#[test]
fn the_chain_is_bounded() {
    let (f, mut m) = model(vec![up12(); 8]);
    let before = f.edits().len();
    m.midi_fx_add(N::Chord);
    assert_eq!(f.edits().len(), before);
    assert_eq!(m.status(), Some(CHAIN_FULL));
    let (f, mut m) = model(vec![row(input_fx::default_kind(N::InputQuantize), false)]);
    let before = f.edits().len();
    m.midi_fx_add(N::InputQuantize);
    assert_eq!(f.edits().len(), before);
    assert_eq!(m.status(), Some(ONE_QUANTIZE));
}

#[test]
fn the_section_is_lit_for_an_active_chain() {
    let mut l = support::lane_row(31, "Chords", false);
    assert!(!input_fx::is_lit(&l));
    l.input_fx = vec![row(InputFxKindRow::Transpose { semitones: 3 }, true)];
    assert!(!input_fx::is_lit(&l), "all bypassed");
    l.input_fx.push(row(
        InputFxKindRow::Chord {
            intervals: vec![4, 7],
        },
        false,
    ));
    assert!(input_fx::is_lit(&l));
    assert!(input_fx::shows_section(&l));
    let mut audio = support::lane_row(40, "Vox", false);
    audio.kind = TrackKindRow::Audio;
    audio.input_fx = l.input_fx.clone();
    assert!(
        !input_fx::shows_section(&audio) && !input_fx::is_lit(&audio),
        "no MIDI FX section on an audio track"
    );
}

#[test]
fn the_chain_follows_an_undone_lane_and_closes_with_the_sequence() {
    let (f, mut m) = model(vec![up12()]);
    let lane = m.lanes()[1].clone();
    assert_eq!(m.midi_fx_chain(&lane), vec![up12()]);
    let mut lanes = f.lanes_of(3);
    lanes.retain(|l| l.id != 31);
    f.set_lanes(3, lanes);
    let mut s = f.snap();
    s.version += 1;
    m.apply(s);
    let before = f.edits().len();
    m.midi_fx_add(N::Transpose);
    assert_eq!(f.edits().len(), before, "the lane is gone: no edit");
    let (_, mut m2) = model(vec![up12()]);
    m2.select(Some(2));
    assert_eq!(m2.input_fx().lane(), None);
}

#[test]
fn titles_summaries_and_grids() {
    let q = InputFxKindRow::InputQuantize {
        grid: 3840,
        strength: 100,
    };
    assert_eq!(input_fx::title(&q), "Input Quantize");
    assert_eq!(input_fx::default_kind(N::InputQuantize), q);
    assert_eq!(
        input_fx::summary(&input_fx::default_kind(N::Arpeggiator)),
        "Up 1/16 \u{B7} 1 oct \u{B7} 50%"
    );
    assert_eq!(
        input_fx::summary(&InputFxKindRow::Transpose { semitones: -5 }),
        "\u{2212}5"
    );
    assert_eq!(
        input_fx::summary(&InputFxKindRow::Chord {
            intervals: vec![4, 7]
        }),
        "+4 +7"
    );
    assert_eq!(input_fx::mode_title(ArpModeRow::UpDown), "Up/Down");
    assert_eq!(input_fx::InputFxName::ALL.len(), 6);
    let grids = input_fx::quantize_grids();
    assert_eq!(grids.len(), 15);
    for (t, n) in [("1/16", 3840), ("1/8T", 5120), ("1/4.", 23_040)] {
        assert!(grids.contains(&(t.to_string(), n)), "{t}");
    }
}

#[test]
fn an_undone_sequence_closes_the_editor() {
    let (f, mut m) = model(vec![up12()]);
    assert_eq!(m.input_fx().lane(), Some(31));
    f.remove_sequence(3);
    let mut s = f.snap();
    s.version += 1;
    m.apply(s);
    assert_ne!(m.selected_seq(), Some(3));
    assert_eq!(m.input_fx().lane(), None);
}

#[test]
fn the_midi_fx_row_heights() {
    assert_eq!(RowHeights::midi_fx(0), RowHeights::INSERTS);
    assert_eq!(RowHeights::midi_fx(2), 14. + 3. * 2. + 2. * 20. + 24.);
    assert_eq!(RowHeights::midi_fx(8), 14. + 8. * 2. + 8. * 20.);
}

/// Task 9's review (a wrong edit): two alike effects trade places in a
/// snapshot (an Undo, the Co-Producer) while a slider is held. A draft
/// compared by value alone would still "hold" on the other Arpeggiator.
/// The release edits nothing; the popover and the selection go.
#[test]
fn a_draft_never_lands_on_the_other_of_two_alike_effects() {
    for held in [1, 2] {
        let (f, mut m) = model(vec![up12(), arp(), arp()]);
        select(&mut m, held);
        m.midi_fx_begin_draft();
        let mut gate = arp().kind;
        let InputFxKindRow::Arpeggiator { gate: g, .. } = &mut gate else {
            unreachable!()
        };
        *g = 120;
        m.midi_fx_set_draft(gate);
        set_chain(&f, &mut m, 31, vec![arp(), arp(), up12()]);
        assert!(m.input_fx().draft().is_none(), "slot {held}: dropped");
        assert_eq!(m.input_fx().settings(), None, "slot {held}: closed");
        assert_eq!(m.input_fx().selected(), None, "slot {held}");
        let before = f.edits().len();
        m.midi_fx_commit_draft();
        m.midi_fx_close_settings();
        assert_eq!(f.edits().len(), before, "slot {held}: nothing sent");
    }
}

/// A snapshot that leaves the chain as it was (another track's edit, a
/// new version) keeps the popover, the selection and the draft.
#[test]
fn a_snapshot_that_keeps_the_chain_keeps_the_popover() {
    let (f, mut m) = model(vec![up12(), arp()]);
    select(&mut m, 1);
    m.midi_fx_begin_draft();
    set_chain(&f, &mut m, 31, vec![up12(), arp()]);
    assert_eq!(m.input_fx().settings().map(|s| s.index), Some(1));
    assert_eq!(m.input_fx().selected(), Some(1));
    assert!(m.input_fx().draft().is_some());
    // Another row changed by a snapshot: no row is known to be the one
    // the popover named any more.
    set_chain(&f, &mut m, 31, vec![row(up12().kind, true), arp()]);
    assert_eq!(m.input_fx().settings(), None);
    assert!(m.input_fx().draft().is_none());
}

/// Task 6's review: the popover names a slot by its place. The editor's
/// own reorder and remove move it with its row (or close it with its row);
/// it never shows or edits the effect that took its place.
#[test]
fn the_popover_follows_its_row_through_a_reorder_or_a_remove() {
    let t = |s| row(InputFxKindRow::Transpose { semitones: s }, false);
    let (f, mut m) = model(vec![t(1), t(2), t(3)]);
    select(&mut m, 0);
    let at = |m: &DocumentModel| m.input_fx().settings().map(|s| s.index);
    assert!(m.midi_fx_reorder(31, 0, 2));
    assert_eq!(last(&f), Some(vec![t(2), t(3), t(1)]));
    assert_eq!(at(&m), Some(2), "the moved row");
    assert!(m.midi_fx_reorder(31, 1, 0));
    assert_eq!(at(&m), Some(2), "a row on neither side");
    assert!(m.midi_fx_reorder(31, 0, 2));
    assert_eq!(last(&f), Some(vec![t(2), t(1), t(3)]));
    assert_eq!(at(&m), Some(1), "a row moved over it");
    m.midi_fx_remove(0);
    assert_eq!(last(&f), Some(vec![t(1), t(3)]));
    assert_eq!(at(&m), Some(0), "a row removed before it");
    assert_eq!(m.input_fx().selected(), Some(0));
    m.midi_fx_remove(1);
    assert_eq!(at(&m), Some(0), "a row removed after it");
    m.midi_fx_remove(0);
    assert_eq!(at(&m), None, "its own row removed");
    // An Undo of the editor's own edit moves rows too: the popover goes.
    let (f, mut m) = model(vec![t(1), t(2)]);
    select(&mut m, 1);
    assert!(m.midi_fx_reorder(31, 1, 0));
    assert_eq!(at(&m), Some(0));
    set_chain(&f, &mut m, 31, vec![t(1), t(2)]);
    assert_eq!(at(&m), None, "undone");
}

fn euclid(steps: u8, hits: u8, rotation: u8) -> InputFxKindRow {
    InputFxKindRow::Euclidean {
        steps,
        hits,
        rotation,
        division: 16,
        feel: FeelRow::Straight,
        gate: 50,
        velocity: None,
        source: EuclidSourceRow::Held {
            order: EuclidOrderRow::AllAtOnce,
            latch: false,
        },
    }
}

#[test]
fn euclidean_is_offered_and_defaults() {
    assert!(N::ALL.contains(&N::Euclidean));
    assert_eq!(N::ALL.len(), 6);
    assert_eq!(input_fx::default_kind(N::Euclidean), euclid(8, 3, 0));
    assert_eq!(input_fx::title(&euclid(8, 3, 0)), "Euclidean");
    assert_eq!(FxSlider::Gate.of(&euclid(8, 3, 0)), Some(50));
    let mut wide = euclid(8, 3, 0);
    let InputFxKindRow::Euclidean { gate, .. } = &mut wide else {
        unreachable!()
    };
    *gate = 200;
    assert_eq!(FxSlider::Gate.with(&euclid(8, 3, 0), 500), wide);
    // Adding it is one edit.
    let (f, mut m) = model(vec![]);
    m.midi_fx_add(N::Euclidean);
    assert_eq!(
        f.edit_alls(),
        first_add(vec![row(input_fx::default_kind(N::Euclidean), false)])
    );
}

#[test]
fn summary_names_the_pattern() {
    assert_eq!(input_fx::summary(&euclid(8, 3, 0)), "E(3,8) 1/16");
    assert_eq!(input_fx::summary(&euclid(8, 3, 1)), "E(3,8)+1 1/16");
    let mut triplet = euclid(5, 2, 0);
    let InputFxKindRow::Euclidean { division, feel, .. } = &mut triplet else {
        unreachable!()
    };
    (*division, *feel) = (8, FeelRow::Triplet);
    assert_eq!(input_fx::summary(&triplet), "E(2,5) 1/8T");
}

#[test]
fn hits_clamp_when_steps_shrink() {
    let k = euclid(8, 3, 5);
    assert_eq!(euclid_steps(&k, 2), Some(euclid(2, 2, 1)));
    assert_eq!(
        euclid_steps(&k, 0),
        Some(euclid(1, 1, 0)),
        "steps stop at 1"
    );
    assert_eq!(euclid_steps(&k, 99), Some(euclid(32, 3, 5)), "and at 32");
    assert_eq!(euclid_hits(&k, 9), Some(euclid(8, 8, 5)));
    assert_eq!(euclid_hits(&k, 0), Some(euclid(8, 0, 5)));
    assert_eq!(euclid_rotation(&k, 99), Some(euclid(8, 3, 7)));
    assert_eq!(
        euclid_steps(&InputFxKindRow::Transpose { semitones: 1 }, 4),
        None
    );
}

#[test]
fn own_switch_sets_fixed_velocity() {
    let k = euclid(8, 3, 0);
    let own = euclid_own(&k, true).unwrap();
    let InputFxKindRow::Euclidean {
        velocity, source, ..
    } = &own
    else {
        unreachable!()
    };
    assert_eq!(*velocity, Some(100));
    assert_eq!(*source, EuclidSourceRow::Own { pitch: 36 });
    // A velocity already fixed stays.
    let mut fixed = euclid(8, 3, 0);
    let InputFxKindRow::Euclidean { velocity, .. } = &mut fixed else {
        unreachable!()
    };
    *velocity = Some(64);
    let own = euclid_own(&fixed, true).unwrap();
    let InputFxKindRow::Euclidean { velocity, .. } = own else {
        unreachable!()
    };
    assert_eq!(velocity, Some(64));
    // Back to held: the fixed velocity is kept, the source is the default.
    let back = euclid_own(&euclid_own(&k, true).unwrap(), false).unwrap();
    let InputFxKindRow::Euclidean {
        velocity, source, ..
    } = back
    else {
        unreachable!()
    };
    assert_eq!(velocity, Some(100));
    assert_eq!(
        source,
        EuclidSourceRow::Held {
            order: EuclidOrderRow::AllAtOnce,
            latch: false
        }
    );
    assert_eq!(pitch_title(36), "C2 (36)");
    assert_eq!(pitch_title(60), "C4 (60)");
}

#[test]
fn the_pattern_row_matches_euclid_pattern() {
    let dots = |k: &InputFxKindRow| euclid_dots(k);
    let s = |d: Vec<bool>| {
        d.iter()
            .map(|&b| if b { 'x' } else { '.' })
            .collect::<String>()
    };
    assert_eq!(s(dots(&euclid(8, 3, 0))), "x..x..x.");
    assert_eq!(s(dots(&euclid(8, 3, 1))), ".x..x..x");
    assert_eq!(s(dots(&euclid(5, 0, 0))), ".....");
    assert_eq!(s(dots(&euclid(4, 4, 0))), "xxxx");
    for (steps, hits, rot) in [(8, 3, 2), (16, 5, 7), (32, 32, 31), (1, 1, 0)] {
        let bits = core_model::input_fx::euclid_pattern(steps, hits, rot);
        let d = dots(&euclid(steps, hits, rot));
        assert_eq!(d.len(), usize::from(steps));
        for (i, on) in d.iter().enumerate() {
            assert_eq!(*on, bits >> i & 1 == 1, "{steps},{hits},{rot} step {i}");
        }
    }
    assert!(dots(&InputFxKindRow::Transpose { semitones: 1 }).is_empty());
}

#[test]
fn the_toggle_sets_acts_on_with_one_undo_step() {
    let (f, mut m) = model(vec![up12()]);
    assert_eq!(m.midi_fx_acts_on(31), FxActsOnRow::Input);
    assert!(m.midi_fx_set_acts_on(31, FxActsOnRow::Playback));
    assert_eq!(m.midi_fx_acts_on(31), FxActsOnRow::Playback);
    let sets: Vec<_> = f
        .edits()
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                EditCommand::Lane {
                    edit: LaneEdit::SetFxActsOn { .. }
                }
            )
        })
        .collect();
    assert_eq!(
        sets,
        [EditCommand::Lane {
            edit: LaneEdit::SetFxActsOn {
                seq: 3,
                lane: 31,
                acts_on: FxActsOnRow::Playback,
            }
        }]
    );
    assert_eq!(
        m.snapshot().undo_label.as_deref(),
        Some("Set MIDI Effects Mode")
    );
    // The same mode again is no edit; an unknown lane is refused.
    assert!(!m.midi_fx_set_acts_on(31, FxActsOnRow::Playback));
    assert!(!m.midi_fx_set_acts_on(99, FxActsOnRow::Playback));
    assert_eq!(f.edits().len(), sets.len());
    // The chain was not touched.
    assert_eq!(shown(&m), vec![up12()]);
}

#[test]
fn the_heading_text_is_the_same_in_both_modes() {
    assert_eq!(input_fx::heading_title(FxActsOnRow::Input), "MIDI FX");
    assert_eq!(input_fx::heading_title(FxActsOnRow::Playback), "MIDI FX");
}
