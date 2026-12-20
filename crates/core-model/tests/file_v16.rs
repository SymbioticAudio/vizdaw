//! Format version 16 (MIDI regions plan Task 2): an older song's loose MIDI
//! events are grouped into MIDI regions when it opens.

use core_model::ModelError;
use core_model::automation::AutomationTarget;
use core_model::command::{
    AudioCmd, Command, EventCmd, LaneCmd, MediaCmd, RegionCmd, SequenceCmd, apply,
};
use core_model::document::Document;
use core_model::event::{Event, EventBody, EventSpec, LoopCount};
use core_model::file::{VERSION, from_json, migrate_v15_to_v16, to_json};
use core_model::ids::{EventId, LaneId, MediaId, SeqId, TakeId};
use core_model::lane::Take;
use core_model::midi_region::ownable;
use core_model::query::{ResolvedEvent, flatten};
use core_model::selection::ViewFilter;
use core_model::time::{PPQ, Tick};
use serde_json::{Value, json};
use std::path::PathBuf;

const BAR: i64 = 4 * PPQ;

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

/// A song with one lane named `name` and no events.
fn song(name: &str) -> Document {
    let d = run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New { name: "S".into() }),
    );
    run(
        &d,
        Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: LaneId(0),
            name: name.into(),
        }),
    )
}

/// `events` inserted on lane 0's active take.
fn insert(d: &Document, events: Vec<EventSpec>) -> Document {
    run(
        d,
        Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events,
        }),
    )
}

fn note(tick: i64, duration: i64) -> EventSpec {
    EventSpec::new(Tick(tick), EventBody::note(60, 1, Tick(duration)))
}

fn cc(tick: i64) -> EventSpec {
    EventSpec::new(
        Tick(tick),
        EventBody::Cc {
            index: 7,
            value: 100,
        },
    )
}

/// `d` saved as a version-15 file: without the MIDI regions inserting
/// its events made (the drawing rule) and without owners, as such a file
/// was, and with the event counter just past the ids left.
fn as_v15(d: &Document) -> String {
    let mut v: Value = serde_json::from_str(&to_json(d).unwrap()).unwrap();
    v["version"] = json!(15);
    let region = |e: &Value| e["body"]["type"] == "midi_region" || e["type"] == "midi_region";
    let mut next = 0;
    let doc = &mut v["document"];
    for s in doc["sequences"].as_array_mut().into_iter().flatten() {
        for l in s["lanes"].as_array_mut().into_iter().flatten() {
            for t in l["takes"].as_array_mut().into_iter().flatten() {
                if let Some(events) = t["events"].as_array_mut() {
                    events.retain(|e| !region(e));
                    for e in events.iter_mut() {
                        next = next.max(e["id"].as_u64().map_or(0, |i| i + 1));
                        if let Some(o) = e.as_object_mut() {
                            o.remove("region");
                        }
                    }
                }
            }
        }
    }
    assert!(doc["counters"]["event"].is_u64());
    doc["counters"]["event"] = json!(next);
    v.to_string()
}

fn takes(d: &Document) -> Vec<Take> {
    d.sequence(SeqId(0)).unwrap().lanes[0]
        .takes
        .iter()
        .cloned()
        .collect()
}

/// A take's MIDI regions as `(id, tick, length, name, loop)`, in tick order.
fn regions(t: &Take) -> Vec<(EventId, Tick, Tick, Option<String>, LoopCount)> {
    t.events
        .values()
        .filter_map(|e| match &e.body {
            EventBody::MidiRegion {
                length,
                name,
                loop_count,
                ..
            } => Some((e.id, e.tick, *length, name.clone(), *loop_count)),
            _ => None,
        })
        .collect()
}

/// The ids of the events `region` owns on `t`, in take order.
fn owned_by(t: &Take, region: EventId) -> Vec<EventId> {
    t.events
        .values()
        .filter(|e| e.region == Some(region))
        .map(|e| e.id)
        .collect()
}

/// What sequence 0 plays.
fn flat(d: &Document) -> Vec<ResolvedEvent> {
    flatten(d, SeqId(0), None, &ViewFilter::default())
        .unwrap()
        .collect()
}

/// The non-region events of `t` as `(id, tick)`, in take order.
fn content(t: &Take) -> Vec<(EventId, Tick)> {
    t.events
        .values()
        .filter(|e| !matches!(e.body, EventBody::MidiRegion { .. }))
        .map(|e| (e.id, e.tick))
        .collect()
}

#[test]
fn this_build_writes_version_17() {
    assert_eq!(VERSION, 17);
}

#[test]
fn a_v15_song_opens_with_its_notes_in_regions() {
    let old = insert(
        &song("Bass"),
        vec![
            note(0, PPQ),
            note(BAR, PPQ),
            note(8 * BAR, PPQ),
            note(9 * BAR, PPQ),
        ],
    );
    let d = from_json(&as_v15(&old)).unwrap();
    let t = &takes(&d)[0];
    let name = Some("Bass".to_string());
    let off = LoopCount::Count(1);
    assert_eq!(
        regions(t),
        vec![
            (EventId(4), Tick(0), Tick(BAR + PPQ), name.clone(), off),
            (EventId(5), Tick(8 * BAR), Tick(BAR + PPQ), name, off),
        ]
    );
    assert_eq!(owned_by(t, EventId(4)), vec![EventId(0), EventId(1)]);
    assert_eq!(owned_by(t, EventId(5)), vec![EventId(2), EventId(3)]);
    // The notes themselves are unchanged.
    assert_eq!(content(t), content(&takes(&old)[0]));
    // It saves as version 17 and loads back the same.
    let text = to_json(&d).unwrap();
    assert!(text.contains("\"version\": 17"));
    assert_eq!(from_json(&text).unwrap(), d);
}

/// Review Focus 1: a group that ends on a CC reaches one tick past it, and
/// one that starts on a pickup starts at the pickup; both still play
/// (playback half, ruling R1).
#[test]
fn migration_keeps_a_trailing_point_and_a_pickup_audible() {
    let old = insert(
        &song("Keys"),
        vec![
            note(-PPQ, PPQ / 2),
            note(0, PPQ),
            cc(2 * PPQ),
            note(8 * BAR, PPQ),
            cc(8 * BAR + 3 * PPQ),
        ],
    );
    let d = from_json(&as_v15(&old)).unwrap();
    let t = &takes(&d)[0];
    let r = regions(t);
    assert_eq!(r.len(), 2, "{r:?}");
    let (first, second) = (&r[0], &r[1]);
    assert_eq!((first.1, first.2), (Tick(-PPQ), Tick(3 * PPQ + 1)));
    assert_eq!(
        (second.1, second.2),
        (Tick(8 * BAR), Tick(3 * PPQ + 1)),
        "the region reaches one tick past the trailing CC"
    );
    assert_eq!(
        owned_by(t, first.0),
        vec![EventId(0), EventId(1), EventId(2)]
    );
    assert_eq!(owned_by(t, second.0), vec![EventId(3), EventId(4)]);
    // Every owned event's tick lies in its region's window.
    for e in t.events.values() {
        if let Some(owner) = e.region {
            let (_, start, length, ..) = r.iter().find(|x| x.0 == owner).unwrap().clone();
            assert!(start <= e.tick && e.tick < start + length, "{e:?}");
        }
    }
    // Playback: with room for the pickup, the migrated song plays exactly
    // what the old one did, the pickup and both trailing CCs included.
    let old = run(
        &old,
        Command::Sequence(SequenceCmd::SetStartOffset {
            seq: SeqId(0),
            offset: Tick(PPQ),
        }),
    );
    let new = from_json(&as_v15(&old)).unwrap();
    let played = flat(&new);
    assert_eq!(played, flat(&old));
    let ticks: Vec<(Tick, bool)> = played
        .iter()
        .map(|r| (r.tick, matches!(r.body, EventBody::Cc { .. })))
        .collect();
    assert_eq!(
        ticks,
        vec![
            (Tick(-PPQ), false),
            (Tick(0), false),
            (Tick(2 * PPQ), true),
            (Tick(8 * BAR), false),
            (Tick(8 * BAR + 3 * PPQ), true),
        ]
    );
}

/// Review Focus 2: every take is grouped, not just the active one, each
/// region owning only events of its own take, and switching to the old
/// take plays its notes (playback half, ruling R1).
#[test]
fn every_take_is_grouped_and_a_take_switch_plays_its_notes() {
    let d = insert(&song("Lead"), vec![note(0, PPQ), note(PPQ, PPQ)]);
    let d = run(
        &d,
        Command::Lane(LaneCmd::AddTake {
            seq: SeqId(0),
            lane: LaneId(0),
            name: "Take 2".into(),
        }),
    );
    let d = insert(&d, vec![note(2 * BAR, PPQ), note(12 * BAR, 2 * PPQ)]);
    let old = run(
        &d,
        Command::Lane(LaneCmd::SetActiveTake {
            seq: SeqId(0),
            lane: LaneId(0),
            take: TakeId(0),
        }),
    );
    let new = from_json(&as_v15(&old)).unwrap();
    let lane = &new.sequence(SeqId(0)).unwrap().lanes[0];
    assert_eq!(lane.active_take, TakeId(0), "the active take is kept");
    let ts = takes(&new);
    assert_eq!(ts.len(), 2);
    let name = Some("Lead".to_string());
    let off = LoopCount::Count(1);
    // Take 1 (active) gets the first new id, take 2 the next ones. Take 2's
    // notes are 3 and 4: id 2 went to the region the first insert drew,
    // which the old file does not hold.
    assert_eq!(
        regions(&ts[0]),
        vec![(EventId(5), Tick(0), Tick(2 * PPQ), name.clone(), off)]
    );
    assert_eq!(owned_by(&ts[0], EventId(5)), vec![EventId(0), EventId(1)]);
    assert_eq!(
        regions(&ts[1]),
        vec![
            (EventId(6), Tick(2 * BAR), Tick(PPQ), name.clone(), off),
            (EventId(7), Tick(12 * BAR), Tick(2 * PPQ), name, off),
        ]
    );
    assert_eq!(owned_by(&ts[1], EventId(6)), vec![EventId(3)]);
    assert_eq!(owned_by(&ts[1], EventId(7)), vec![EventId(4)]);
    for (old_t, new_t) in takes(&old).iter().zip(&ts) {
        assert_eq!(content(new_t), content(old_t));
        // No region owns an event of another take.
        let here: Vec<EventId> = regions(new_t).iter().map(|r| r.0).collect();
        for e in new_t.events.values() {
            if let Some(owner) = e.region {
                assert!(here.contains(&owner), "{e:?}");
            }
        }
    }
    // Playback: each take plays what it played before migration.
    let note_ticks = |d: &Document| -> Vec<Tick> {
        flat(d)
            .iter()
            .filter(|r| matches!(r.body, EventBody::Note { .. }))
            .map(|r| r.tick)
            .collect()
    };
    assert_eq!(flat(&new), flat(&old));
    assert_eq!(note_ticks(&new), vec![Tick(0), Tick(PPQ)]);
    let switch = |d: &Document| {
        run(
            d,
            Command::Lane(LaneCmd::SetActiveTake {
                seq: SeqId(0),
                lane: LaneId(0),
                take: TakeId(1),
            }),
        )
    };
    let (old2, new2) = (switch(&old), switch(&new));
    assert_eq!(flat(&new2), flat(&old2));
    assert_eq!(note_ticks(&new2), vec![Tick(2 * BAR), Tick(12 * BAR)]);
}

fn with_media(d: &Document) -> Document {
    run(
        d,
        Command::Media(MediaCmd::Add {
            path: "Media/a.caf".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 192_000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    )
}

#[test]
fn automation_and_audio_regions_stay_unowned() {
    let d = with_media(&song("Mixed"));
    let target = AutomationTarget::StripFader(d.mixer().master());
    let d = insert(
        &d,
        vec![
            note(0, PPQ),
            EventSpec::new(Tick(PPQ), EventBody::automation(target, 0.5)),
            EventSpec::new(
                Tick(PPQ),
                EventBody::Text {
                    kind: core_model::event::TextKind::Lyric,
                    text: "la".into(),
                },
            ),
        ],
    );
    let old = run(
        &d,
        Command::Audio(AudioCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(2 * PPQ),
            media: MediaId(0),
            source_offset: 0,
            length: 4800,
            gain_db: 0.0,
            fade_in: Default::default(),
            fade_out: Default::default(),
        }),
    );
    let new = from_json(&as_v15(&old)).unwrap();
    let t = &takes(&new)[0];
    let r = regions(t);
    assert_eq!(r.len(), 1, "{r:?}");
    // The note and the text event are owned; nothing else is.
    for e in t.events.values() {
        let want = ownable(&e.body).then_some(r[0].0);
        assert_eq!(e.region, want, "{e:?}");
    }
    assert_eq!(owned_by(t, r[0].0).len(), 2);
    assert_eq!((r[0].1, r[0].2), (Tick(0), Tick(PPQ + 1)));
}

#[test]
fn a_take_with_no_midi_gets_no_region_and_an_empty_name_none() {
    // A lane with only automation gains nothing.
    let d = song("Auto");
    let target = AutomationTarget::StripFader(d.mixer().master());
    let old = insert(
        &d,
        vec![EventSpec::new(Tick(0), EventBody::automation(target, 0.5))],
    );
    let text = as_v15(&old);
    let new = from_json(&text).unwrap();
    assert!(regions(&takes(&new)[0]).is_empty());
    assert_eq!(new.counters().event, old.counters().event);

    // A lane whose name is empty gives regions without a name.
    let old = insert(&song("X"), vec![note(0, PPQ)]);
    let mut v: Value = serde_json::from_str(&as_v15(&old)).unwrap();
    v["document"]["sequences"][0]["lanes"][0]["name"] = json!("");
    let new = from_json(&v.to_string()).unwrap();
    let r = regions(&takes(&new)[0]);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].3, None);
}

#[test]
fn new_ids_do_not_collide() {
    let old = insert(&song("Bass"), vec![note(0, PPQ), note(8 * BAR, PPQ)]);
    let v15: Value = serde_json::from_str(&as_v15(&old)).unwrap();
    assert_eq!(v15["document"]["counters"]["event"], json!(2));
    let d = from_json(&as_v15(&old)).unwrap();
    let ids: Vec<EventId> = regions(&takes(&d)[0]).iter().map(|r| r.0).collect();
    assert_eq!(ids, vec![EventId(2), EventId(3)]);
    assert_eq!(d.counters().event, 4, "past the largest new region id");
    let after = apply(
        &d,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![note(20 * BAR, PPQ)],
        }),
    )
    .unwrap();
    let all: Vec<EventId> = takes(&after.doc)[0].events.values().map(|e| e.id).collect();
    // The new note (4) and the region it was drawn into (5).
    assert!(all.contains(&EventId(4)), "{all:?}");
    assert!(all.contains(&EventId(5)), "{all:?}");
    assert_eq!(all.len(), 6, "every id is distinct: {all:?}");
}

/// The migration on raw JSON: regions are written in tick order among the
/// take's events, and the counter moves past them.
#[test]
fn the_raw_migration_writes_regions_in_tick_order() {
    let old = insert(&song("Bass"), vec![note(0, PPQ), note(8 * BAR, PPQ)]);
    let v: Value = serde_json::from_str(&as_v15(&old)).unwrap();
    let out = migrate_v15_to_v16(v).unwrap();
    let events: Vec<Event> = serde_json::from_value(
        out["document"]["sequences"][0]["lanes"][0]["takes"][0]["events"].clone(),
    )
    .unwrap();
    let keys: Vec<(Tick, EventId)> = events.iter().map(Event::key).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert_eq!(events.len(), 4);
    assert_eq!(out["document"]["counters"]["event"], json!(4));
}

#[test]
fn a_newer_version_is_refused() {
    let mut v: Value = serde_json::from_str(&to_json(&song("S")).unwrap()).unwrap();
    v["version"] = json!(VERSION + 1);
    assert_eq!(
        from_json(&v.to_string()),
        Err(ModelError::NewerFormat { found: VERSION + 1 })
    );
}

/// The version-12 demo through every migration: each take's loose MIDI is
/// owned by a region of that take, and nothing else is owned.
#[test]
fn the_v12_demo_opens_with_every_midi_event_in_a_region() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v12/demo.json");
    let d = from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut n_regions = 0;
    let mut max_id = 0;
    for (_, s) in d.sequences() {
        for l in &s.lanes {
            for t in &l.takes {
                let here = regions(t);
                n_regions += here.len();
                for e in t.events.values() {
                    max_id = max_id.max(e.id.0);
                    if ownable(&e.body) {
                        let owner = e.region.expect("every MIDI event is owned");
                        let r = here.iter().find(|r| r.0 == owner).expect("same take");
                        assert!(r.1 <= e.tick && e.tick < r.1 + r.2, "{e:?}");
                        assert_eq!(
                            r.3.as_deref(),
                            Some(l.name.as_str()).filter(|n| !n.is_empty())
                        );
                    } else {
                        assert_eq!(e.region, None, "{e:?}");
                    }
                }
            }
        }
    }
    assert!(n_regions > 0);
    assert!(d.counters().event > max_id);
}

/// MIDI regions Task 18 (Review Focus 5): a looped region trimmed so a
/// note is hidden, with a Fill region after it, saves and opens as the
/// same song that plays the same.
#[test]
fn a_trimmed_looped_region_saves_and_reopens_the_same() {
    let d = insert(
        &song("Keys"),
        vec![note(0, PPQ), note(PPQ, PPQ), note(3 * PPQ, 2 * PPQ)],
    );
    let t = takes(&d);
    let [(region, ..)] = regions(&t[0])[..] else {
        panic!("one region: {:?}", regions(&t[0]))
    };
    let d = run(
        &d,
        Command::Region(RegionCmd::SetLoop {
            regions: vec![region],
            loop_count: LoopCount::Count(3),
        }),
    );
    // The window drops the first note and cuts the last one.
    let d = run(
        &d,
        Command::Region(RegionCmd::Trim {
            region,
            start: Tick(PPQ),
            length: Tick(3 * PPQ + PPQ / 2),
        }),
    );
    let d = run(
        &d,
        Command::Region(RegionCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(8 * BAR),
            length: Tick(BAR),
            name: Some("Tail".into()),
            events: vec![note(8 * BAR, PPQ)],
        }),
    );
    let tail = regions(&takes(&d)[0])
        .into_iter()
        .find(|r| r.3.as_deref() == Some("Tail"))
        .unwrap()
        .0;
    let d = run(
        &d,
        Command::Region(RegionCmd::SetLoop {
            regions: vec![tail],
            loop_count: LoopCount::Fill,
        }),
    );
    let before = flat(&d);
    assert!(
        before.len() > 3,
        "three passes of two notes and the tail: {before:?}"
    );
    let back = from_json(&to_json(&d).unwrap()).unwrap();
    assert_eq!(back, d);
    assert_eq!(flat(&back), before);
    let rs = regions(&takes(&back)[0]);
    assert_eq!(
        rs.iter().map(|r| (r.1, r.2, r.4)).collect::<Vec<_>>(),
        [
            (Tick(PPQ), Tick(3 * PPQ + PPQ / 2), LoopCount::Count(3)),
            (Tick(8 * BAR), Tick(BAR), LoopCount::Fill),
        ]
    );
}

#[test]
fn a_lane_name_region_rules_refuse_gives_unnamed_regions_and_the_song_loads() {
    let long = "x".repeat(5000);
    for name in ["Bass\tline", "   ", long.as_str()] {
        let old = insert(&song("X"), vec![note(0, PPQ)]);
        let mut v: Value = serde_json::from_str(&as_v15(&old)).unwrap();
        v["document"]["sequences"][0]["lanes"][0]["name"] = json!(name);
        let new = from_json(&v.to_string())
            .unwrap_or_else(|e| panic!("lane name {name:?} must load: {e}"));
        let r = regions(&takes(&new)[0]);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].3, None, "lane name {name:?}");
    }
}

// ---- a point on a bar line adds no bar (final review MUST-FIX 2) ----

/// A note on beat 1 and a pedal-off CC on the next bar line: before
/// regions the sequence was one bar long (the CC on its end).
fn bar_line_cc() -> Vec<EventSpec> {
    vec![
        note(0, PPQ),
        EventSpec::new(
            Tick(BAR),
            EventBody::Cc {
                index: 64,
                value: 0,
            },
        ),
    ]
}

#[test]
fn a_point_on_a_bar_line_keeps_the_v15_length() {
    let old = insert(&song("Keys"), bar_line_cc());
    let new = from_json(&as_v15(&old)).unwrap();
    // The CC is owned and still plays, on the song's end.
    let t = &takes(&new)[0];
    assert!(
        t.events
            .values()
            .all(|e| ownable(&e.body) == e.region.is_some())
    );
    assert_eq!(
        core_model::query::seq_length(&new, SeqId(0)).unwrap(),
        Tick(BAR),
        "one bar, as in v15"
    );
    let played: Vec<Tick> = flat(&new).iter().map(|r| r.tick).collect();
    assert_eq!(played, vec![Tick(0), Tick(BAR)]);
}

#[test]
fn a_counted_use_of_it_keeps_its_pass_length() {
    use core_model::command::ReferenceCmd;
    use core_model::query::{event_end, seq_length};
    let d = song("Song");
    let d = run(
        &d,
        Command::Sequence(SequenceCmd::New {
            name: "Part".into(),
        }),
    );
    let part = SeqId(1);
    let part_lane = d.sequence(part).unwrap().lanes.front().unwrap().id;
    let d = run(
        &d,
        Command::Event(EventCmd::Insert {
            seq: part,
            lane: part_lane,
            events: bar_line_cc(),
        }),
    );
    let d = run(
        &d,
        Command::Reference(ReferenceCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            target: part,
            length: None,
            loop_count: LoopCount::Count(3),
            transpose: 0,
        }),
    );
    let new = from_json(&as_v15(&d)).unwrap();
    assert_eq!(seq_length(&new, part).unwrap(), Tick(BAR));
    let use_ev = new
        .sequence(SeqId(0))
        .unwrap()
        .lanes
        .front()
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .find(|e| matches!(e.body, EventBody::Reference { .. }))
        .unwrap()
        .clone();
    assert_eq!(
        event_end(&new, SeqId(0), &use_ev).unwrap(),
        Tick(3 * BAR),
        "three passes of one bar"
    );
    let notes: Vec<Tick> = flat(&new)
        .iter()
        .filter(|r| matches!(r.body, EventBody::Note { .. }))
        .map(|r| r.tick)
        .collect();
    assert_eq!(notes, vec![Tick(0), Tick(BAR), Tick(2 * BAR)]);
}

#[test]
fn a_region_sized_past_its_events_still_counts_to_its_end() {
    use core_model::query::seq_length;
    // Three bars wide, one note: the song is three bars long.
    let d = run(
        &song("Keys"),
        Command::Region(RegionCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            length: Tick(3 * BAR),
            name: None,
            events: vec![note(0, PPQ)],
        }),
    );
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(3 * BAR));
    // Its last tick holding a point does not shorten it past a bar line.
    let d = run(
        &song("Keys"),
        Command::Region(RegionCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            length: Tick(3 * BAR),
            name: None,
            events: vec![note(0, PPQ), cc(3 * BAR - 1)],
        }),
    );
    assert_eq!(seq_length(&d, SeqId(0)).unwrap(), Tick(3 * BAR));
}
