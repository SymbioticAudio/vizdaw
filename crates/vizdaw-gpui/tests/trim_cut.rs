//! A trimmed MIDI region in the drawn Piano Roll, on a real session: the
//! note its end cuts is drawn as long as it is heard, the one it hides is
//! drawn faint and says so, and a click there finds nothing.

use std::sync::Arc;

use gpui::{Modifiers, TestAppContext, VisualTestContext, px};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget};
use vizdaw_app::{DocSession, DocumentModel, DocumentStore};
use vizdaw_ffi::Session;
use vizdaw_ffi::edit::{EditCommand, RegionEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_gpui::registry::Element;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;

/// Two bars trimmed to one: C4 on beat 3, four beats long, which the end
/// cuts to two; D4 on beat 2; E4 in bar 2, hidden.
fn trimmed() -> Arc<Session> {
    let s = Session::new_empty().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    s.new_track(seq, TrackKindRow::Midi, None).unwrap();
    let mut d = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
    let lane = midi_lane(&d, seq);
    let note = |tick: i64, pitch: u8, duration: i64| EventRow {
        pitch,
        velocity: 0x8000,
        duration,
        ..EventRow::blank(0, tick, EventKindRow::Note)
    };
    assert!(d.edit(EditCommand::Region {
        edit: RegionEdit::Insert {
            seq,
            lane,
            tick: 0,
            length: 2 * BAR,
            name: None,
            events: vec![note(2 * Q, 60, 4 * Q), note(Q, 62, Q), note(BAR, 64, Q)],
        },
    }));
    let region = d.blocks(lane)[0].region.unwrap();
    assert!(d.edit(EditCommand::Region {
        edit: RegionEdit::Trim {
            region,
            start: 0,
            length: BAR,
        },
    }));
    s
}

fn midi_lane(d: &DocumentModel, seq: u64) -> u64 {
    d.lane_rows(seq)
        .iter()
        .find(|r| r.kind == TrackKindRow::Midi)
        .unwrap()
        .id
}

#[gpui::test]
fn the_roll_draws_what_is_heard_and_hidden_notes_faint(cx: &mut TestAppContext) {
    let store = DocumentStore::new(
        Box::new(|| Ok(trimmed())),
        Box::new(|| Ok(trimmed())),
        Box::new(|_| unreachable!()),
    );
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        (app, vizdaw_gpui::new_demo(cx).expect("a window"))
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let doc = window.read_with(&cx, |v, _| v.doc()).unwrap();
    app.update(&mut cx, |a, cx| {
        a.store.with_document(doc, |d, _| {
            let seq = d.snapshot().sequences[0].id;
            let lane = midi_lane(d, seq);
            d.update_layout(|l| l.views.current_mut().bottom.size = 456.);
            let target = EditorTarget::Lane { seq, lane };
            d.open_detail(target, Some(DetailEditorKind::PianoRoll));
        });
        cx.notify();
    });
    cx.run_until_parked();
    let all: Vec<Element> = window
        .read_with(&cx, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap();
    let note = |pitch: &str| {
        all.iter()
            .find(|e| e.label.starts_with(&format!("Note {pitch},")))
            .unwrap_or_else(|| panic!("no {pitch} in {all:#?}"))
            .clone()
    };
    let (cut, whole, hidden) = (note("C4"), note("D4"), note("E4"));
    // Heard for two beats, twice the whole one's length.
    assert_eq!(cut.bounds.size.width, whole.bounds.size.width * 2.);
    assert!(hidden.label.ends_with(", hidden"), "{}", hidden.label);
    let alpha = |e: &Element, cx: &mut VisualTestContext| {
        cx.update(|w, _| {
            let b = e.bounds.scale(w.scale_factor());
            w.painted_quads()
                .iter()
                .filter(|q| {
                    (q.bounds.center().x.0 - b.center().x.0).abs() < 2.
                        && (q.bounds.center().y.0 - b.center().y.0).abs() < 2.
                        && (q.bounds.size.width.0 - b.size.width.0).abs() < 3.
                })
                .filter_map(|q| q.background.as_solid())
                .map(|c| c.a)
                .fold(0., f32::max)
        })
    };
    let (heard, faint) = (alpha(&whole, &mut cx), alpha(&hidden, &mut cx));
    assert!(faint > 0. && faint < heard * 0.5, "{faint} of {heard}");
    // A click on it clears the selection, as one on the empty grid.
    let selected = |cx: &mut VisualTestContext| {
        app.read_with(cx, |a, _| {
            a.store.document(doc).unwrap().selection().events.len()
        })
    };
    let at = |e: &Element| e.bounds.origin + gpui::point(px(20.), e.bounds.size.height / 2.);
    cx.simulate_click(at(&whole), Modifiers::none());
    assert_eq!(selected(&mut cx), 1);
    cx.simulate_click(at(&hidden), Modifiers::none());
    assert_eq!(selected(&mut cx), 0);
}
