//! Thin Automation from the menus, on a real session: the selected points,
//! else the automation on show; one undo step; the status says what went.

use vizdaw_app::commands::{enabled, perform_from_menu};
use vizdaw_app::{DocId, DocSession, DocumentModel, DocumentStore};
use vizdaw_ffi::Session;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow, EventKindRow, EventRow, SegmentShapeRow,
};
use vizdaw_ffi::selection::SelectionRow;

const Q: i64 = 15_360;
const MEDIUM: &str = "automation.thin_medium";

fn store() -> DocumentStore {
    type Made = Result<std::sync::Arc<dyn DocSession>, vizdaw_ffi::VizError>;
    fn session(s: Result<std::sync::Arc<Session>, vizdaw_ffi::VizError>) -> Made {
        s.map(|s| s as std::sync::Arc<dyn DocSession>)
    }
    DocumentStore::new(
        Box::new(|| session(Session::new_empty())),
        Box::new(|| session(Session::new_demo())),
        Box::new(|_| unreachable!()),
    )
}

/// The demo song with a track whose open lane has five points in a row and
/// a peak: beats 0 to 6.
fn song() -> (DocumentStore, DocId, u64, u64) {
    let mut store = store();
    let id = store.new_demo().unwrap();
    let d = store.document_mut(id).unwrap();
    let seq = d.snapshot().sequences[0].id;
    d.select(Some(seq));
    let lane = d.lane_rows(seq)[0].id;
    select(d, seq, lane, vec![]);
    d.toggle_arrange_lanes(seq, lane);
    let target = d.arrange_lanes(seq, lane)[0];
    let old = points(d, seq, lane)
        .iter()
        .map(|e| e.id)
        .collect::<Vec<_>>();
    if !old.is_empty() {
        assert!(d.edit(EditCommand::Event {
            edit: EventEdit::Delete { events: old }
        }));
    }
    let events = [0.1, 0.2, 0.3, 0.4, 0.9, 0.5, 0.1]
        .iter()
        .enumerate()
        .map(|(i, v)| point(i as i64 * Q, target, *v))
        .collect();
    assert!(
        d.edit(EditCommand::Event {
            edit: EventEdit::Insert { seq, lane, events }
        }),
        "{:?}",
        d.status()
    );
    (store, id, seq, lane)
}

fn point(tick: i64, target: AutomationTargetRow, value: f64) -> EventRow {
    EventRow {
        automation: Some(AutomationRow {
            target,
            value,
            shape: SegmentShapeRow::Straight,
        }),
        ..EventRow::blank(0, tick, EventKindRow::Automation)
    }
}

fn points(d: &DocumentModel, seq: u64, lane: u64) -> Vec<EventRow> {
    d.lane_events(seq, lane)
        .iter()
        .filter(|e| e.kind == EventKindRow::Automation)
        .cloned()
        .collect()
}

fn beats(d: &DocumentModel, seq: u64, lane: u64) -> Vec<i64> {
    points(d, seq, lane).iter().map(|e| e.tick / Q).collect()
}

fn select(d: &mut DocumentModel, seq: u64, lane: u64, events: Vec<u64>) {
    d.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq, lane }],
        events,
    });
}

#[test]
fn the_selected_tracks_open_lanes_are_thinned_in_one_step() {
    let (mut store, id, seq, lane) = song();
    let d = store.document_mut(id).unwrap();
    select(d, seq, lane, vec![]);
    assert!(enabled(MEDIUM, d));
    perform_from_menu("automation.thin_low", d).unwrap();
    let left = beats(d, seq, lane);
    assert!(
        left.len() < 7 && left.contains(&4),
        "the peak stays: {left:?}"
    );
    assert_eq!(
        d.status(),
        Some(format!("Removed {} of 7 automation points.", 7 - left.len()).as_str())
    );
    d.undo();
    assert_eq!(beats(d, seq, lane), [0, 1, 2, 3, 4, 5, 6]);
}

#[test]
fn only_selected_points_go() {
    let (mut store, id, seq, lane) = song();
    let d = store.document_mut(id).unwrap();
    let all: Vec<u64> = points(d, seq, lane).iter().map(|e| e.id).collect();
    select(d, seq, lane, vec![all[1]]);
    perform_from_menu(MEDIUM, d).unwrap();
    assert_eq!(beats(d, seq, lane), [0, 2, 3, 4, 5, 6]);
}

#[test]
fn with_no_automation_on_show_it_says_what_to_do() {
    let (mut store, id, seq, lane) = song();
    let d = store.document_mut(id).unwrap();
    select(d, seq, lane, vec![]);
    d.toggle_arrange_lanes(seq, lane);
    let e = perform_from_menu(MEDIUM, d).unwrap_err();
    assert_eq!(e.message, vizdaw_app::thin::NOTHING_SHOWN);
    assert_eq!(beats(d, seq, lane).len(), 7);
}
