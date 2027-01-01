//! The detail pane's model: Swift `NavigationTests`, the `editors.*` part
//! of `ControlCommandsTests.editorsAndWindowsGoWhereTheMenuSendsThem`,
//! targets, titles and pruning.

mod support;

use std::sync::Arc;

use core_control::ErrorCode;
use support::{FakeSession, demo_fake, editor_fake};
use vizdaw_app::editor::{DetailEditorKind, DetailState, EditorLayout, EditorTarget};
use vizdaw_app::{DocumentModel, commands};
use vizdaw_ffi::events::{MeterEntryRow, SequenceInfo};
use vizdaw_ffi::selection::TickRange;

const BAR: i64 = 61_440;

fn model(f: &Arc<FakeSession>) -> DocumentModel {
    DocumentModel::new(f.clone()).unwrap()
}

fn block(start: i64, end: i64) -> EditorTarget {
    EditorTarget::Block {
        seq: 3,
        lane: 31,
        start,
        end,
    }
}

#[test]
fn a_block_opens_in_the_last_used_detail_editor() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(block(0, 10), None);
    assert_eq!(
        m.layout().detail,
        Some(DetailState::new(DetailEditorKind::PianoRoll, block(0, 10)))
    );
    m.open_detail(
        EditorTarget::Lane { seq: 3, lane: 31 },
        Some(DetailEditorKind::List),
    );
    m.open_detail(EditorTarget::Lane { seq: 3, lane: 30 }, None);
    assert_eq!(
        m.layout().detail.as_ref().map(|d| d.kind),
        Some(DetailEditorKind::List),
        "the last used editor"
    );
    assert_eq!(m.layout().last_kind, DetailEditorKind::List);
}

#[test]
fn opening_a_detail_shows_the_bottom_pane_on_the_editor() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.update_layout(|l| {
        l.views.arrange.bottom.shown = false;
        l.views.arrange.bottom.view = vizdaw_app::editor::PaneView::Mixer;
    });
    m.open_detail(block(0, 10), Some(DetailEditorKind::List));
    let bottom = m.layout().views.arrange.bottom;
    assert!(bottom.shown);
    assert_eq!(bottom.view, vizdaw_app::editor::PaneView::Editor);
}

#[test]
fn the_list_command_opens_and_close_detail_closes() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    commands::run("editors.list", &[], &mut m).unwrap();
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::List);
    assert_eq!(d.target, EditorTarget::Sequence { seq: 3 });
    assert_eq!(m.detail_kind_name(), "list");
    assert!(commands::enabled("editors.close_detail", &m));
    commands::run("editors.close_detail", &[], &mut m).unwrap();
    assert!(m.layout().detail.is_none());
    assert_eq!(m.detail_kind_name(), "none");
    assert!(!commands::enabled("editors.close_detail", &m));
    let e = commands::run("editors.close_detail", &[], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "No detail editor is open.");
    let e = commands::perform_from_menu("editors.close_detail", &mut m).unwrap_err();
    assert_eq!(e.message, "No detail editor is open.");
    assert_eq!(m.status(), Some("No detail editor is open."));
    commands::perform_from_menu("editors.list", &mut m).unwrap();
    assert_eq!(m.detail_kind_name(), "list");
}

#[test]
fn the_list_with_nothing_to_show_opens_nothing() {
    let f = Arc::new(FakeSession::new(vec![]));
    let mut m = model(&f);
    assert!(commands::enabled("editors.list", &m));
    let ran = commands::run("editors.list", &[], &mut m).unwrap();
    assert_eq!(ran.status, None);
    assert!(m.layout().detail.is_none());
}

#[test]
fn the_list_reopens_the_open_detail_on_its_target() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(block(0, 10), None);
    // The selection points elsewhere now: the open detail's target wins.
    m.select_track(30, false);
    m.show_detail(DetailEditorKind::List);
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::List);
    assert_eq!(d.target, block(0, 10));
}

/// Owner, 2026-12-03: ⌘2 with no track selected shows the whole shown
/// sequence, even over a track's open detail (Swift kept the open
/// detail's target).
#[test]
fn the_list_with_no_track_selected_shows_the_whole_sequence() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    let track = EditorTarget::Lane { seq: 3, lane: 31 };
    m.open_detail(track, Some(DetailEditorKind::PianoRoll));
    assert!(m.selection().lanes.is_empty(), "no track selected");
    m.show_detail(DetailEditorKind::List);
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::List);
    assert_eq!(d.target, EditorTarget::Sequence { seq: 3 });
    m.open_detail(track, Some(DetailEditorKind::PianoRoll));
    commands::run("editors.list", &[], &mut m).unwrap();
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::List);
    assert_eq!(d.target, EditorTarget::Sequence { seq: 3 });
}

/// A block the user opened (a double-click) stays when the editor
/// changes, with no track selected too: only a track's detail gives way
/// to the whole sequence.
#[test]
fn the_list_keeps_a_block_you_opened() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(block(0, BAR), Some(DetailEditorKind::PianoRoll));
    assert!(m.selection().lanes.is_empty(), "no track selected");
    m.show_detail(DetailEditorKind::List);
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::List);
    assert_eq!(d.target, block(0, BAR));
    m.open_detail(block(0, BAR), Some(DetailEditorKind::PianoRoll));
    commands::run("editors.list", &[], &mut m).unwrap();
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::List);
    assert_eq!(d.target, block(0, BAR));
}

#[test]
fn the_other_editors_keep_the_open_target() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    let track = EditorTarget::Lane { seq: 3, lane: 31 };
    m.open_detail(track, Some(DetailEditorKind::List));
    assert!(m.selection().lanes.is_empty(), "no track selected");
    m.show_detail(DetailEditorKind::PianoRoll);
    let d = m.layout().detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::PianoRoll);
    assert_eq!(d.target, track);
    m.show_detail(DetailEditorKind::StripChart);
    assert_eq!(m.layout().detail.as_ref().map(|d| d.target), Some(track));
}

#[test]
fn the_detail_target_follows_the_selection() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    assert_eq!(m.detail_target(), Some(EditorTarget::Sequence { seq: 3 }));
    m.select_track(31, false);
    assert_eq!(
        m.detail_target(),
        Some(EditorTarget::Lane { seq: 3, lane: 31 })
    );
    m.set_time_range(TickRange { start: 0, end: 10 });
    assert_eq!(m.detail_target(), Some(block(0, 10)));
    m.select_track(30, true);
    assert_eq!(
        m.detail_target(),
        Some(EditorTarget::Sequence { seq: 3 }),
        "two tracks: the sequence"
    );
}

#[test]
fn the_detail_closes_when_its_track_is_deleted() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(
        EditorTarget::Lane { seq: 3, lane: 31 },
        Some(DetailEditorKind::List),
    );
    m.select_track(30, false);
    commands::run("track.delete", &[], &mut m).unwrap();
    assert!(m.layout().detail.is_some(), "another track went");
    m.select_track(31, false);
    commands::run("track.delete", &[], &mut m).unwrap();
    assert!(m.layout().detail.is_none());
    assert_eq!(m.detail_kind_name(), "none");
}

#[test]
fn a_sequence_detail_stays_while_its_sequence_does() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(
        EditorTarget::Sequence { seq: 3 },
        Some(DetailEditorKind::List),
    );
    m.select_track(31, false);
    commands::run("track.delete", &[], &mut m).unwrap();
    assert!(m.layout().detail.is_some());
    let mut next = f.snap();
    next.version += 1;
    next.sequences.retain(|s| s.id != 3);
    f.set_idle(Some(next));
    assert!(m.idle());
    assert!(m.layout().detail.is_none(), "its sequence went");
}

#[test]
fn the_title_names_the_sequence_track_and_bars() {
    let f = Arc::new(editor_fake());
    f.set_info(
        3,
        SequenceInfo {
            id: 3,
            name: "Song".into(),
            comment: String::new(),
            keyboard_slot: None,
            start_offset: 0,
            length_ticks: 0,
            tempo: vec![],
            meter: vec![MeterEntryRow {
                tick: 0,
                num: 4,
                den: 4,
                sharps: 0,
                minor: false,
            }],
            markers: vec![],
            loop_range: None,
            generated: false,
        },
    );
    let mut m = model(&f);
    assert_eq!(m.detail_title(), "");
    m.open_detail(EditorTarget::Sequence { seq: 3 }, None);
    assert_eq!(m.detail_title(), "Song");
    m.open_detail(EditorTarget::Lane { seq: 3, lane: 31 }, None);
    assert_eq!(m.detail_title(), "Song \u{203a} Chords");
    m.open_detail(block(0, BAR), None);
    assert_eq!(m.detail_title(), "Song \u{203a} Chords, bar 1");
    m.open_detail(block(0, 2 * BAR), None);
    assert_eq!(m.detail_title(), "Song \u{203a} Chords, bars 1\u{2013}2");
    m.open_detail(block(BAR, BAR), None);
    assert_eq!(m.detail_title(), "Song \u{203a} Chords, bar 2");
    // A track of a sequence not shown is read from the session.
    m.open_detail(EditorTarget::Lane { seq: 1, lane: 10 }, None);
    assert_eq!(m.detail_title(), "Beat \u{203a} Kick");
    m.open_detail(EditorTarget::Lane { seq: 1, lane: 99 }, None);
    assert_eq!(m.detail_title(), "Beat \u{203a} Track");
}

#[test]
fn the_detail_reads_and_writes_the_swift_shapes() {
    let l = EditorLayout::decode(Some(
        r#"{"detail":{"kind":"pianoRoll","target":{"sequence":{"_0":3}}},"lastKind":"stripChart"}"#,
    ));
    let d = l.detail.clone().unwrap();
    assert_eq!(d.kind, DetailEditorKind::PianoRoll);
    assert_eq!(d.target, EditorTarget::Sequence { seq: 3 });
    assert_eq!(l.last_kind, DetailEditorKind::StripChart);
    let v: serde_json::Value =
        serde_json::to_value(DetailState::new(DetailEditorKind::DrumGrid, block(0, 10))).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"kind": "drumGrid",
            "target": {"block": {"seq": 3, "lane": 31, "start": 0, "end": 10}}})
    );
    let names: Vec<_> = DetailEditorKind::ALL.iter().map(|k| k.name()).collect();
    assert_eq!(
        names,
        [
            "piano_roll",
            "list",
            "strip_chart",
            "drum_grid",
            "step_editor"
        ]
    );
    let titles: Vec<_> = DetailEditorKind::ALL.iter().map(|k| k.title()).collect();
    assert_eq!(
        titles,
        [
            "Piano Roll",
            "List",
            "Strip Chart",
            "Drum Grid",
            "Step Editor"
        ]
    );
    // A list filter is kept with its Swift keys.
    let l = EditorLayout::decode(Some(
        r#"{"detail":{"kind":"list","target":{"lane":{"seq":3,"lane":31}},"listFilter":{"hiddenKinds":["cc"],"shownDests":[2]}}}"#,
    ));
    let filter = l.detail.unwrap().list_filter.unwrap();
    assert!(
        filter
            .hidden_kinds
            .contains(&vizdaw_app::list::ListKind::Cc)
    );
    assert_eq!(
        filter
            .shown_dests
            .map(|d| d.into_iter().collect::<Vec<_>>()),
        Some(vec![2])
    );
}

#[test]
fn another_target_drops_the_piano_roll_lanes_but_keeps_the_rest() {
    let f = Arc::new(editor_fake());
    f.set_layout(Some(
        r#"{"detail":{"kind":"pianoRoll","target":{"lane":{"seq":3,"lane":31}},"lanes":[30],"stripRows":[1]}}"#,
    ));
    let mut m = model(&f);
    m.select_track(31, false);
    m.show_detail(DetailEditorKind::List);
    let v = serde_json::to_value(m.layout().detail.clone().unwrap()).unwrap();
    assert_eq!(v["lanes"], serde_json::json!([30]), "same target: kept");
    m.open_detail(block(0, 10), None);
    let v = serde_json::to_value(m.layout().detail.clone().unwrap()).unwrap();
    assert!(v.get("lanes").is_none());
    assert_eq!(v["stripRows"], serde_json::json!([1]));
}

/// A hostile `ui.json` block target at the ends of the tick range opens
/// without overflowing (debug builds panic on overflow).
#[test]
fn a_block_target_at_the_tick_limits_does_not_overflow() {
    for (start, end) in [(i64::MAX, i64::MIN), (0, i64::MIN), (i64::MAX, i64::MAX)] {
        let f = Arc::new(editor_fake());
        f.set_layout(Some(&format!(
            r#"{{"detail":{{"kind":"list","target":{{"block":{{"seq":3,"lane":31,"start":{start},"end":{end}}}}}}}}}"#
        )));
        let mut m = model(&f);
        assert_eq!(
            m.layout().detail.as_ref().map(|d| d.target),
            Some(vizdaw_app::editor::EditorTarget::Block {
                seq: 3,
                lane: 31,
                start,
                end
            }),
            "the hostile target was read"
        );
        let _ = m.detail_title();
        let _ = m.list_rows();
        m.list_insert(None);
    }
}

/// Every editor kind is one this app has (the Drum Grid since slice
/// 10d); the Step Editor beside a pattern.
#[test]
fn every_editor_is_available() {
    assert!(
        DetailEditorKind::ALL
            .into_iter()
            .all(|k| k.is_available(true))
    );
}

/// A song saved with a Strip Chart as the last used editor: a
/// double-click opens it.
#[test]
fn a_saved_strip_chart_last_editor_opens_the_chart() {
    let f = Arc::new(editor_fake());
    f.set_layout(Some(r#"{"lastKind":"stripChart"}"#));
    let mut m = model(&f);
    m.open_detail(block(0, 10), None);
    assert_eq!(m.detail_kind_name(), "strip_chart");
}

/// A song saved with the Drum Grid as the last used editor: a
/// double-click opens it, and the saved last-used editor stays.
#[test]
fn a_saved_drum_grid_last_editor_opens_the_drum_grid() {
    let (json, kind) = ("drumGrid", DetailEditorKind::DrumGrid);
    let f = Arc::new(editor_fake());
    f.set_layout(Some(&format!(r#"{{"lastKind":"{json}"}}"#)));
    let mut m = model(&f);
    assert_eq!(m.layout().last_kind, kind);
    m.open_detail(block(0, 10), None);
    assert_eq!(m.detail_kind_name(), "drum_grid");
    assert_eq!(m.layout().last_kind, kind, "the saved one stays");
    let v: serde_json::Value = serde_json::from_str(&m.layout().encoded()).unwrap();
    assert_eq!(v["lastKind"], json);
}

/// `editors.strip_chart` (⌘3) shows the Strip Chart; Open Strip Chart in
/// Window is an editor command too.
#[test]
fn editors_strip_chart_shows_the_chart() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    assert!(commands::EDITOR_COMMANDS.contains(&"editors.strip_chart"));
    assert!(commands::EDITOR_COMMANDS.contains(&"editors.strip_chart_window"));
    commands::run("editors.strip_chart", &[], &mut m).unwrap();
    assert_eq!(m.detail_kind_name(), "strip_chart");
}

// MARK: A region in the editors (slice midi-regions Task 14)

mod regions {
    use std::sync::Arc;

    use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorLayout, EditorTarget};
    use vizdaw_app::{DocSession, DocumentModel};
    use vizdaw_ffi::edit::{EditCommand, EventEdit, RegionEdit};
    use vizdaw_ffi::events::{EventKindRow, EventRow};
    use vizdaw_ffi::selection::TickRange;
    use vizdaw_ffi::tracks::TrackKindRow;

    use super::BAR;

    /// A real session: an empty song with one MIDI track and a region on
    /// it over bar 2 holding one note. (session, model, seq, lane, region)
    fn real() -> (Arc<vizdaw_ffi::Session>, DocumentModel, u64, u64, u64) {
        let session = vizdaw_ffi::Session::new_empty().unwrap();
        let seq = session.snapshot().unwrap().sequences[0].id;
        session.new_track(seq, TrackKindRow::Midi, None).unwrap();
        let mut m = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
        let lane = m
            .lane_rows(seq)
            .iter()
            .find(|r| r.kind == TrackKindRow::Midi)
            .unwrap()
            .id;
        let region = insert_region(&mut m, seq, lane, BAR, BAR);
        (session, m, seq, lane, region)
    }

    /// Inserts a region `[tick, tick + length)` with a note at its start;
    /// its id.
    pub(super) fn insert_region(
        m: &mut DocumentModel,
        seq: u64,
        lane: u64,
        tick: i64,
        length: i64,
    ) -> u64 {
        let note = EventRow {
            pitch: 60,
            velocity: 0x8000,
            duration: 960,
            ..EventRow::blank(0, tick, EventKindRow::Note)
        };
        let ok = m.edit(EditCommand::Region {
            edit: RegionEdit::Insert {
                seq,
                lane,
                tick,
                length,
                name: Some("Verse".into()),
                events: vec![note],
            },
        });
        assert!(ok, "{:?}", m.status());
        m.blocks(lane)
            .iter()
            .find(|b| b.start == tick)
            .and_then(|b| b.region)
            .unwrap()
    }

    fn region_block(m: &DocumentModel, lane: u64, region: u64) -> vizdaw_ffi::blocks::BlockRow {
        m.blocks(lane)
            .iter()
            .find(|b| b.region == Some(region))
            .cloned()
            .unwrap()
    }

    #[test]
    fn double_clicking_a_region_opens_the_editor_scoped_to_it() {
        let (_s, mut m, seq, lane, region) = real();
        let b = region_block(&m, lane, region);
        m.open_block_detail(lane, &b);
        let d = m.layout().detail.clone().unwrap();
        let t = EditorTarget::Region { seq, lane, region };
        assert_eq!(d.target, t);
        assert_eq!(d.kind, DetailEditorKind::PianoRoll);
        assert_eq!((t.seq(), t.lane()), (seq, Some(lane)));
        assert_eq!(m.target_range(&t), Some((BAR, 2 * BAR)));
        assert_eq!(
            m.roll_focus_range(),
            Some(TickRange {
                start: BAR,
                end: 2 * BAR
            })
        );
        assert!(
            m.detail_title().ends_with(", bar 2"),
            "{}",
            m.detail_title()
        );
        // The other editors take the same scope.
        m.open_block_detail_with(lane, &b, Some(DetailEditorKind::List));
        assert_eq!(m.layout().detail.as_ref().unwrap().target, t);
        assert!(
            m.list_rows()
                .iter()
                .all(|r| (BAR..2 * BAR).contains(&r.tick()))
        );
        assert!(!m.list_rows().is_empty());
        // A block or lane target's range is as before.
        let block = EditorTarget::Block {
            seq,
            lane,
            start: 5,
            end: 9,
        };
        assert_eq!(m.target_range(&block), Some((5, 9)));
        assert_eq!(m.target_range(&EditorTarget::Lane { seq, lane }), None);
        assert_eq!(m.target_range(&EditorTarget::Sequence { seq }), None);
    }

    #[test]
    fn the_scope_follows_a_trim() {
        let (_s, mut m, seq, lane, region) = real();
        let b = region_block(&m, lane, region);
        m.open_block_detail(lane, &b);
        assert!(m.edit(EditCommand::Region {
            edit: RegionEdit::Trim {
                region,
                start: BAR,
                length: 2 * BAR,
            },
        }));
        let t = EditorTarget::Region { seq, lane, region };
        assert_eq!(m.layout().detail.as_ref().unwrap().target, t, "kept");
        assert_eq!(m.target_range(&t), Some((BAR, 3 * BAR)));
        assert_eq!(
            m.roll_focus_range(),
            Some(TickRange {
                start: BAR,
                end: 3 * BAR
            })
        );
        assert!(
            m.detail_title().ends_with(", bars 2\u{2013}3"),
            "{}",
            m.detail_title()
        );
    }

    #[test]
    fn a_deleted_region_falls_back_to_its_track() {
        let (_s, mut m, seq, lane, region) = real();
        let b = region_block(&m, lane, region);
        m.open_block_detail(lane, &b);
        let window = m.tear_off(DetailEditorKind::List).unwrap();
        let t = EditorTarget::Region { seq, lane, region };
        assert_eq!(m.detail_in(DetailSlot::Window(window)).unwrap().target, t);
        // Undo takes the region away.
        m.undo();
        assert!(m.blocks(lane).is_empty());
        let track = EditorTarget::Lane { seq, lane };
        assert_eq!(m.layout().detail.as_ref().unwrap().target, track);
        assert_eq!(
            m.detail_in(DetailSlot::Window(window)).unwrap().target,
            track
        );
        // Every reader of the scope copes.
        assert_eq!(m.target_range(&t), None);
        assert_eq!(m.roll_focus_range(), None);
        assert!(!m.detail_title().contains("bar"), "{}", m.detail_title());
        let _ = m.list_rows_in(DetailSlot::Window(window));
        assert!(!m.roll_select_all_in(DetailSlot::Pane));
    }

    #[test]
    fn a_saved_ui_json_with_a_region_target_reopens() {
        // The new shape round-trips, beside the older ones.
        let t = EditorTarget::Region {
            seq: 3,
            lane: 31,
            region: 7,
        };
        let v = serde_json::to_value(t).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"region": {"seq": 3, "lane": 31, "region": 7}})
        );
        assert_eq!(serde_json::from_value::<EditorTarget>(v).unwrap(), t);
        for (json, old) in [
            (
                r#"{"block":{"seq":3,"lane":31,"start":0,"end":10}}"#,
                EditorTarget::Block {
                    seq: 3,
                    lane: 31,
                    start: 0,
                    end: 10,
                },
            ),
            (
                r#"{"lane":{"seq":3,"lane":31}}"#,
                EditorTarget::Lane { seq: 3, lane: 31 },
            ),
            (
                r#"{"sequence":{"_0":3}}"#,
                EditorTarget::Sequence { seq: 3 },
            ),
        ] {
            let l = EditorLayout::decode(Some(&format!(
                r#"{{"detail":{{"kind":"list","target":{json}}}}}"#
            )));
            assert_eq!(l.detail.unwrap().target, old, "{json}");
        }
        // A song saved with a region open reopens on it.
        let (s, mut m, seq, lane, region) = real();
        let b = region_block(&m, lane, region);
        m.open_block_detail(lane, &b);
        let json = m.layout().encoded();
        let mine = EditorTarget::Region { seq, lane, region };
        s.set_ui_layout(json.clone()).unwrap();
        let again = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
        assert_eq!(again.layout().detail.as_ref().unwrap().target, mine);
        // One whose region is gone opens on its track.
        assert!(m.edit(EditCommand::Event {
            edit: EventEdit::Delete {
                events: vec![region],
            },
        }));
        s.set_ui_layout(json).unwrap();
        let gone = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
        assert_eq!(
            gone.layout().detail.as_ref().unwrap().target,
            EditorTarget::Lane { seq, lane }
        );
    }
}

// MARK: A region target survives a failed read (Task 14 fix round 1)

mod region_reads {
    use std::sync::Arc;

    use vizdaw_app::editor::{DetailSlot, EditorTarget};
    use vizdaw_app::{DocSession, DocumentModel};
    use vizdaw_ffi::VizError;
    use vizdaw_ffi::events::{EventKindRow, EventRow};
    use vizdaw_ffi::selection::TickRange;

    use super::{BAR, FakeSession, editor_fake};

    const REGION: u64 = 900;
    const TARGET: EditorTarget = EditorTarget::Region {
        seq: 3,
        lane: 31,
        region: REGION,
    };

    /// Track 31 holds region 900 over bar 2 with a note in it and one
    /// note outside it.
    fn fake() -> Arc<FakeSession> {
        let f = Arc::new(editor_fake());
        let region = EventRow {
            duration: BAR,
            ..EventRow::blank(REGION, BAR, EventKindRow::MidiRegion)
        };
        let note = |id: u64, tick: i64, owner: Option<u64>| EventRow {
            pitch: 60,
            velocity: 0x8000,
            duration: 960,
            region: owner,
            ..EventRow::blank(id, tick, EventKindRow::Note)
        };
        f.set_events(
            3,
            31,
            vec![note(901, 0, None), region, note(902, BAR, Some(REGION))],
        );
        f
    }

    fn busy() -> VizError {
        VizError::Busy {
            message: "busy".into(),
        }
    }

    fn other() -> VizError {
        VizError::Engine {
            message: "the read failed".into(),
        }
    }

    fn saved() -> String {
        format!(
            r#"{{"detail":{{"kind":"pianoRoll","target":{}}}}}"#,
            serde_json::to_string(&TARGET).unwrap()
        )
    }

    fn detail_target(m: &DocumentModel) -> Option<EditorTarget> {
        m.layout().detail.as_ref().map(|d| d.target)
    }

    /// A new snapshot version, with the next event reads failing as `e`.
    fn next_version_failing(f: &FakeSession, m: &mut DocumentModel, e: VizError) {
        for _ in 0..8 {
            f.fail_next("lane_events", e.clone());
        }
        let mut s = DocSession::snapshot(f).unwrap();
        s.version += 1;
        m.apply(s);
    }

    #[test]
    fn a_busy_read_keeps_an_open_region() {
        let f = fake();
        let mut m = DocumentModel::new(f.clone()).unwrap();
        m.open_detail(TARGET, None);
        assert_eq!(m.target_range(&TARGET), Some((BAR, 2 * BAR)));
        next_version_failing(&f, &mut m, busy());
        assert_eq!(detail_target(&m), Some(TARGET));
        // The last known window stands meanwhile; ⌘A stays inside it.
        assert_eq!(m.target_range(&TARGET), Some((BAR, 2 * BAR)));
        assert!(m.roll_select_all_in(DetailSlot::Pane));
        assert_eq!(m.selection().events, vec![902]);
        assert!(!f.layout().unwrap_or_default().contains("\"lane\":{"));
    }

    #[test]
    fn another_failed_read_keeps_an_open_region() {
        let f = fake();
        let mut m = DocumentModel::new(f.clone()).unwrap();
        m.open_detail(TARGET, None);
        assert_eq!(m.target_range(&TARGET), Some((BAR, 2 * BAR)));
        next_version_failing(&f, &mut m, other());
        assert_eq!(detail_target(&m), Some(TARGET));
        assert_eq!(m.target_range(&TARGET), Some((BAR, 2 * BAR)));
        assert_eq!(
            m.roll_focus_range(),
            Some(TickRange {
                start: BAR,
                end: 2 * BAR
            })
        );
        // The roll reads no notes from a failed read: ⌘A never reaches
        // outside the window.
        m.roll_select_all_in(DetailSlot::Pane);
        assert!(!m.selection().events.contains(&901));
    }

    #[test]
    fn a_failed_read_on_open_keeps_a_saved_region() {
        for e in [busy(), other()] {
            let f = fake();
            f.set_layout(Some(&saved()));
            for _ in 0..8 {
                f.fail_next("lane_events", e.clone());
            }
            let mut m = DocumentModel::new(f.clone()).unwrap();
            assert_eq!(detail_target(&m), Some(TARGET), "{e:?}");
            // With no window known yet, ⌘A selects nothing rather than
            // the whole track.
            if m.target_range(&TARGET).is_none() {
                assert!(!m.roll_select_all_in(DetailSlot::Pane), "{e:?}");
                assert!(m.selection().events.is_empty(), "{e:?}");
            }
            // A good read at the next version finds it again (the queued
            // failures left are drained first).
            while DocSession::lane_events(f.as_ref(), 3, 31).is_err() {}
            let mut s = DocSession::snapshot(f.as_ref()).unwrap();
            s.version += 1;
            m.apply(s);
            assert_eq!(detail_target(&m), Some(TARGET), "{e:?}");
            assert_eq!(m.target_range(&TARGET), Some((BAR, 2 * BAR)), "{e:?}");
        }
    }

    #[test]
    fn a_good_read_without_the_region_still_falls_back() {
        let f = fake();
        let mut m = DocumentModel::new(f.clone()).unwrap();
        m.open_detail(TARGET, None);
        f.set_events(3, 31, vec![]);
        let mut s = DocSession::snapshot(f.as_ref()).unwrap();
        s.version += 1;
        m.apply(s);
        assert_eq!(
            detail_target(&m),
            Some(EditorTarget::Lane { seq: 3, lane: 31 })
        );
    }
}
