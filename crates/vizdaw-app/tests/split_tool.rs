//! The Split tool (slice midi-regions Task 11): the fourth tool of the
//! arrangement, a click that splits the clicked region (or the selected
//! ones) at the snapped tick, ⌥-click into equal pieces, and the cut line
//! the pointer shows. The editors keep their three tools.

mod support;

use std::sync::Arc;

use support::{FakeSession, editor_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::arrangement::{ArrangeCursor, ArrangementFrame, Edge, Geometry, Point, TimeAxis};
use vizdaw_app::editor::{Snap, Tool};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, RegionEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow};

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;

fn p(x: f32, y: f32) -> Point {
    Point { x, y }
}

/// 384 ticks a point: a 4/4 bar is 160 points, a quarter 40.
fn frame() -> ArrangementFrame {
    ArrangementFrame {
        geometry: Geometry::default(),
        axis: TimeAxis::new(384., 0),
    }
}

fn midi_region(id: u64, tick: i64, length: i64) -> EventRow {
    EventRow {
        duration: length,
        ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
    }
}

/// Chords (31, row 1: y 48-96) holds MIDI region 5 over bar 1 and region
/// 6 over bar 3 (x 320-480); Groove (30, row 0) holds audio region 7 over
/// bar 1. Snap is on (quarters) and the tool is Split.
fn song() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(editor_fake());
    f.set_blocks(3, 30, vec![]);
    let mut audio = EventRow::blank(7, 0, EventKindRow::AudioRegion);
    audio.duration = BAR;
    audio.media = Some(5);
    audio.frames = 96_000;
    f.set_events(3, 30, vec![audio]);
    f.set_events(
        3,
        31,
        vec![midi_region(5, 0, BAR), midi_region(6, 2 * BAR, BAR)],
    );
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.update_layout(|l| l.snap = Snap::default());
    m.set_tool(Tool::Split);
    f.clear_calls();
    (f, m)
}

fn split(regions: Vec<u64>, at: i64) -> EditCommand {
    EditCommand::Region {
        edit: RegionEdit::Split { regions, at },
    }
}

/// The index of `region`'s block on track `lane`.
fn index_of(m: &DocumentModel, lane: u64, region: u64) -> usize {
    m.blocks(lane)
        .iter()
        .position(|b| b.region == Some(region))
        .unwrap_or_else(|| panic!("no block of region {region}"))
}

fn select(m: &mut DocumentModel, lane: u64, region: u64, adding: bool) {
    let block = m.blocks(lane)[index_of(m, lane, region)].clone();
    m.select_block(lane, &block, adding);
}

#[test]
fn split_is_the_fourth_tool_titled_split() {
    assert_eq!(
        Tool::ALL,
        [Tool::Arrow, Tool::Pencil, Tool::Eraser, Tool::Split]
    );
    assert_eq!(Tool::Split.title(), "Split");
    assert_eq!(Tool::Split.name(), "split");
    assert_eq!(AppIcon::of_tool(Tool::Split), AppIcon::SplitTool);
    assert_eq!(AppIcon::SplitTool.role(), "tool.split");
    // The view's split icon is another case.
    assert_eq!(AppIcon::Split.role(), "view.split");
}

#[test]
fn editors_offer_three_tools_and_treat_split_as_arrow() {
    assert_eq!(Tool::EDITOR, [Tool::Arrow, Tool::Pencil, Tool::Eraser]);
    assert_eq!(Tool::Split.in_editor(), Tool::Arrow);
    for t in Tool::EDITOR {
        assert_eq!(t.in_editor(), t);
    }
}

#[test]
fn a_split_click_splits_the_clicked_region_at_the_snapped_tick() {
    let (f, mut m) = song();
    let i = index_of(&m, 31, 6);
    // A quarter and a bit into region 6: the quarter line.
    assert!(m.split_click(31, i, 2 * BAR + Q + 3_000, false));
    assert_eq!(f.edits(), [split(vec![6], 2 * BAR + Q)]);
    // Snap off: where the pointer is.
    let (f, mut m) = song();
    m.update_layout(|l| l.snap.enabled = false);
    assert!(m.split_click(31, i, 2 * BAR + Q + 3_000, false));
    assert_eq!(f.edits(), [split(vec![6], 2 * BAR + Q + 3_000)]);
    // An audio region splits as the audio editor's split does: the core's
    // region split cuts it with the same audio split.
    let (f, mut m) = song();
    let a = index_of(&m, 30, 7);
    assert!(m.split_click(30, a, Q + 100, false));
    assert_eq!(f.edits(), [split(vec![7], Q)]);
}

#[test]
fn a_split_click_on_a_selected_region_splits_every_selected_one() {
    let (f, mut m) = song();
    select(&mut m, 31, 5, false);
    select(&mut m, 31, 6, true);
    select(&mut m, 30, 7, true);
    f.clear_calls();
    let i = index_of(&m, 31, 5);
    assert!(m.split_click(31, i, 2 * Q, false));
    // One command: one undo step.
    let edits = f.edits();
    assert_eq!(edits.len(), 1, "{edits:?}");
    match &edits[0] {
        EditCommand::Region {
            edit: RegionEdit::Split { regions, at },
        } => {
            let mut sorted = regions.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, [5, 6, 7]);
            assert_eq!(regions[0], 5, "the clicked one first");
            assert_eq!(*at, 2 * Q);
        }
        other => panic!("{other:?}"),
    }
    // A click on a region outside the selection splits only that one.
    let (f, mut m) = song();
    select(&mut m, 31, 5, false);
    let i = index_of(&m, 31, 6);
    assert!(m.split_click(31, i, 2 * BAR + 2 * Q, false));
    assert_eq!(f.edits(), [split(vec![6], 2 * BAR + 2 * Q)]);
}

#[test]
fn option_split_makes_equal_pieces() {
    let (f, mut m) = song();
    let i = index_of(&m, 31, 6);
    assert!(m.split_click(31, i, 2 * BAR + Q + 100, true));
    assert_eq!(
        f.edits(),
        [EditCommand::Region {
            edit: RegionEdit::SplitEvery {
                region: 6,
                every: Q
            },
        }]
    );
    // An audio region: the core's split-every cuts it with the audio
    // split, one piece after another, as one step.
    let (f, mut m) = song();
    let a = index_of(&m, 30, 7);
    assert!(m.split_click(30, a, Q, true));
    assert_eq!(
        f.edits(),
        [EditCommand::Region {
            edit: RegionEdit::SplitEvery {
                region: 7,
                every: Q
            },
        }]
    );
    // The core's refusal is in plain words.
    let (f, mut m) = song();
    f.set_edit_error(Some(VizError::Model {
        message: "invalid: too many pieces: at most 256 per region".into(),
    }));
    m.update_layout(|l| l.snap.enabled = false);
    assert!(!m.split_click(31, i, 2 * BAR + 1, true));
    assert_eq!(m.status(), Some("too many pieces: at most 256 per region"));
}

#[test]
fn a_split_click_on_an_edge_says_nothing_to_split() {
    let (f, mut m) = song();
    let i = index_of(&m, 31, 6);
    // Snapped to the region's start, its end, or a tick of nothing.
    for (tick, option) in [
        (2 * BAR + 100, false),
        (3 * BAR - 100, false),
        (2 * BAR + 100, true),
        (3 * BAR - 100, true),
    ] {
        m.set_status(None);
        assert!(!m.split_click(31, i, tick, option), "{tick} {option}");
        assert_eq!(m.status(), Some("Nothing to split here"), "{tick}");
    }
    assert!(f.edits().is_empty(), "{:?}", f.edits());
    // The core's refusal has no "invalid: " either.
    f.set_edit_error(Some(VizError::Model {
        message: "invalid: Nothing to split here".into(),
    }));
    assert!(!m.split_click(31, i, 2 * BAR + 2 * Q, false));
    assert_eq!(m.status(), Some("Nothing to split here"));
}

#[test]
fn the_cursor_marks_the_cut_with_the_split_tool() {
    let (_, m) = song();
    let v = frame();
    let on = Snap::default();
    let off = Snap {
        enabled: false,
        ..Snap::default()
    };
    let at = |x, y, tool, snap: &Snap| m.arrange_cursor(&v, p(x, y), tool, snap);
    // x 362 is tick 139 008: a quarter and 768 ticks into region 6.
    assert_eq!(
        at(362., 80., Tool::Split, &on),
        ArrangeCursor::SplitAt(2 * BAR + Q)
    );
    assert_eq!(
        at(362., 80., Tool::Split, &off),
        ArrangeCursor::SplitAt(362 * 384)
    );
    // On an edge zone too: the Split tool has no trim.
    assert_eq!(
        at(478., 80., Tool::Split, &off),
        ArrangeCursor::SplitAt(478 * 384)
    );
    // An audio region.
    assert_eq!(
        at(60., 30., Tool::Split, &on),
        ArrangeCursor::SplitAt(2 * Q)
    );
    // No region: no cut.
    assert_eq!(at(250., 80., Tool::Split, &on), ArrangeCursor::Default);
    // The Arrow still trims.
    assert_eq!(
        at(478., 80., Tool::Arrow, &on),
        ArrangeCursor::Trim(Edge::Right)
    );
}
