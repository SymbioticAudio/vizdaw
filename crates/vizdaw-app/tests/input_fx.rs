//! The MIDI FX section's model (Swift `InputFxModelTests`, minus the
//! drag-reorder and the settings drafts, which wait for a later slice):
//! add, remove and bypass are one lane edit each; the chain is bounded;
//! the section lights; the editor follows the document.

mod support;

use std::sync::Arc;

use support::{FakeSession, editor_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::input_fx::{self, CHAIN_FULL, InputFxName as N, ONE_QUANTIZE};
use vizdaw_app::mixer::layout::RowHeights;
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::input_fx::{ArpModeRow, InputFxKindRow, InputFxRow};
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

#[test]
fn add_remove_and_bypass_are_one_edit_each() {
    let (f, mut m) = model(vec![]);
    m.midi_fx_add(N::Arpeggiator);
    assert_eq!(last(&f), Some(vec![arp()]));
    assert_eq!(m.input_fx().selected(), Some(0));
    let (f, mut m) = model(vec![arp()]);
    m.midi_fx_add(N::Transpose);
    assert_eq!(last(&f), Some(vec![arp(), up12()]));
    let (f, mut m) = model(vec![up12(), arp()]);
    let before = f.edits().len();
    m.midi_fx_set_bypass(0, true);
    assert_eq!(f.edits().len(), before + 1);
    let bypassed = row(up12().kind, true);
    assert_eq!(last(&f), Some(vec![bypassed, arp()]));
    let (f, mut m) = model(vec![up12(), arp()]);
    m.midi_fx_remove(0);
    assert_eq!(last(&f), Some(vec![arp()]));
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
    assert_eq!(input_fx::InputFxName::ALL.len(), 5);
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
