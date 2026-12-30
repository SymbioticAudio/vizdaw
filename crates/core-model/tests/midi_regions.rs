//! MIDI regions, model layer (MIDI regions plan Task 1): the region event,
//! the owner field, and the shared silence-gap grouping.

use core_model::ModelError;
use core_model::automation::AutomationTarget;
use core_model::command::{Command, EventCmd, SequenceCmd, apply};
use core_model::document::Document;
use core_model::event::{Event, EventBody, EventSpec, LoopCount};
use core_model::ids::{EventId, LaneId, SeqId, StripId, TakeId};
use core_model::lane::Take;
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::midi_region::{
    GapGroup, SILENCE_GAP, bar_ceil, bar_floor, gap_groups, has_loose, owned, owner_at,
    region_span, window, wrap_loose,
};
use core_model::rules::check_event_fields;
use core_model::time::{PPQ, Tick};

fn ev(id: u64, tick: i64, body: EventBody) -> Event {
    EventSpec::new(Tick(tick), body).with_id(EventId(id))
}

fn region(id: u64, tick: i64, length: i64) -> Event {
    ev(id, tick, EventBody::midi_region(Tick(length)))
}

fn take_of(events: Vec<Event>) -> Take {
    let mut t = Take::new(TakeId(0), "T");
    for e in events {
        t.events.insert(e.key(), e);
    }
    t
}

#[test]
fn silence_gap_is_four_beats() {
    assert_eq!(SILENCE_GAP, Tick(4 * PPQ));
}

#[test]
fn gap_groups_split_after_four_beats() {
    let g = SILENCE_GAP.0;
    let far = 100 + g - 1 + 10 + g;
    let spans = [
        (Tick(0), Tick(100)),
        (Tick(100 + g - 1), Tick(100 + g - 1 + 10)),
        (Tick(far), Tick(far + 5)),
    ];
    let groups = gap_groups(&spans, SILENCE_GAP);
    assert_eq!(
        groups,
        vec![
            GapGroup {
                start: Tick(0),
                end: Tick(100 + g - 1 + 10),
                last: Tick(100 + g - 1),
                members: vec![0, 1],
            },
            GapGroup {
                start: Tick(far),
                end: Tick(far + 5),
                last: Tick(far),
                members: vec![2],
            },
        ]
    );
    // A span starting exactly SILENCE_GAP after the end starts a new group.
    let spans = [(Tick(0), Tick(100)), (Tick(100 + g), Tick(100 + g))];
    assert_eq!(gap_groups(&spans, SILENCE_GAP).len(), 2);
    // A zero gap still joins touching spans (the gap is at least 1).
    let spans = [(Tick(0), Tick(100)), (Tick(100), Tick(110))];
    assert_eq!(gap_groups(&spans, Tick(0)).len(), 1);
    let spans = [(Tick(0), Tick(100)), (Tick(101), Tick(110))];
    assert_eq!(gap_groups(&spans, Tick(0)).len(), 2);
    assert_eq!(gap_groups(&[], SILENCE_GAP), vec![]);
}

#[test]
fn region_span_reaches_one_past_a_trailing_point() {
    let g = GapGroup {
        start: Tick(0),
        end: Tick(3840),
        last: Tick(7680),
        members: vec![0, 1],
    };
    assert_eq!(region_span(&g), (Tick(0), Tick(7681)));
    let g = GapGroup {
        start: Tick(-100),
        end: Tick(500),
        last: Tick(10),
        members: vec![0, 1],
    };
    assert_eq!(region_span(&g), (Tick(-100), Tick(600)));
}

#[test]
fn owner_at_prefers_the_latest_start() {
    let take = take_of(vec![
        region(1, 0, 4 * PPQ),
        region(2, 2 * PPQ, 4 * PPQ),
        ev(3, PPQ, EventBody::note(60, 100, Tick(10))),
    ]);
    assert_eq!(owner_at(&take, Tick(3 * PPQ)), Some(EventId(2)));
    assert_eq!(owner_at(&take, Tick(PPQ)), Some(EventId(1)));
    assert_eq!(owner_at(&take, Tick(6 * PPQ)), None);
    assert_eq!(owner_at(&take, Tick(-1)), None);
    // Same start: the higher id wins.
    let take = take_of(vec![region(5, 0, PPQ), region(4, 0, 2 * PPQ)]);
    assert_eq!(owner_at(&take, Tick(10)), Some(EventId(5)));
    assert_eq!(
        window(&region(7, 10, 20)),
        Some((Tick(10), Tick(30))),
        "window is [start, start + length)"
    );
    assert_eq!(window(&ev(8, 0, EventBody::note(60, 1, Tick(5)))), None);
}

#[test]
fn owned_lists_a_regions_events_in_take_order() {
    let mut a = ev(3, 20, EventBody::note(60, 100, Tick(10)));
    a.region = Some(EventId(1));
    let mut b = ev(4, 10, EventBody::note(61, 100, Tick(10)));
    b.region = Some(EventId(1));
    let mut c = ev(5, 15, EventBody::note(62, 100, Tick(10)));
    c.region = Some(EventId(2));
    let take = take_of(vec![region(1, 0, 100), region(2, 0, 100), a, b, c]);
    assert_eq!(owned(&take, EventId(1)), vec![EventId(4), EventId(3)]);
    assert_eq!(owned(&take, EventId(2)), vec![EventId(5)]);
    assert_eq!(owned(&take, EventId(9)), vec![]);
}

#[test]
fn bar_floor_and_ceil_follow_the_meter() {
    let four = MeterMap::default();
    assert_eq!(bar_ceil(&four, Tick(1)), Tick(4 * PPQ));
    assert_eq!(bar_floor(&four, Tick(4 * PPQ)), Tick(4 * PPQ));
    assert_eq!(bar_ceil(&four, Tick(4 * PPQ)), Tick(4 * PPQ));
    assert_eq!(bar_floor(&four, Tick(4 * PPQ - 1)), Tick(0));
    let key = KeySig {
        sharps: 0,
        minor: false,
    };
    let meter = MeterMap::new(vec![
        MeterEntry {
            tick: Tick(0),
            meter: Meter { num: 4, den: 4 },
            key,
        },
        MeterEntry {
            tick: Tick(4 * PPQ),
            meter: Meter { num: 3, den: 4 },
            key,
        },
    ])
    .unwrap();
    assert_eq!(bar_ceil(&meter, Tick(4 * PPQ + 1)), Tick(7 * PPQ));
    assert_eq!(bar_floor(&meter, Tick(8 * PPQ)), Tick(7 * PPQ));
    assert_eq!(bar_ceil(&meter, Tick(8 * PPQ)), Tick(10 * PPQ));
}

#[test]
fn wrap_loose_skips_automation_and_owned_events() {
    let g = SILENCE_GAP.0;
    let mut owned_note = ev(2, 5, EventBody::note(64, 100, Tick(10)));
    owned_note.region = Some(EventId(1));
    let auto = ev(
        3,
        50,
        EventBody::automation(AutomationTarget::StripFader(StripId(0)), 0.5),
    );
    let mut events = vec![
        region(1, 0, 100),
        owned_note,
        auto,
        ev(4, 1000, EventBody::note(60, 100, Tick(PPQ))),
        ev(5, 1000 + 2 * PPQ, EventBody::Cc { index: 7, value: 1 }),
        ev(
            6,
            1000 + 2 * PPQ + g,
            EventBody::Text {
                kind: core_model::event::TextKind::Lyric,
                text: "la".into(),
            },
        ),
    ];
    let mut next = 100;
    let mut alloc = || {
        next += 1;
        EventId(next)
    };
    wrap_loose(&mut events, Some("Bass".into()), &mut alloc);
    assert_eq!(events.len(), 8, "two new regions");
    let by_id = |id: u64| events.iter().find(|e| e.id == EventId(id)).unwrap();
    assert_eq!(by_id(2).region, Some(EventId(1)), "owned events keep owner");
    assert_eq!(by_id(3).region, None, "automation is never owned");
    assert_eq!(by_id(1).region, None, "a region is never owned");
    assert_eq!(by_id(4).region, Some(EventId(101)));
    assert_eq!(by_id(5).region, Some(EventId(101)));
    assert_eq!(by_id(6).region, Some(EventId(102)), "text is ownable");
    let r1 = by_id(101);
    assert_eq!(r1.tick, Tick(1000));
    assert_eq!(
        r1.body,
        EventBody::MidiRegion {
            length: Tick(2 * PPQ + 1),
            name: Some("Bass".into()),
            loop_count: LoopCount::Count(1),
            fill_cap: None,
            pattern: None,
        }
    );
    let r2 = by_id(102);
    assert_eq!(r2.tick, Tick(1000 + 2 * PPQ + g));
    assert!(matches!(
        r2.body,
        EventBody::MidiRegion {
            length: Tick(1),
            ..
        }
    ));
    // Nothing loose left: a second pass adds nothing.
    wrap_loose(&mut events, None, &mut alloc);
    assert_eq!(events.len(), 8);
}

#[test]
fn a_region_round_trips_through_json_and_owner_is_omitted_when_none() {
    let r = Event {
        body: EventBody::MidiRegion {
            length: Tick(960),
            name: Some("Verse".into()),
            loop_count: LoopCount::Fill,
            fill_cap: None,
            pattern: None,
        },
        ..region(1, 480, 1)
    };
    let json = serde_json::to_string(&r).unwrap();
    assert!(json.contains("\"type\":\"midi_region\""), "{json}");
    assert!(!json.contains("\"region\""), "{json}");
    assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), r);
    let plain = region(2, 0, 5);
    let json = serde_json::to_string(&plain).unwrap();
    assert!(!json.contains("\"name\""), "{json}");
    assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), plain);

    let mut n = ev(3, 0, EventBody::note(60, 100, Tick(5)));
    n.region = Some(EventId(1));
    let json = serde_json::to_string(&n).unwrap();
    assert!(json.contains("\"region\":1"), "{json}");
    assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), n);
    assert_eq!(n.spec().with_id(EventId(3)).region, None, "spec drops it");
}

#[test]
fn midi_region_is_neither_a_point_nor_midi() {
    let b = EventBody::midi_region(Tick(10));
    assert!(!b.is_point());
    assert!(!b.is_midi());
    assert_eq!(b.kind(), core_model::event::EventKind::MidiRegion);
    assert!(!core_model::midi_region::ownable(&b));
    assert!(core_model::midi_region::ownable(&EventBody::note(
        1,
        1,
        Tick(1)
    )));
    assert!(core_model::midi_region::ownable(&EventBody::Text {
        kind: core_model::event::TextKind::Text,
        text: "x".into(),
    }));
    assert!(!core_model::midi_region::ownable(&EventBody::reference(
        SeqId(0)
    )));
}

fn body(length: i64, name: Option<&str>, loop_count: LoopCount) -> EventSpec {
    EventSpec::new(
        Tick(0),
        EventBody::MidiRegion {
            length: Tick(length),
            name: name.map(str::to_string),
            loop_count,
            fill_cap: None,
            pattern: None,
        },
    )
}

fn field(r: core_model::Result<()>) -> String {
    match r {
        Err(ModelError::OutOfRange { field, .. }) => field.to_string(),
        other => panic!("expected OutOfRange, got {other:?}"),
    }
}

#[test]
fn region_fields_are_checked() {
    let d = Document::new();
    check_event_fields(&d, &body(1, Some("Verse"), LoopCount::Count(1))).unwrap();
    check_event_fields(&d, &body(10, None, LoopCount::Fill)).unwrap();
    assert_eq!(
        field(check_event_fields(&d, &body(0, None, LoopCount::Count(1)))),
        "region.length"
    );
    assert_eq!(
        field(check_event_fields(
            &d,
            &body(5, Some("a\u{7}b"), LoopCount::Count(1))
        )),
        "region.name"
    );
    assert_eq!(
        field(check_event_fields(&d, &body(5, None, LoopCount::Count(0)))),
        "region.loop_count"
    );
}

#[test]
fn has_loose_turns_false_once_everything_is_owned() {
    let run = |d: &Document, c: Command| apply(d, &c).unwrap().doc;
    let d = run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New { name: "S".into() }),
    );
    assert!(!has_loose(&d, SeqId(0)), "an empty song has nothing loose");
    let auto = run(
        &d,
        Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![EventSpec::new(
                Tick(0),
                EventBody::automation(AutomationTarget::StripFader(StripId(0)), 0.5),
            )],
        }),
    );
    assert!(!has_loose(&auto, SeqId(0)), "automation is not loose");
    let note = run(
        &d,
        Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![EventSpec::new(Tick(0), EventBody::note(60, 100, Tick(10)))],
        }),
    );
    // A drawn note joins a region (the drawing rule).
    assert!(!has_loose(&note, SeqId(0)), "a drawn note is owned");
    // Without its owner, as in an unmigrated song, it is loose.
    let mut repr = core_model::document::DocumentRepr::from(note.clone());
    for t in repr.sequences[0].lanes[0].takes.iter_mut() {
        let keys: Vec<_> = t.events.keys().copied().collect();
        for k in keys {
            if let Some(e) = t.events.get_mut(&k) {
                e.region = None;
            }
        }
    }
    let note = Document::from_parts(repr).unwrap();
    assert!(has_loose(&note, SeqId(0)));
    assert!(
        !has_loose(&note, SeqId(99)),
        "an unknown song has nothing loose"
    );
}
