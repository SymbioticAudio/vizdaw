//! Swift `ListEditTests`: typed cell text to commands, inserts and deletes.

mod support;

use std::sync::Arc;

use support::four_four;
use vizdaw_app::list::{
    Bend14, ListChange, ListColumn, ListContext, ListDelete, ListEdit, ListFilter, ListInput,
    ListInsert, ListKind, ListLane, ListRow, ListSource, ListText, Value7, Velocity7, build_rows,
};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef, SequenceEdit};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow, EventKindRow, EventRow, MarkerRow, MeterEntryRow,
    NoteAttributeRow, PerNoteKindRow, PerNotePoint, TempoPointRow, TextKindRow,
};

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const LANE_A: LaneRef = LaneRef { seq: 3, lane: 31 };

fn ev(id: u64, tick: i64, kind: EventKindRow) -> EventRow {
    EventRow::blank(id, tick, kind)
}

fn context() -> ListContext {
    let mut info = four_four(3);
    info.tempo.push(TempoPointRow {
        tick: 16 * Q,
        bpm: 90.,
        shape: vizdaw_ffi::events::SegmentShapeRow::Straight,
    });
    info.markers = vec![MarkerRow {
        tick: Q,
        name: "Verse".into(),
    }];
    let mut c = ListContext::new(3);
    c.meter = info.meter.clone();
    c.info = Some(info);
    c.dest_names = [(5, "Piano".into()), (6, "Bass Synth".into())].into();
    c.seq_names = [(2, "Groove".into())].into();
    c
}

fn note_row_at(tick: i64) -> ListRow {
    ListRow::event_row(
        LANE_A,
        EventRow {
            pitch: 60,
            velocity: Velocity7::up(64),
            duration: Q,
            ..ev(1, tick, EventKindRow::Note)
        },
    )
}

fn event_row(e: EventRow) -> ListRow {
    ListRow::event_row(LANE_A, e)
}

fn commit_in(text: &str, col: ListColumn, r: &ListRow, c: &ListContext) -> ListChange {
    ListEdit::commit(text, col, r, c).unwrap()
}

fn commit(text: &str, col: ListColumn, r: &ListRow) -> ListChange {
    commit_in(text, col, r, &context())
}

fn message_in(text: &str, col: ListColumn, r: &ListRow, c: &ListContext) -> Option<String> {
    ListEdit::commit(text, col, r, c).err().map(|e| e.0)
}

fn message(text: &str, col: ListColumn, r: &ListRow) -> Option<String> {
    message_in(text, col, r, &context())
}

fn replaced(r: &ListRow, change: impl FnOnce(&mut EventRow)) -> ListChange {
    let mut n = r.event().unwrap().clone();
    change(&mut n);
    let tick = n.tick;
    ListChange::Edit(
        EditCommand::Event {
            edit: EventEdit::Replace {
                event: n.id,
                row: n,
            },
        },
        tick,
    )
}

fn moved(delta: i64, tick: i64) -> ListChange {
    ListChange::Edit(
        EditCommand::Event {
            edit: EventEdit::Move {
                events: vec![1],
                delta,
                to_lane: None,
            },
        },
        tick,
    )
}

fn seq_edit(edit: SequenceEdit, tick: i64) -> ListChange {
    ListChange::Edit(EditCommand::Sequence { edit }, tick)
}

#[test]
fn typing_a_bar_number_moves_to_its_downbeat() {
    let r = note_row_at(Q + 100);
    assert_eq!(
        commit("5", ListColumn::Position, &r),
        moved(4 * BAR - (Q + 100), 4 * BAR)
    );
    // q + 100 is 1.2.6; ".3" changes the beat only: 1.3.6 = 2q + 96.
    assert_eq!(
        commit(".3", ListColumn::Position, &r),
        moved(Q - 4, 2 * Q + 96)
    );
    assert_eq!(
        commit("1.2.6", ListColumn::Position, &r),
        ListChange::Unchanged
    );
}

#[test]
fn committing_shown_text_sends_no_edit() {
    let r = note_row_at(Q + 100);
    let c = context();
    // The position shows 1.2.6 (the 4 ticks off the unit grid are not
    // shown); typing it back must not move.
    for col in [
        ListColumn::Position,
        ListColumn::End,
        ListColumn::Duration,
        ListColumn::Data1,
        ListColumn::Data2,
        ListColumn::Release,
        ListColumn::Kind,
    ] {
        let shown = ListText::cell(&r, col, &c);
        assert_eq!(
            commit_in(&shown, col, &r, &c),
            ListChange::Unchanged,
            "{col:?}"
        );
    }
}

#[test]
fn equal_positions_written_differently_change_nothing() {
    let r = note_row_at(Q + 100);
    for text in [".2", "1.2.06", "1..6", "1.2.6"] {
        assert_eq!(
            commit(text, ListColumn::Position, &r),
            ListChange::Unchanged,
            "{text}"
        );
    }
    assert_eq!(commit("1.3.06", ListColumn::End, &r), ListChange::Unchanged);
    assert_eq!(
        commit("1.00", ListColumn::Duration, &r),
        ListChange::Unchanged
    );
}

#[test]
fn text_keeps_its_spaces() {
    let row = event_row(EventRow {
        text: Some("a".into()),
        text_kind: Some(TextKindRow::Text),
        ..ev(5, 0, EventKindRow::Text)
    });
    assert_eq!(
        commit(" b ", ListColumn::Data2, &row),
        replaced(&row, |n| n.text = Some(" b ".into()))
    );
    assert_eq!(commit("a", ListColumn::Data2, &row), ListChange::Unchanged);
    let info = context().info.unwrap();
    let marker = ListRow::new(ListSource::Marker {
        index: 0,
        marker: info.markers[0].clone(),
    });
    let mut markers = info.markers.clone();
    markers[0].name = " Chorus ".into();
    assert_eq!(
        commit(" Chorus ", ListColumn::Data2, &marker),
        seq_edit(SequenceEdit::SetMarkers { seq: 3, markers }, Q)
    );
}

#[test]
fn note_cells_replace_the_event() {
    let r = note_row_at(0);
    assert_eq!(
        commit("D4", ListColumn::Data1, &r),
        replaced(&r, |n| n.pitch = 62)
    );
    assert_eq!(
        commit("100", ListColumn::Data2, &r),
        replaced(&r, |n| n.velocity = Velocity7::up(100))
    );
    assert_eq!(
        commit("64", ListColumn::Data2, &r),
        ListChange::Unchanged,
        "the shown value keeps its 16 bits"
    );
    assert_eq!(
        commit("2.0", ListColumn::Duration, &r),
        replaced(&r, |n| n.duration = 2 * Q)
    );
    assert_eq!(
        commit("1.3", ListColumn::End, &r),
        replaced(&r, |n| n.duration = 2 * Q)
    );
    assert_eq!(
        commit("90", ListColumn::Release, &r),
        replaced(&r, |n| n.release_velocity = Velocity7::up(90))
    );
    assert_eq!(
        commit("M", ListColumn::Mute, &r),
        ListChange::Edit(
            EditCommand::Event {
                edit: EventEdit::SetMute {
                    events: vec![1],
                    mute: true
                }
            },
            0
        )
    );
    assert_eq!(
        commit("bass synth", ListColumn::Dest, &r),
        ListChange::Edit(
            EditCommand::Event {
                edit: EventEdit::SetDest {
                    events: vec![1],
                    dest: Some(6)
                }
            },
            0
        )
    );
    assert_eq!(
        commit("", ListColumn::Dest, &r),
        ListChange::Unchanged,
        "already the lane's"
    );
}

#[test]
fn other_kinds_edit_their_fields() {
    let cc = event_row(ev(2, 0, EventKindRow::Cc));
    assert_eq!(
        commit("11", ListColumn::Data1, &cc),
        replaced(&cc, |n| n.value2 = 11)
    );
    assert_eq!(
        commit("127", ListColumn::Data2, &cc),
        replaced(&cc, |n| n.value = i64::from(Value7::up(127)))
    );
    let pb = event_row(ev(3, 0, EventKindRow::PitchBend));
    assert_eq!(
        commit("-8192", ListColumn::Data2, &pb),
        ListChange::Unchanged,
        "0 is the lowest bend"
    );
    assert_eq!(
        commit("0", ListColumn::Data2, &pb),
        replaced(&pb, |n| n.value = i64::from(Bend14::up(0)))
    );
    let program = event_row(EventRow {
        value2: -1,
        ..ev(4, 0, EventKindRow::Program)
    });
    assert_eq!(
        commit("1:2", ListColumn::Data2, &program),
        replaced(&program, |n| n.value2 = 130)
    );
    let text = event_row(EventRow {
        text: Some("a".into()),
        text_kind: Some(TextKindRow::Text),
        ..ev(5, 0, EventKindRow::Text)
    });
    assert_eq!(
        commit("Cue", ListColumn::Data1, &text),
        replaced(&text, |n| n.text_kind = Some(TextKindRow::Cue))
    );
    assert_eq!(
        commit("b", ListColumn::Data2, &text),
        replaced(&text, |n| n.text = Some("b".into()))
    );
    let reference = event_row(EventRow {
        ref_loops: 1,
        ..ev(6, 0, EventKindRow::Reference)
    });
    assert_eq!(
        commit("\u{d7}3 +2", ListColumn::Data2, &reference),
        replaced(&reference, |n| {
            n.ref_loops = 3;
            n.ref_transpose = 2;
        })
    );
    assert_eq!(
        commit("fill", ListColumn::Data2, &reference),
        replaced(&reference, |n| n.ref_loops = 0)
    );
    let region = event_row(ev(7, 0, EventKindRow::AudioRegion));
    assert_eq!(
        commit("-6 dB", ListColumn::Data2, &region),
        replaced(&region, |n| n.gain_db = -6.)
    );
}

#[test]
fn bad_text_is_refused_with_a_message() {
    let r = note_row_at(0);
    assert!(
        message("abc", ListColumn::Position, &r)
            .unwrap()
            .contains("not a position")
    );
    assert_eq!(
        message("abc", ListColumn::Position, &r).as_deref(),
        Some("\"abc\" is not a position: type a bar, bar.beat or bar.beat.unit.")
    );
    assert_eq!(
        message("300", ListColumn::Data2, &r).as_deref(),
        Some("Velocity must be 0 to 127.")
    );
    assert!(
        message("H9", ListColumn::Data1, &r)
            .unwrap()
            .contains("not a pitch")
    );
    assert_eq!(
        message("0.4.0", ListColumn::End, &r).as_deref(),
        Some("The end is before the start.")
    );
    assert_eq!(
        message("Organ", ListColumn::Dest, &r).as_deref(),
        Some("No destination is named \"Organ\".")
    );
    assert_eq!(
        message("maybe", ListColumn::Mute, &r).as_deref(),
        Some("Type M to mute, or clear the cell.")
    );
    let c = context();
    let tempo = ListRow::new(ListSource::Tempo {
        index: 1,
        point: c.info.as_ref().unwrap().tempo[1],
    });
    for t in ["0", "3"] {
        assert_eq!(
            message(t, ListColumn::Data1, &tempo).as_deref(),
            Some("Tempo must be 5 to 999 BPM.")
        );
    }
    let region = event_row(ev(7, 0, EventKindRow::AudioRegion));
    assert_eq!(
        message("+30 dB", ListColumn::Data2, &region).as_deref(),
        Some("Gain must be -144 to 24 dB.")
    );
}

#[test]
fn map_rows_replace_their_whole_map() {
    let info = context().info.unwrap();
    let tempo = ListRow::new(ListSource::Tempo {
        index: 1,
        point: info.tempo[1],
    });
    let mut t = info.tempo.clone();
    t[1].bpm = 100.;
    assert_eq!(
        commit("100", ListColumn::Data1, &tempo),
        seq_edit(SequenceEdit::SetTempo { seq: 3, tempo: t }, 16 * Q)
    );
    let meter = ListRow::new(ListSource::Meter {
        index: 0,
        entry: info.meter[0],
    });
    let mut m = info.meter.clone();
    m[0].num = 6;
    m[0].den = 8;
    assert_eq!(
        commit("6/8", ListColumn::Data1, &meter),
        seq_edit(SequenceEdit::SetMeter { seq: 3, meter: m }, 0)
    );
    let mut m = info.meter.clone();
    m[0].sharps = 3;
    m[0].minor = true;
    assert_eq!(
        commit("F# minor", ListColumn::Data2, &meter),
        seq_edit(SequenceEdit::SetMeter { seq: 3, meter: m }, 0)
    );
    let marker = ListRow::new(ListSource::Marker {
        index: 0,
        marker: info.markers[0].clone(),
    });
    assert_eq!(
        commit("3", ListColumn::Position, &marker),
        seq_edit(
            SequenceEdit::SetMarkers {
                seq: 3,
                markers: vec![MarkerRow {
                    tick: 2 * BAR,
                    name: "Verse".into()
                }]
            },
            2 * BAR
        )
    );
    let first = ListRow::new(ListSource::Tempo {
        index: 0,
        point: info.tempo[0],
    });
    assert_eq!(
        commit("2", ListColumn::Position, &first),
        ListChange::Unchanged,
        "the first tempo stays at 0"
    );
}

#[test]
fn map_edits_the_core_would_reject_are_refused() {
    let mut c = context();
    let info = c.info.clone().unwrap();
    let tempo = ListRow::new(ListSource::Tempo {
        index: 1,
        point: info.tempo[1],
    });
    assert_eq!(
        message_in("1", ListColumn::Position, &tempo, &c).as_deref(),
        Some("A tempo change is already at that position.")
    );
    let mut info2 = info.clone();
    info2.tempo.push(TempoPointRow {
        tick: 8 * Q,
        bpm: 100.,
        shape: vizdaw_ffi::events::SegmentShapeRow::Hold,
    });
    c.info = Some(info2);
    assert_eq!(
        message_in("3", ListColumn::Position, &tempo, &c).as_deref(),
        Some("A tempo change is already at that position.")
    );
    // Meters: 4/4 at 0, 3/4 at bar 3 (tick 8q).
    let mut info3 = info.clone();
    info3.meter.push(MeterEntryRow {
        tick: 2 * BAR,
        num: 3,
        den: 4,
        sharps: 0,
        minor: false,
    });
    c.meter = info3.meter.clone();
    c.info = Some(info3.clone());
    let second = ListRow::new(ListSource::Meter {
        index: 1,
        entry: info3.meter[1],
    });
    assert_eq!(
        message_in("1", ListColumn::Position, &second, &c).as_deref(),
        Some("A meter change is already at that position.")
    );
    assert_eq!(message_in("2", ListColumn::Position, &second, &c), None);
    assert_eq!(
        message_in("2.2", ListColumn::Position, &second, &c).as_deref(),
        Some("Meter changes must start on a barline.")
    );
    // 4/4 -> 3/4 first: bars shrink, tick 2*bar is no longer a barline.
    let first = ListRow::new(ListSource::Meter {
        index: 0,
        entry: info3.meter[0],
    });
    assert_eq!(
        message_in("3/4", ListColumn::Data1, &first, &c).as_deref(),
        Some("That meter would move a later meter change off its barline.")
    );
}

#[test]
fn typed_smpte_rounds_to_a_display_unit() {
    let mut c = context();
    c.fps = 25;
    // 1.48 s at 120 BPM is 45 465.6 ticks; a unit is 16 ticks: 45 472.
    c.tick_at_seconds = Arc::new(|s| Some((s * 30_720.).round() as i64));
    let r = note_row_at(0);
    assert_eq!(
        commit_in("00:00:01:12", ListColumn::Smpte, &r, &c),
        moved(45_472, 45_472)
    );
    assert_eq!(
        message_in("1:99", ListColumn::Smpte, &r, &c).as_deref(),
        Some("\"1:99\" is not an SMPTE time (hh:mm:ss:ff).")
    );
}

#[test]
fn insert_defaults_and_delete_commands() {
    let c = context();
    let info = c.info.clone().unwrap();
    let Some(EditCommand::Event {
        edit: EventEdit::Insert { events: rows, .. },
    }) = ListInsert::command(ListKind::Note, Q, Some(LANE_A), 3, Some(&info))
    else {
        panic!("no insert");
    };
    assert!(
        rows.len() == 1
            && rows[0].pitch == 60
            && rows[0].velocity == Velocity7::up(100)
            && rows[0].duration == Q
    );
    assert_eq!(
        ListInsert::command(ListKind::Reference, 0, Some(LANE_A), 3, Some(&info)),
        None
    );
    assert_eq!(
        ListInsert::command(ListKind::Note, 0, None, 3, Some(&info)),
        None
    );
    let Some(EditCommand::Sequence {
        edit: SequenceEdit::SetMeter { meter, .. },
    }) = ListInsert::command(ListKind::Meter, Q, None, 3, Some(&info))
    else {
        panic!("no meter");
    };
    assert_eq!(
        meter.iter().map(|m| m.tick).collect::<Vec<_>>(),
        [0, BAR],
        "the next barline"
    );
    let Some(EditCommand::Sequence {
        edit: SequenceEdit::SetMarkers { markers, .. },
    }) = ListInsert::command(ListKind::Marker, 0, None, 3, Some(&info))
    else {
        panic!("no marker");
    };
    assert_eq!(
        markers.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["Marker 2", "Verse"]
    );
    let doomed = [
        note_row_at(0),
        ListRow::new(ListSource::Tempo {
            index: 0,
            point: info.tempo[0],
        }),
        ListRow::new(ListSource::Tempo {
            index: 1,
            point: info.tempo[1],
        }),
        ListRow::new(ListSource::Marker {
            index: 0,
            marker: info.markers[0].clone(),
        }),
    ];
    assert_eq!(
        ListDelete::commands(&doomed, 3, Some(&info)),
        [
            EditCommand::Event {
                edit: EventEdit::Delete { events: vec![1] }
            },
            EditCommand::Sequence {
                edit: SequenceEdit::SetTempo {
                    seq: 3,
                    tempo: vec![info.tempo[0]]
                }
            },
            EditCommand::Sequence {
                edit: SequenceEdit::SetMarkers {
                    seq: 3,
                    markers: vec![]
                }
            },
        ]
    );
}

#[test]
fn hostile_text_never_traps() {
    use vizdaw_app::list::ValueResolution;
    let c = context();
    let r = note_row_at(0);
    let tempo = ListRow::new(ListSource::Tempo {
        index: 1,
        point: c.info.as_ref().unwrap().tempo[1],
    });
    for text in [
        "5..",
        "99999999999999999999",
        "1000000.999.959",
        "-1000000",
        "C99999999999",
        "\u{d7}",
        "::::",
        "-",
        "nan",
        "inf",
        "1e400",
        "9223372036854775807",
        "-0",
        "+5",
    ] {
        for mode in ValueResolution::ALL {
            let mut c = c.clone();
            c.values = mode;
            for col in ListColumn::ALL {
                let _ = ListEdit::commit(text, col, &r, &c);
                let _ = ListEdit::commit(text, col, &tempo, &c);
            }
        }
    }
}

// Swift `AutomationRowsTests`.

fn automation_event(id: u64, target: AutomationTargetRow, value: f64) -> EventRow {
    EventRow {
        automation: Some(AutomationRow {
            target,
            value,
            shape: vizdaw_ffi::events::SegmentShapeRow::Straight,
        }),
        value: (value * f64::from(u32::MAX)).round() as i64,
        ..ev(id, 0, EventKindRow::Automation)
    }
}

#[test]
fn automation_rows_show_their_target_and_percent() {
    let e = automation_event(
        4,
        AutomationTargetRow::SendLevel { strip: 3, send: 1 },
        0.25,
    );
    let row = event_row(e);
    let c = context();
    assert_eq!(row.kind(), ListKind::Automation);
    assert_eq!(ListText::cell(&row, ListColumn::Kind, &c), "Automation");
    assert_eq!(
        ListText::cell(&row, ListColumn::Data1, &c),
        "Send 2 · Strip 3"
    );
    assert_eq!(ListText::cell(&row, ListColumn::Data2, &c), "25.0%");
    assert!(ListText::editable(&row, ListColumn::Data2));
    assert!(!ListText::editable(&row, ListColumn::Data1));
    assert_eq!(
        ListText::summary(&row, &c),
        "Automation, bar 1 beat 1, Send 2 · Strip 3, 25.0%"
    );
    assert!(!ListKind::Automation.is_midi());
    assert_eq!(
        ListKind::from(EventKindRow::Automation),
        ListKind::Automation
    );
    assert_eq!(
        ListKind::Automation.event_kind(),
        Some(EventKindRow::Automation)
    );
}

#[test]
fn typing_a_percent_replaces_the_value() {
    let e = automation_event(4, AutomationTargetRow::StripFader { strip: 1 }, 0.25);
    let row = event_row(e);
    assert_eq!(
        commit("50", ListColumn::Data2, &row),
        replaced(&row, |n| {
            n.automation = Some(AutomationRow {
                target: AutomationTargetRow::StripFader { strip: 1 },
                value: 0.5,
                shape: vizdaw_ffi::events::SegmentShapeRow::Straight,
            });
            n.value = (0.5 * f64::from(u32::MAX)).round() as i64;
        })
    );
    assert_eq!(
        commit("50 %", ListColumn::Data2, &row),
        commit("50", ListColumn::Data2, &row)
    );
    assert_eq!(commit("25", ListColumn::Data2, &row), ListChange::Unchanged);
    assert_eq!(
        message("150", ListColumn::Data2, &row).as_deref(),
        Some("Type a value from 0 to 100 %.")
    );
    assert!(message("nan", ListColumn::Data2, &row).is_some());
    assert!(message("-1", ListColumn::Data2, &row).is_some());
    let bare = event_row(ev(5, 0, EventKindRow::Automation));
    assert_eq!(
        commit("50", ListColumn::Data2, &bare),
        ListChange::Unchanged
    );
}

#[test]
fn typing_a_percent_keeps_the_curve_shape() {
    use vizdaw_ffi::events::SegmentShapeRow;
    let mut e = automation_event(4, AutomationTargetRow::StripFader { strip: 1 }, 0.25);
    let a = e.automation.as_mut().unwrap();
    a.shape = SegmentShapeRow::EaseOut { bend: 750 };
    let row = event_row(e);
    let n = replaced_row(commit("50", ListColumn::Data2, &row));
    assert_eq!(
        n.automation.map(|a| a.shape),
        Some(SegmentShapeRow::EaseOut { bend: 750 })
    );
}

fn replaced_row(ch: ListChange) -> EventRow {
    match ch {
        ListChange::Edit(
            EditCommand::Event {
                edit: EventEdit::Replace { row, .. },
            },
            _,
        ) => row,
        other => panic!("not a replace: {other:?}"),
    }
}

#[test]
fn full_resolution_typing_writes_exact_values() {
    use vizdaw_app::list::ValueResolution;
    let mut c = context();
    c.values = ValueResolution::Full;
    let note = note_row_at(0);
    let r = replaced_row(commit_in("40000", ListColumn::Data2, &note, &c));
    assert_eq!(r.velocity, 40000);
    let cc = event_row(EventRow {
        value2: 7,
        ..ev(2, 0, EventKindRow::Cc)
    });
    let r = replaced_row(commit_in("4294967295", ListColumn::Data2, &cc, &c));
    assert_eq!(r.value, 4_294_967_295);
    let bend = event_row(ev(3, 0, EventKindRow::PitchBend));
    let r = replaced_row(commit_in("-1", ListColumn::Data2, &bend, &c));
    assert_eq!(r.value, 0x7FFF_FFFF);
    assert_eq!(
        message_in("65536", ListColumn::Data2, &note, &c).as_deref(),
        Some("Velocity must be 0 to 65535.")
    );
    assert_eq!(
        message_in("4294967296", ListColumn::Data2, &cc, &c).as_deref(),
        Some("The value must be 0 to 4294967295.")
    );
}

#[test]
fn untouched_values_keep_every_bit() {
    use vizdaw_app::list::ValueResolution;
    use vizdaw_ffi::events::{PerNoteKindRow, PerNotePoint};
    let original = EventRow {
        pitch: 60,
        velocity: 0x8123,
        release_velocity: 0x4567,
        duration: Q,
        per_note: vec![PerNotePoint {
            kind: PerNoteKindRow::Registered { index: 1 },
            offset: 10,
            value: 0xDEAD_BEEF,
        }],
        ..ev(1, 0, EventKindRow::Note)
    };
    let row = event_row(original.clone());
    for mode in ValueResolution::ALL {
        let mut c = context();
        c.values = mode;
        for col in [ListColumn::Data2, ListColumn::Release] {
            let shown = ListText::cell(&row, col, &c);
            assert_eq!(commit_in(&shown, col, &row, &c), ListChange::Unchanged);
        }
        let r = replaced_row(commit_in("D4", ListColumn::Data1, &row, &c));
        assert_eq!(r.pitch, 62);
        assert_eq!(r.velocity, original.velocity);
        assert_eq!(r.release_velocity, original.release_velocity);
        assert_eq!(r.per_note, original.per_note);
    }
    let c = context();
    let r = replaced_row(commit_in("65", ListColumn::Data2, &row, &c));
    assert_eq!(r.velocity, Velocity7::up(65));
    assert_eq!(r.release_velocity, 0x4567);
    assert_eq!(r.per_note, original.per_note);
}

fn pn(kind: PerNoteKindRow, offset: i64, value: u32) -> PerNotePoint {
    PerNotePoint {
        kind,
        offset,
        value,
    }
}

const REG74: PerNoteKindRow = PerNoteKindRow::Registered { index: 74 };
const BEND: PerNoteKindRow = PerNoteKindRow::PitchBend;

/// Note 1 at bar 2, two beats long: a bend at 0, Registered 74 and
/// Assignable 3 at half a beat.
fn per_note_note() -> EventRow {
    EventRow {
        pitch: 60,
        velocity: 0x8123,
        release_velocity: 0x4567,
        duration: 2 * Q,
        attribute: Some(NoteAttributeRow {
            kind: 3,
            data: 0x1234,
        }),
        per_note: vec![
            pn(BEND, 0, 0x8000_0000 + 77),
            pn(REG74, Q / 2, 0x1234_5678),
            pn(PerNoteKindRow::Assignable { index: 3 }, Q / 2, 7),
        ],
        ..ev(1, BAR, EventKindRow::Note)
    }
}

fn point_row(note: &EventRow, index: usize) -> ListRow {
    ListRow::new(ListSource::PerNote {
        lane: LANE_A,
        note: Arc::new(note.clone()),
        index,
    })
}

/// The note a change replaces (it must be one `Replace` of note 1), and
/// the change's tick.
fn replaced_note(ch: ListChange) -> (EventRow, i64) {
    match ch {
        ListChange::Edit(
            EditCommand::Event {
                edit: EventEdit::Replace { event: 1, row },
            },
            tick,
        ) => (row, tick),
        other => panic!("not one replace of note 1: {other:?}"),
    }
}

fn find(points: &[PerNotePoint], kind: PerNoteKindRow) -> Vec<PerNotePoint> {
    points.iter().filter(|p| p.kind == kind).copied().collect()
}

#[test]
fn per_note_cells_replace_their_note() {
    use vizdaw_app::list::ValueResolution;
    let note = per_note_note();
    let bend = point_row(&note, 0);
    let reg = point_row(&note, 1);
    // A Position one beat later moves only that point's offset.
    let (n, tick) = replaced_note(commit("2.2", ListColumn::Position, &bend));
    assert_eq!(tick, BAR + Q);
    assert_eq!(find(&n.per_note, BEND), [pn(BEND, Q, 0x8000_0000 + 77)]);
    assert_eq!(n.per_note.len(), 3);
    assert_eq!(find(&n.per_note, REG74), [note.per_note[1]]);
    let offsets: Vec<i64> = n.per_note.iter().map(|p| p.offset).collect();
    assert!(offsets.is_sorted(), "{offsets:?}");

    // Data 2 at both resolutions.
    let (n, tick) = replaced_note(commit("110", ListColumn::Data2, &reg));
    assert_eq!(tick, BAR + Q / 2);
    assert_eq!(
        find(&n.per_note, REG74),
        [pn(REG74, Q / 2, Value7::up(110))]
    );
    let mut full = context();
    full.values = ValueResolution::Full;
    let (n, _) = replaced_note(commit_in("123456789", ListColumn::Data2, &reg, &full));
    assert_eq!(find(&n.per_note, REG74), [pn(REG74, Q / 2, 123_456_789)]);
    let (n, _) = replaced_note(commit_in("-5", ListColumn::Data2, &bend, &full));
    assert_eq!(find(&n.per_note, BEND), [pn(BEND, 0, 0x8000_0000 - 5)]);
    assert_eq!(
        message_in("4294967296", ListColumn::Data2, &reg, &full).as_deref(),
        Some("The value must be 0 to 4294967295.")
    );

    // Data 1: a number keeps the family, or names it.
    let data1 = |text: &str, r: &ListRow| -> Vec<PerNotePoint> {
        let (n, _) = replaced_note(commit(text, ListColumn::Data1, r));
        n.per_note
    };
    let reg75 = PerNoteKindRow::Registered { index: 75 };
    assert_eq!(
        find(&data1("75", &reg), reg75),
        [pn(reg75, Q / 2, 0x1234_5678)]
    );
    let a4 = PerNoteKindRow::Assignable { index: 4 };
    for text in ["a 4", "assignable 4", "A 4"] {
        assert_eq!(find(&data1(text, &reg), a4), [pn(a4, Q / 2, 0x1234_5678)]);
    }
    for text in ["bend", "pitch bend", "Bend"] {
        let points = data1(text, &reg);
        assert_eq!(find(&points, REG74), []);
        assert_eq!(
            find(&points, BEND),
            [pn(BEND, 0, 0x8000_0000 + 77), pn(BEND, Q / 2, 0x1234_5678)],
            "the value is kept"
        );
    }
    for text in ["74", "r 74", "registered 74"] {
        let points = data1(text, &bend);
        assert_eq!(find(&points, BEND), []);
        assert_eq!(
            find(&points, REG74),
            [pn(REG74, 0, 0x8000_0000 + 77), note.per_note[1]]
        );
    }
    for text in ["256", "r 256", "a 300", "-1"] {
        assert_eq!(
            message(text, ListColumn::Data1, &reg).as_deref(),
            Some("The controller number must be 0 to 255."),
            "{text}"
        );
    }
    for text in ["x", "", "r", "a x", "bend 3", "r 7 4"] {
        assert_eq!(
            message(text, ListColumn::Data1, &reg).as_deref(),
            Some("Type a number 0 to 255, r 74, a 3 or bend."),
            "{text:?}"
        );
    }
    // Shown text, and the columns a point does not have, change nothing.
    let c = context();
    for col in ListColumn::ALL {
        for r in [&bend, &reg] {
            let shown = ListText::cell(r, col, &c);
            assert_eq!(commit(&shown, col, r), ListChange::Unchanged, "{col:?}");
        }
    }
    for col in [ListColumn::Release, ListColumn::Mute, ListColumn::Duration] {
        assert_eq!(commit("1", col, &reg), ListChange::Unchanged, "{col:?}");
    }
}

#[test]
fn editing_one_point_leaves_the_rest_bit_exact() {
    use vizdaw_app::list::ValueResolution;
    let note = per_note_note();
    for mode in ValueResolution::ALL {
        let mut c = context();
        c.values = mode;
        for (index, col, text) in [
            (1, ListColumn::Data2, "100"),
            (0, ListColumn::Data2, "12"),
            (1, ListColumn::Position, "2.2"),
            (1, ListColumn::Data1, "75"),
        ] {
            let (n, _) = replaced_note(commit_in(text, col, &point_row(&note, index), &c));
            let bare = |e: &EventRow| EventRow {
                per_note: vec![],
                ..e.clone()
            };
            assert_eq!(bare(&n), bare(&note), "{mode:?} {col:?}");
            assert_eq!(n.velocity, 0x8123);
            assert_eq!(n.release_velocity, 0x4567);
            assert_eq!(n.attribute, note.attribute);
            assert_eq!(n.per_note.len(), 3);
            for (i, p) in note.per_note.iter().enumerate() {
                if i != index {
                    assert!(n.per_note.contains(p), "{mode:?} {col:?}: {p:?} kept");
                }
            }
        }
    }
}

#[test]
fn moves_clamp_into_the_note() {
    use vizdaw_app::list::ValueResolution;
    let note = per_note_note();
    let reg = point_row(&note, 1);
    let moved_to = |text: &str, r: &ListRow| -> (i64, i64) {
        let (n, tick) = replaced_note(commit(text, ListColumn::Position, r));
        (find(&n.per_note, REG74)[0].offset, tick)
    };
    assert_eq!(moved_to("1", &reg), (0, BAR), "before the note: its start");
    assert_eq!(
        moved_to("5", &reg),
        (2 * Q - 1, BAR + 2 * Q - 1),
        "past its end: its last tick"
    );
    assert_eq!(moved_to("2.2", &reg), (Q, BAR + Q));
    assert_eq!(moved_to("2.3", &reg), (2 * Q - 1, BAR + 2 * Q - 1));

    // A note with no length: every move lands on 0.
    let empty = EventRow {
        duration: 0,
        per_note: vec![pn(BEND, 0, 1), pn(REG74, 5, 2)],
        ..per_note_note()
    };
    let r = point_row(&empty, 1);
    for text in ["1", "2.1", "2.2", "5"] {
        assert_eq!(moved_to(text, &r), (0, BAR), "{text}");
    }
    assert_eq!(
        commit("5", ListColumn::Position, &point_row(&empty, 0)),
        ListChange::Unchanged,
        "already at 0"
    );

    // A shortened note: a point at duration + 10 shows, and a move keeps
    // it inside.
    let short = EventRow {
        per_note: vec![pn(BEND, 0, 1), pn(REG74, 2 * Q + 10, 2)],
        ..per_note_note()
    };
    let r = point_row(&short, 1);
    assert_eq!(r.tick(), BAR + 2 * Q + 10);
    assert_eq!(moved_to("2.2", &r), (Q, BAR + Q));
    assert_eq!(moved_to("5", &r), (2 * Q - 1, BAR + 2 * Q - 1));

    // Both show without a panic, every cell and the summary.
    let input = ListInput {
        lanes: vec![ListLane {
            key: LANE_A,
            dest: Some(5),
            events: vec![empty, EventRow { id: 2, ..short }].into(),
        }],
        range: None,
        info: None,
    };
    let rows = build_rows(&input, &ListFilter::default());
    assert_eq!(
        rows.iter().map(ListRow::id).collect::<Vec<_>>(),
        ["e1", "p1.0", "p1.1", "e2", "p2.0", "p2.1"]
    );
    for mode in ValueResolution::ALL {
        let mut c = context();
        c.values = mode;
        for r in &rows {
            for col in ListColumn::ALL {
                let _ = ListText::cell(r, col, &c);
                let _ = ListText::editable(r, col);
            }
            let _ = ListText::summary(r, &c);
        }
    }
}

#[test]
fn a_point_landing_on_another_replaces_it() {
    // A move onto another Registered 74.
    let note = EventRow {
        per_note: vec![pn(REG74, 0, 1), pn(BEND, 0, 2), pn(REG74, Q, 3)],
        ..per_note_note()
    };
    let (n, tick) = replaced_note(commit("2.1", ListColumn::Position, &point_row(&note, 2)));
    assert_eq!(tick, BAR);
    assert_eq!(find(&n.per_note, REG74), [pn(REG74, 0, 3)], "the moved one");
    assert_eq!(find(&n.per_note, BEND), [pn(BEND, 0, 2)]);
    assert_eq!(n.per_note.len(), 2);
    // And the other way round: the earlier point moved onto the later.
    let (n, _) = replaced_note(commit("2.2", ListColumn::Position, &point_row(&note, 0)));
    assert_eq!(find(&n.per_note, REG74), [pn(REG74, Q, 1)]);

    // A controller changed to match one at the same offset.
    let reg75 = PerNoteKindRow::Registered { index: 75 };
    let note = EventRow {
        per_note: vec![pn(REG74, Q / 2, 1), pn(reg75, Q / 2, 9)],
        ..per_note_note()
    };
    let (n, tick) = replaced_note(commit("74", ListColumn::Data1, &point_row(&note, 1)));
    assert_eq!(tick, BAR + Q / 2);
    assert_eq!(n.per_note, [pn(REG74, Q / 2, 9)]);
    let (n, _) = replaced_note(commit("75", ListColumn::Data1, &point_row(&note, 0)));
    assert_eq!(n.per_note, [pn(reg75, Q / 2, 1)]);
}

#[test]
fn deleting_a_note_with_its_points_sends_only_the_delete() {
    let one = per_note_note();
    let two = EventRow {
        id: 2,
        tick: 4 * BAR,
        per_note: vec![pn(BEND, 0, 5), pn(REG74, 10, 6)],
        ..per_note_note()
    };
    let input = ListInput {
        lanes: vec![ListLane {
            key: LANE_A,
            dest: Some(5),
            events: vec![one.clone(), two.clone()].into(),
        }],
        range: None,
        info: None,
    };
    let rows = build_rows(&input, &ListFilter::default());
    let pick = |ids: &[&str]| -> Vec<ListRow> {
        rows.iter()
            .filter(|r| ids.contains(&r.id()))
            .cloned()
            .collect()
    };
    let without = |e: &EventRow, gone: &[usize]| EditCommand::Event {
        edit: EventEdit::Replace {
            event: e.id,
            row: EventRow {
                per_note: e
                    .per_note
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !gone.contains(i))
                    .map(|(_, p)| *p)
                    .collect(),
                ..e.clone()
            },
        },
    };
    let delete = |events: Vec<u64>| EditCommand::Event {
        edit: EventEdit::Delete { events },
    };
    // Points of notes 1 and 2: a Replace each.
    assert_eq!(
        ListDelete::commands(&pick(&["p1.0", "p1.2", "p2.1"]), 3, None),
        [without(&one, &[0, 2]), without(&two, &[1])]
    );
    // Note 1 with its own points: only its delete.
    assert_eq!(
        ListDelete::commands(&pick(&["e1", "p1.0", "p1.1", "p1.2"]), 3, None),
        [delete(vec![1])]
    );
    // A mix: the delete, and a Replace of note 2 only.
    assert_eq!(
        ListDelete::commands(&pick(&["p1.1", "e1", "p2.0"]), 3, None),
        [delete(vec![1]), without(&two, &[0])]
    );
}

#[test]
fn an_edit_keeps_duplicates_it_does_not_land_on() {
    // An imported note holding two Registered 74 values at one offset.
    let note = EventRow {
        per_note: vec![pn(REG74, 0, 1), pn(REG74, 0, 2), pn(BEND, Q, 3)],
        ..per_note_note()
    };
    for (col, text) in [
        (ListColumn::Data2, "100"),
        (ListColumn::Position, "2.3"),
        (ListColumn::Data1, "a 5"),
    ] {
        let (n, _) = replaced_note(commit(text, col, &point_row(&note, 2)));
        assert_eq!(n.per_note.len(), 3, "{col:?}");
        assert_eq!(
            find(&n.per_note, REG74),
            [pn(REG74, 0, 1), pn(REG74, 0, 2)],
            "{col:?}: both duplicates kept, bit-exact"
        );
    }
    // A point of another kind moved onto their offset drops neither.
    let (n, _) = replaced_note(commit("2.1", ListColumn::Position, &point_row(&note, 2)));
    assert_eq!(
        n.per_note,
        [pn(REG74, 0, 1), pn(REG74, 0, 2), pn(BEND, 0, 3)]
    );
}

#[test]
fn inserting_a_per_note_bend() {
    use vizdaw_app::list::{INSERT_BEND_TAKEN, INSERT_NOTE_EMPTY};
    let bend = pn(BEND, 0, 0x8000_0000);
    let plain = EventRow {
        duration: Q,
        ..ev(1, BAR, EventKindRow::Note)
    };
    let (n, tick) = replaced_note(ListChange::Edit(ListInsert::per_note(&plain).unwrap(), BAR));
    assert_eq!((n.per_note, tick), (vec![bend], BAR));

    let taken = EventRow {
        per_note: vec![bend],
        ..plain.clone()
    };
    assert_eq!(ListInsert::per_note(&taken), Err(INSERT_BEND_TAKEN));

    let empty = EventRow {
        duration: 0,
        ..plain.clone()
    };
    assert_eq!(ListInsert::per_note(&empty), Err(INSERT_NOTE_EMPTY));

    let reg = pn(REG74, 0, 5);
    let with_reg = EventRow {
        per_note: vec![reg],
        ..plain
    };
    let (n, _) = replaced_note(ListChange::Edit(
        ListInsert::per_note(&with_reg).unwrap(),
        BAR,
    ));
    assert_eq!(n.per_note.len(), 2);
    assert!(n.per_note.contains(&reg) && n.per_note.contains(&bend));
}
