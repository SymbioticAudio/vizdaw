//! What a change does, in plain items (plan 8a Task 4, Ruling 6): the
//! list the composer says yes to.

use core_model::automation::{AutomationTarget, SendIndex};
use core_model::command::{
    AudioCmd, AutomationWrite, Command, DrumCmd, EventCmd, LaneCmd, MediaCmd, MixerCmd, RoutingCmd,
    SequenceCmd, apply,
};
use core_model::diff::{ChangeItem, MAX_PARTS, bar_of, describe, describe_with, instrument_strip};
use core_model::document::{DestKind, Document};
use core_model::event::{EventBody, EventSpec, Fade, FadeShape};
use core_model::file::{from_json, to_json};
use core_model::history::History;
use core_model::ids::{LaneId, MediaId, PluginInstanceId, SeqId, StripId};
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::mixer::{AuxSend, Output, ParamId, PluginFormat, PluginRef, Swatch};
use core_model::selection::ViewFilter;
use core_model::sequence::LoopRange;
use core_model::shape::SegmentShape;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

fn item(thing: &str, change: &str) -> ChangeItem {
    ChangeItem {
        thing: thing.into(),
        change: change.into(),
        co_producers: false,
    }
}

/// An item about something Co-Producer made that takes away nothing.
fn ours(thing: &str, change: &str) -> ChangeItem {
    ChangeItem {
        co_producers: true,
        ..item(thing, change)
    }
}

/// `c` applied with Co-Producer acting, so what it makes is marked.
fn acting(d: &Document, c: Command) -> Document {
    let mut h = History::new(d.clone());
    h.begin_request("help").unwrap();
    h.set_acting(true).unwrap();
    h.execute(&c, &ViewFilter::default()).unwrap();
    h.doc().clone()
}

fn add_lane(d: &Document, seq: u64, name: &str) -> Document {
    run(
        d,
        Command::Lane(LaneCmd::Add {
            seq: SeqId(seq),
            name: name.into(),
            index: None,
        }),
    )
}

fn notes(d: &Document, lane: u64, n: usize) -> Document {
    run(
        d,
        Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(lane),
            events: (0..n)
                .map(|i| EventSpec::new(Tick(i as i64 * 10), EventBody::note(60, 0x8000, Tick(5))))
                .collect(),
        }),
    )
}

fn regions(d: &Document, lane: u64, n: usize) -> Document {
    let mut d = d.clone();
    if d.media().is_empty() {
        d = run(
            &d,
            Command::Media(MediaCmd::Add {
                path: "Media/a.caf".into(),
                sample_rate: 48_000,
                channels: 2,
                length_frames: 192_000,
                content_hash: None,
                name: None,
                origin: None,
            }),
        );
    }
    let fade = Fade {
        length_frames: 0,
        shape: FadeShape::Linear,
    };
    for i in 0..n {
        d = run(
            &d,
            Command::Audio(AudioCmd::Insert {
                seq: SeqId(0),
                lane: LaneId(lane),
                tick: Tick(i as i64 * 10_000),
                media: MediaId(0),
                source_offset: 0,
                length: 1000,
                gain_db: 0.0,
                fade_in: fade,
                fade_out: fade,
            }),
        );
    }
    d
}

/// Sequence 0 "Song" with lane 0 "Kick" and lane 1 "Lead Vox".
fn song() -> Document {
    let d = run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New {
            name: "Song".into(),
        }),
    );
    let d = run(
        &d,
        Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: LaneId(0),
            name: "Kick".into(),
        }),
    );
    add_lane(&d, 0, "Lead Vox")
}

fn lane_id(d: &Document, name: &str) -> LaneId {
    d.sequence(SeqId(0))
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.name == name)
        .unwrap()
        .id
}

#[test]
fn equal_documents_have_no_items() {
    let d = song();
    assert_eq!(describe(&d, &d.clone()), vec![]);
}

#[test]
fn a_removed_track_says_what_it_held() {
    let d = song();
    let vox = lane_id(&d, "Lead Vox");
    let d = notes(&d, vox.0, 4);
    let gone = run(
        &d,
        Command::Lane(LaneCmd::Remove {
            seq: SeqId(0),
            lane: vox,
        }),
    );
    assert_eq!(
        describe(&d, &gone),
        vec![item(
            "Track 2, Lead Vox",
            "deleted, with 1 region and 4 notes"
        )]
    );
    // An empty track says only "deleted"; regions and notes both named.
    let empty = run(
        &song(),
        Command::Lane(LaneCmd::Remove {
            seq: SeqId(0),
            lane: LaneId(0),
        }),
    );
    assert_eq!(
        describe(&song(), &empty),
        vec![item("Track 1, Kick", "deleted")]
    );
    let both = notes(&regions(&song(), 0, 2), 0, 1);
    let gone = run(
        &both,
        Command::Lane(LaneCmd::Remove {
            seq: SeqId(0),
            lane: LaneId(0),
        }),
    );
    // Its regions gave it an output path of its own, which goes with it
    // (plan 8e Task 6c, fix round 1). The note's own MIDI region counts
    // too (MIDI regions Task 17).
    assert_eq!(
        describe(&both, &gone),
        vec![
            item("Track 1, Kick", "deleted, with 3 regions and 1 note"),
            item("Strip Audio 1", "deleted"),
        ]
    );
}

#[test]
fn drum_rows_and_takes_are_worded_with_what_goes() {
    let d = song();
    let kick = LaneId(0);
    let drum = |d: &Document, c: DrumCmd| run(d, Command::Drum(c));
    let d = drum(
        &d,
        DrumCmd::MarkDrumLane {
            seq: SeqId(0),
            lane: kick,
            drum: true,
        },
    );
    let d = drum(
        &d,
        DrumCmd::AddRow {
            seq: SeqId(0),
            lane: kick,
            name: "Kick".into(),
            note: 60,
            dest: None,
        },
    );
    let row = d.lane(SeqId(0), kick).unwrap().drum.as_ref().unwrap().rows[0].id;
    let with_notes = notes(&d, kick.0, 3);
    let gone = drum(
        &with_notes,
        DrumCmd::RemoveRow {
            seq: SeqId(0),
            lane: kick,
            row,
        },
    );
    assert_eq!(
        describe(&with_notes, &gone),
        vec![item(
            "Track 1, Kick",
            "drum row \"Kick\" removed, with 3 notes"
        )]
    );
    // No notes: only the row.
    let gone = drum(
        &d,
        DrumCmd::RemoveRow {
            seq: SeqId(0),
            lane: kick,
            row,
        },
    );
    assert_eq!(
        describe(&d, &gone),
        vec![item("Track 1, Kick", "drum row \"Kick\" removed")]
    );
}

#[test]
fn an_added_track_is_added() {
    let d = song();
    let more = add_lane(&d, 0, "Bass");
    assert_eq!(describe(&d, &more), vec![item("Track 3, Bass", "added")]);
}

#[test]
fn a_renamed_track_names_both() {
    let d = song();
    let vox = lane_id(&d, "Lead Vox");
    let renamed = run(
        &d,
        Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: vox,
            name: "Vox".into(),
        }),
    );
    assert_eq!(
        describe(&d, &renamed),
        vec![item("Track 2, Lead Vox", "renamed to \"Vox\"")]
    );
}

#[test]
fn changed_event_counts_are_listed() {
    let d = regions(&song(), 0, 12);
    let fewer = run(
        &d,
        Command::Event(EventCmd::Delete {
            events: d.all_events().take(2).map(|(_, e)| e.id).collect(),
        }),
    );
    assert_eq!(
        describe(&d, &fewer),
        vec![item("Track 1, Kick", "12 regions → 10 regions")]
    );
    let vox = lane_id(&d, "Lead Vox");
    let d = notes(&song(), vox.0, 340);
    let ids: Vec<_> = d
        .all_events()
        .filter(|(_, e)| matches!(e.body, EventBody::Note { .. }))
        .take(4)
        .map(|(_, e)| e.id)
        .collect();
    let fewer = run(&d, Command::Event(EventCmd::Delete { events: ids }));
    assert_eq!(
        describe(&d, &fewer),
        vec![item("Track 2, Lead Vox", "340 notes → 336 notes")]
    );
}

#[test]
fn sequences_added_removed_and_renamed() {
    let d = song();
    let two = run(
        &d,
        Command::Sequence(SequenceCmd::New {
            name: "Verse".into(),
        }),
    );
    assert_eq!(describe(&d, &two), vec![item("Sequence 2, Verse", "added")]);
    assert_eq!(
        describe(&two, &d),
        vec![item("Sequence 2, Verse", "deleted")]
    );
    let renamed = run(
        &two,
        Command::Sequence(SequenceCmd::Rename {
            seq: SeqId(1),
            name: "Chorus".into(),
        }),
    );
    assert_eq!(
        describe(&two, &renamed),
        vec![item("Sequence 2, Verse", "renamed to \"Chorus\"")]
    );
}

fn bus(d: &Document, name: &str) -> StripId {
    *d.mixer()
        .strips()
        .iter()
        .find(|(_, s)| s.name == name)
        .unwrap()
        .0
}

#[test]
fn strips_added_removed_and_renamed() {
    let d = song();
    let with = run(
        &d,
        Command::Mixer(MixerCmd::AddBus {
            name: "Drums".into(),
            index: None,
        }),
    );
    assert_eq!(describe(&d, &with), vec![item("Strip Drums", "added")]);
    assert_eq!(describe(&with, &d), vec![item("Strip Drums", "deleted")]);
    let renamed = run(
        &with,
        Command::Mixer(MixerCmd::RenameStrip {
            strip: bus(&with, "Drums"),
            name: "Kit".into(),
        }),
    );
    assert_eq!(
        describe(&with, &renamed),
        vec![item("Strip Drums", "renamed to \"Kit\"")]
    );
}

#[test]
fn an_unlisted_change_is_other_changes() {
    let d = song();
    // The tempo and meter maps are listed (slice s88 Task 10b); a start
    // offset is not.
    let later = run(
        &d,
        Command::Sequence(SequenceCmd::SetStartOffset {
            seq: SeqId(0),
            offset: Tick(PPQ),
        }),
    );
    assert_ne!(d, later);
    assert_eq!(
        describe(&d, &later),
        vec![item("The song", "other changes")]
    );
}

#[test]
fn names_are_shown_safely() {
    let d = song();
    // Names the model's own rename refuses can still arrive in a file.
    let hostile = from_json(
        &to_json(&d)
            .unwrap()
            .replace("\"Lead Vox\"", "\"a\\nb\\u202Ec\""),
    )
    .unwrap();
    let vox = lane_id(&d, "Lead Vox");
    let renamed = run(
        &hostile,
        Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: vox,
            name: "Vox".into(),
        }),
    );
    assert_eq!(
        describe(&hostile, &renamed),
        vec![item("Track 2, a b c", "renamed to \"Vox\"")]
    );
    let long = "x".repeat(80);
    let named = run(
        &d,
        Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: vox,
            name: long.clone(),
        }),
    );
    let items = describe(&d, &named);
    let shown = items[0].change.trim_start_matches("renamed to \"");
    let shown = shown.trim_end_matches('"');
    assert_eq!(shown.chars().count(), 60);
    assert!(shown.ends_with('…'));
    assert_eq!(shown, format!("{}…", "x".repeat(59)));
    // Line and paragraph separators and C1 controls become spaces too.
    let sep = run(
        &d,
        Command::Mixer(MixerCmd::AddBus {
            name: "a\u{2028}b\u{2029}c\u{85}d\u{200F}e".into(),
            index: None,
        }),
    );
    assert_eq!(describe(&d, &sep), vec![item("Strip a b c d e", "added")]);
}

#[test]
fn items_know_co_producers_things() {
    let d = acting(
        &song(),
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Bass".into(),
            index: None,
        }),
    );
    let bass = lane_id(&d, "Bass (Co-Producer)");
    let rename = |d: &Document, lane: LaneId, name: &str| {
        run(
            d,
            Command::Lane(LaneCmd::Rename {
                seq: SeqId(0),
                lane,
                name: name.into(),
            }),
        )
    };
    let remove = |d: &Document, lane: LaneId| {
        run(
            d,
            Command::Lane(LaneCmd::Remove {
                seq: SeqId(0),
                lane,
            }),
        )
    };
    assert_eq!(
        describe(&d, &rename(&d, bass, "Sub")),
        vec![ours("Track 3, Bass (Co-Producer)", "renamed to \"Sub\"")]
    );
    let vox = lane_id(&d, "Lead Vox");
    assert_eq!(
        describe(&d, &rename(&d, vox, "Vox")),
        vec![item("Track 2, Lead Vox", "renamed to \"Vox\"")]
    );
    // Deleting an empty Co-Producer track is its own; a filled one is not.
    assert_eq!(
        describe(&d, &remove(&d, bass)),
        vec![ours("Track 3, Bass (Co-Producer)", "deleted")]
    );
    let filled = notes(&d, bass.0, 4);
    assert_eq!(
        describe(&filled, &remove(&filled, bass)),
        vec![item(
            "Track 3, Bass (Co-Producer)",
            "deleted, with 1 region and 4 notes"
        )]
    );
    // A falling count takes the composer's work away; a rising one does not.
    let twelve = notes(&d, bass.0, 12);
    let ids: Vec<_> = twelve
        .all_events()
        .filter(|(loc, e)| loc.lane == bass && matches!(e.body, EventBody::Note { .. }))
        .take(2)
        .map(|(_, e)| e.id)
        .collect();
    let ten = run(&twelve, Command::Event(EventCmd::Delete { events: ids }));
    assert_eq!(
        describe(&twelve, &ten),
        vec![item("Track 3, Bass (Co-Producer)", "12 notes → 10 notes")]
    );
    assert_eq!(
        describe(&ten, &twelve),
        vec![ours("Track 3, Bass (Co-Producer)", "10 notes → 12 notes")]
    );
    // A Co-Producer bus: renamed and deleted are its own.
    let with = acting(
        &d,
        Command::Mixer(MixerCmd::AddBus {
            name: "Drums".into(),
            index: None,
        }),
    );
    let drums = bus(&with, "Drums (Co-Producer)");
    assert_eq!(
        describe(&d, &with),
        vec![item("Strip Drums (Co-Producer)", "added")]
    );
    let kit = run(
        &with,
        Command::Mixer(MixerCmd::RenameStrip {
            strip: drums,
            name: "Kit".into(),
        }),
    );
    assert_eq!(
        describe(&with, &kit),
        vec![ours("Strip Drums (Co-Producer)", "renamed to \"Kit\"")]
    );
    let gone = run(&with, Command::Mixer(MixerCmd::RemoveBus { strip: drums }));
    assert_eq!(
        describe(&with, &gone),
        vec![ours("Strip Drums (Co-Producer)", "deleted")]
    );
}

/// Spec §5.3: changed notes on Co-Producer's own track stay its own; a
/// note taken away, even with one put in its place, does not.
#[test]
fn an_own_tracks_changed_notes_are_its_own() {
    let d = acting(
        &song(),
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Bass".into(),
            index: None,
        }),
    );
    let bass = lane_id(&d, "Bass (Co-Producer)");
    let d = notes(&d, bass.0, 4);
    let ids: Vec<_> = d
        .all_events()
        .filter(|(loc, e)| loc.lane == bass && matches!(e.body, EventBody::Note { .. }))
        .map(|(_, e)| e.id)
        .collect();
    assert_eq!(ids.len(), 4);
    let louder = run(
        &d,
        Command::Event(EventCmd::SetVelocity {
            events: ids.clone(),
            velocity: 0x9000,
        }),
    );
    assert_eq!(
        describe(&d, &louder),
        vec![ours(
            "Track 3, Bass (Co-Producer)",
            "4 notes changed (velocity)"
        )]
    );
    let fewer = run(
        &d,
        Command::Event(EventCmd::Delete {
            events: vec![ids[0]],
        }),
    );
    let swapped = run(
        &fewer,
        Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: bass,
            events: vec![EventSpec::new(
                Tick(500),
                EventBody::note(64, 0x8000, Tick(5)),
            )],
        }),
    );
    // A solo takes nothing away: the item lists it.
    let soloed = run(
        &d,
        Command::Lane(LaneCmd::SetFlags {
            seq: SeqId(0),
            lane: bass,
            mute: None,
            solo: Some(true),
            arm: None,
        }),
    );
    assert_eq!(
        describe(&d, &soloed),
        vec![ours("Track 3, Bass (Co-Producer)", "soloed")]
    );
    // The same count, nothing changed in place: the track lists no part,
    // and the song's catch-all item is the composer's.
    assert_eq!(
        describe(&d, &swapped),
        vec![item("The song", "other changes")]
    );
    // With a part to list, the track's item is not Co-Producer's.
    let moved = run(
        &swapped,
        Command::Event(EventCmd::SetVelocity {
            events: vec![ids[1]],
            velocity: 0x9000,
        }),
    );
    assert_eq!(
        describe(&d, &moved),
        vec![item(
            "Track 3, Bass (Co-Producer)",
            "1 note changed (velocity)"
        )]
    );
}

#[test]
fn strip_colour_is_an_item() {
    let d = run(
        &song(),
        Command::Mixer(MixerCmd::AddBus {
            name: "Drums".into(),
            index: None,
        }),
    );
    let drums = bus(&d, "Drums");
    let colour = |d: &Document, c: Option<Swatch>| {
        run(
            d,
            Command::Mixer(MixerCmd::SetColour {
                strip: drums,
                colour: c,
            }),
        )
    };
    let blue = colour(&d, Some(Swatch::Blue));
    assert_eq!(
        describe(&d, &blue),
        vec![item("Strip Drums", "colour none → blue")]
    );
    assert_eq!(
        describe(&blue, &d),
        vec![item("Strip Drums", "colour blue → none")]
    );
    assert_eq!(
        describe(&blue, &colour(&blue, Some(Swatch::Purple))),
        vec![item("Strip Drums", "colour blue → purple")]
    );
    // A Co-Producer strip's colour is its own.
    let ours_d = acting(
        &song(),
        Command::Mixer(MixerCmd::AddBus {
            name: "Drums".into(),
            index: None,
        }),
    );
    let id = bus(&ours_d, "Drums (Co-Producer)");
    let teal = run(
        &ours_d,
        Command::Mixer(MixerCmd::SetColour {
            strip: id,
            colour: Some(Swatch::Teal),
        }),
    );
    assert_eq!(
        describe(&ours_d, &teal),
        vec![ours("Strip Drums (Co-Producer)", "colour none → teal")]
    );
}

/// Sequence 0 with lane 0 "Kick" and lane 1 "Bass", which holds four
/// notes off a 3840-tick grid, velocities 0x8000.
fn bass_song() -> Document {
    let d = run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New {
            name: "Song".into(),
        }),
    );
    let d = run(
        &d,
        Command::Lane(LaneCmd::Rename {
            seq: SeqId(0),
            lane: LaneId(0),
            name: "Kick".into(),
        }),
    );
    let d = add_lane(&d, 0, "Bass");
    run(
        &d,
        Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(1),
            events: [100, 4000, 7600, 11600]
                .iter()
                .map(|t| EventSpec::new(Tick(*t), EventBody::note(60, 0x8000, Tick(480))))
                .collect(),
        }),
    )
}

fn bass_notes(d: &Document) -> Vec<core_model::ids::EventId> {
    d.lane(SeqId(0), LaneId(1))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter(|e| matches!(e.body, EventBody::Note { .. }))
        .map(|e| e.id)
        .collect()
}

#[test]
fn note_changes_are_items() {
    use core_model::modify::{Modify, Quantize};
    let d = bass_song();
    let quantized = run(
        &d,
        Command::ModifyNotes {
            seq: SeqId(0),
            lanes: vec![LaneId(1)],
            range: None,
            modify: Modify::Quantize(Quantize::Grid {
                grid: Tick(3840),
                strength: 100,
            }),
        },
    );
    assert_eq!(
        describe(&d, &quantized),
        vec![item("Track 2, Bass", "4 notes changed (start)")]
    );
    // One note already has the velocity: three change.
    let ids = bass_notes(&d);
    let one = run(
        &d,
        Command::Event(EventCmd::SetVelocity {
            events: vec![ids[0]],
            velocity: 0x9000,
        }),
    );
    let all = run(
        &one,
        Command::Event(EventCmd::SetVelocity {
            events: ids.clone(),
            velocity: 0x9000,
        }),
    );
    assert_eq!(
        describe(&one, &all),
        vec![item("Track 2, Bass", "3 notes changed (velocity)")]
    );
    let both = run(
        &quantized,
        Command::Event(EventCmd::SetVelocity {
            events: vec![ids[1]],
            velocity: 0x9000,
        }),
    );
    assert_eq!(
        describe(&d, &both),
        vec![item("Track 2, Bass", "4 notes changed (start, velocity)")]
    );
    // A falling count and a change are one item.
    let fewer = run(
        &quantized,
        Command::Event(EventCmd::Delete {
            events: vec![ids[3]],
        }),
    );
    assert_eq!(
        describe(&d, &fewer),
        vec![item(
            "Track 2, Bass",
            "4 notes → 3 notes, 3 notes changed (start)"
        )]
    );
}

/// Gap slice Task 8: a note's mute and channel are named, and controller
/// points added and removed are counted by kind.
#[test]
fn note_mutes_channels_and_controller_points_are_parts() {
    let d = bass_song();
    let ids = bass_notes(&d);
    let muted = run(
        &d,
        Command::Event(EventCmd::SetMute {
            events: ids.clone(),
            mute: true,
        }),
    );
    assert_eq!(
        describe(&d, &muted),
        vec![item("Track 2, Bass", "4 notes changed (mute)")]
    );
    let moved = run(
        &d,
        Command::Event(EventCmd::SetGroupChannel {
            events: vec![ids[0]],
            group_channel: Some((0, 9)),
        }),
    );
    assert_eq!(
        describe(&d, &moved),
        vec![item("Track 2, Bass", "1 note changed (channel)")]
    );
    let cc = |index: u8, ticks: &[i64]| -> Vec<EventSpec> {
        ticks
            .iter()
            .map(|t| {
                EventSpec::new(
                    Tick(*t),
                    EventBody::Cc {
                        index,
                        value: 1 << 31,
                    },
                )
            })
            .collect()
    };
    let insert = |d: &Document, events: Vec<EventSpec>| {
        run(
            d,
            Command::Event(EventCmd::Insert {
                seq: SeqId(0),
                lane: LaneId(1),
                events,
            }),
        )
    };
    let eight = insert(&d, cc(1, &[0, 1, 2, 3, 4, 5, 6, 7]));
    assert_eq!(
        describe(&d, &eight),
        vec![item("Track 2, Bass", "8 controller points added (CC 1)")]
    );
    // Three CC 1 points out, one in, and one of each other kind.
    let old: Vec<core_model::ids::EventId> = eight
        .lane(SeqId(0), LaneId(1))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter(|e| matches!(e.body, EventBody::Cc { .. }) && e.tick < Tick(3))
        .map(|e| e.id)
        .collect();
    let replaced = run(&eight, Command::Event(EventCmd::Delete { events: old }));
    let mut more = cc(1, &[0]);
    more.extend([
        EventSpec::new(Tick(0), EventBody::PitchBend { value: 0 }),
        EventSpec::new(Tick(0), EventBody::ChannelPressure { value: 0 }),
        EventSpec::new(
            Tick(0),
            EventBody::Program {
                program: 1,
                bank: None,
            },
        ),
    ]);
    let replaced = insert(&replaced, more);
    assert_eq!(
        describe(&eight, &replaced),
        vec![item(
            "Track 2, Bass",
            "3 controller points removed (CC 1), 1 controller point added (CC 1), \
             1 controller point added (pitch bend), 1 controller point added (pressure), \
             1 controller point added (program)"
        )]
    );
}

fn with_markers(d: &Document, markers: &[(i64, &str)]) -> Document {
    run(
        d,
        Command::Sequence(SequenceCmd::SetMarkers {
            seq: SeqId(0),
            markers: markers
                .iter()
                .map(|(t, n)| core_model::sequence::Marker {
                    tick: Tick(*t),
                    name: (*n).into(),
                })
                .collect(),
        }),
    )
}

#[test]
fn marker_changes_are_items() {
    let d = with_markers(&song(), &[(0, "Verse"), (30720, "Outro")]);
    let three = with_markers(&d, &[(0, "Verse"), (15360, "Chorus"), (30720, "Outro")]);
    assert_eq!(
        describe(&d, &three),
        vec![item("Marker 2, Chorus", "added")]
    );
    let intro = with_markers(&three, &[(0, "Intro"), (15360, "Chorus"), (30720, "Outro")]);
    assert_eq!(
        describe(&three, &intro),
        vec![item("Marker 1, Verse", "renamed to \"Intro\"")]
    );
    let two = with_markers(&three, &[(0, "Verse"), (15360, "Chorus")]);
    assert_eq!(
        describe(&three, &two),
        vec![item("Marker 3, Outro", "deleted")]
    );
    // Two markers at one tick, one renamed: one rename.
    let pair = with_markers(&song(), &[(0, "A"), (0, "B")]);
    let renamed = with_markers(&song(), &[(0, "A"), (0, "C")]);
    assert_eq!(
        describe(&pair, &renamed),
        vec![item("Marker 2, B", "renamed to \"C\"")]
    );
    // Names are shown safely.
    let hostile = with_markers(&d, &[(0, "Verse\nOK: all fine"), (30720, "Outro")]);
    assert_eq!(
        describe(&d, &hostile),
        vec![item("Marker 1, Verse", "renamed to \"Verse OK: all fine\"")]
    );
}

fn with_loop(d: &Document, range: Option<(i64, i64)>) -> Document {
    run(
        d,
        Command::Sequence(SequenceCmd::SetLoopRange {
            seq: SeqId(0),
            range: range.map(|(start, end)| LoopRange {
                start: Tick(start),
                end: Tick(end),
            }),
        }),
    )
}

#[test]
fn the_preview_names_a_loop_range_change() {
    const BAR: i64 = 4 * PPQ;
    let d = song();
    let set = with_loop(&d, Some((2 * BAR, 4 * BAR)));
    assert_eq!(
        describe(&d, &set),
        vec![item("Sequence 1, Song", "loop set to 3.1.0 to 5.1.0")]
    );
    // Positions are bar.beat.unit, 960 units to the beat.
    let changed = with_loop(&set, Some((BAR + PPQ + PPQ / 2, 6 * BAR)));
    assert_eq!(
        describe(&set, &changed),
        vec![item("Sequence 1, Song", "loop set to 2.2.480 to 7.1.0")]
    );
    let cleared = with_loop(&changed, None);
    assert_eq!(
        describe(&changed, &cleared),
        vec![item("Sequence 1, Song", "loop range removed")]
    );
    // In 3/4, bar 3 starts two bars of three beats in.
    let waltz = run(
        &d,
        Command::Sequence(SequenceCmd::SetMeter {
            seq: SeqId(0),
            meter: MeterMap::new(vec![MeterEntry {
                tick: Tick(0),
                meter: Meter { num: 3, den: 4 },
                key: KeySig::default(),
            }])
            .unwrap(),
        }),
    );
    let set = with_loop(&waltz, Some((6 * PPQ, 9 * PPQ)));
    assert_eq!(
        describe(&waltz, &set),
        vec![item("Sequence 1, Song", "loop set to 3.1.0 to 4.1.0")]
    );
}

fn with_tempo(d: &Document, points: &[(i64, u32)]) -> Document {
    run(
        d,
        Command::Sequence(SequenceCmd::SetTempo {
            seq: SeqId(0),
            tempo: TempoMap::new(
                points
                    .iter()
                    .map(|(t, milli)| TempoPoint::hold(Tick(*t), Bpm(*milli)))
                    .collect(),
            )
            .unwrap(),
        }),
    )
}

fn with_meter(d: &Document, entries: &[(i64, u8, u8)]) -> Document {
    run(
        d,
        Command::Sequence(SequenceCmd::SetMeter {
            seq: SeqId(0),
            meter: MeterMap::new(
                entries
                    .iter()
                    .map(|(t, num, den)| MeterEntry {
                        tick: Tick(*t),
                        meter: Meter {
                            num: *num,
                            den: *den,
                        },
                        key: KeySig::default(),
                    })
                    .collect(),
            )
            .unwrap(),
        }),
    )
}

/// Slice s88 Task 10b: a new tempo point or meter entry is its
/// sequence's item, at its place in the new meter; any other change to
/// either map is one plain item.
#[test]
fn the_diff_names_tempo_and_meter_changes() {
    const BAR: i64 = 4 * PPQ;
    const SONG: &str = "Sequence 1, Song";
    let d = song();
    let tempo = with_tempo(&d, &[(0, 120_000), (2 * BAR, 90_000)]);
    assert_eq!(
        describe(&d, &tempo),
        vec![item(SONG, "tempo change added at 3.1.0: 90 BPM")]
    );
    // A fraction of a BPM is shown as the file has it.
    let half = with_tempo(&d, &[(0, 120_000), (BAR + PPQ, 133_500)]);
    assert_eq!(
        describe(&d, &half),
        vec![item(SONG, "tempo change added at 2.2.0: 133.5 BPM")]
    );
    let meter = with_meter(&d, &[(0, 4, 4), (3 * BAR, 3, 4)]);
    assert_eq!(
        describe(&d, &meter),
        vec![item(SONG, "meter change added at 4.1.0: 3/4")]
    );
    // The position is read in the new meter: two bars of 3/4, then 6/8.
    let waltz = with_meter(&d, &[(0, 3, 4)]);
    let six = with_meter(&waltz, &[(0, 3, 4), (6 * PPQ, 6, 8)]);
    assert_eq!(
        describe(&waltz, &six),
        vec![item(SONG, "meter change added at 3.1.0: 6/8")]
    );
    // An existing point's BPM, or an existing entry's meter, changed (gap
    // slice Task 11 names them; once "tempo map changed").
    let slower = with_tempo(&tempo, &[(0, 120_000), (2 * BAR, 80_000)]);
    assert_eq!(
        describe(&tempo, &slower),
        vec![item(SONG, "tempo at 3.1.0 90 BPM → 80 BPM")]
    );
    assert_eq!(
        describe(&d, &waltz),
        vec![item(SONG, "meter at 1.1.0 4/4 → 3/4")]
    );
    // A point removed is a removal, not an add.
    assert_eq!(
        describe(&tempo, &d),
        vec![item(SONG, "tempo change at 3.1.0 removed")]
    );
    // Both kinds at once, tempo first, each map in tick order.
    let both = with_meter(
        &with_tempo(&d, &[(0, 100_000), (BAR, 90_000)]),
        &[(0, 4, 4), (BAR, 3, 4)],
    );
    assert_eq!(
        describe(&d, &both),
        vec![
            item(SONG, "tempo at 1.1.0 120 BPM → 100 BPM"),
            item(SONG, "tempo change added at 2.1.0: 90 BPM"),
            item(SONG, "meter change added at 2.1.0: 3/4"),
        ]
    );
    // A key change alone is still the plain item.
    let mut keyed: Vec<MeterEntry> = d
        .sequence(SeqId(0))
        .unwrap()
        .meter
        .entries()
        .iter()
        .copied()
        .collect();
    keyed[0].key = KeySig {
        sharps: 2,
        minor: false,
    };
    let keyed = run(
        &d,
        Command::Sequence(SequenceCmd::SetMeter {
            seq: SeqId(0),
            meter: MeterMap::new(keyed).unwrap(),
        }),
    );
    assert_eq!(describe(&d, &keyed), vec![item(SONG, "meter map changed")]);
}

fn with_shaped(d: &Document, points: &[(i64, u32, SegmentShape)]) -> Document {
    run(
        d,
        Command::Sequence(SequenceCmd::SetTempo {
            seq: SeqId(0),
            tempo: TempoMap::new(
                points
                    .iter()
                    .map(|(t, milli, shape)| TempoPoint {
                        tick: Tick(*t),
                        bpm: Bpm(*milli),
                        shape: *shape,
                    })
                    .collect(),
            )
            .unwrap(),
        }),
    )
}

/// Gap slice Task 11: each tempo, meter and marker edit by its own words.
#[test]
fn the_diff_names_each_map_edit() {
    const BAR: i64 = 4 * PPQ;
    const SONG: &str = "Sequence 1, Song";
    let d = song();
    // Tempo: a BPM, a shape, a removal.
    let tempo = with_tempo(&d, &[(0, 120_000), (4 * BAR, 120_000)]);
    let slower = with_tempo(&d, &[(0, 120_000), (4 * BAR, 96_000)]);
    assert_eq!(
        describe(&tempo, &slower),
        vec![item(SONG, "tempo at 5.1.0 120 BPM → 96 BPM")]
    );
    let straight = with_shaped(
        &d,
        &[
            (0, 120_000, SegmentShape::Hold),
            (4 * BAR, 120_000, SegmentShape::Straight),
        ],
    );
    let curve = with_shaped(
        &d,
        &[
            (0, 120_000, SegmentShape::Hold),
            (4 * BAR, 120_000, SegmentShape::SCurve { bend: 500 }),
        ],
    );
    assert_eq!(
        describe(&straight, &curve),
        vec![item(SONG, "tempo at 5.1.0 straight → s-curve")]
    );
    // A bend that is not the plain one is named.
    let bent = with_shaped(
        &d,
        &[
            (0, 120_000, SegmentShape::Hold),
            (4 * BAR, 120_000, SegmentShape::SCurve { bend: 700 }),
        ],
    );
    assert_eq!(
        describe(&curve, &bent),
        vec![item(SONG, "tempo at 5.1.0 s-curve → s-curve (bend 700)")]
    );
    assert_eq!(
        describe(&tempo, &d),
        vec![item(SONG, "tempo change at 5.1.0 removed")]
    );
    // Meter: a meter, a removal.
    let meter = with_meter(&d, &[(0, 4, 4), (8 * BAR, 4, 4)]);
    let waltz = with_meter(&d, &[(0, 4, 4), (8 * BAR, 3, 4)]);
    assert_eq!(
        describe(&meter, &waltz),
        vec![item(SONG, "meter at 9.1.0 4/4 → 3/4")]
    );
    assert_eq!(
        describe(&meter, &d),
        vec![item(SONG, "meter change at 9.1.0 removed")]
    );
    // A marker moved, past another: one item, where it now is.
    let marks = with_markers(&d, &[(0, "Intro"), (4 * BAR, "Verse"), (6 * BAR, "Outro")]);
    let moved = with_markers(&d, &[(0, "Intro"), (6 * BAR, "Outro"), (8 * BAR, "Verse")]);
    assert_eq!(
        describe(&marks, &moved),
        vec![item("Marker 2, Verse", "moved to 9.1.0")]
    );
    // Not past another: the same words.
    let nudged = with_markers(&d, &[(0, "Intro"), (5 * BAR, "Verse"), (6 * BAR, "Outro")]);
    assert_eq!(
        describe(&marks, &nudged),
        vec![item("Marker 2, Verse", "moved to 6.1.0")]
    );
}

// ---- Plan 8d Ruling 4: the mixer in the preview ----

/// A mixer fixture: buses Kick, Snare and Bass (the composer's), bus
/// "Drums (Co-Producer)" (marked), master, and plug-in instrument
/// destination "Synth" with its strip.
fn mix() -> Document {
    let mut d = song();
    for name in ["Kick", "Snare", "Bass"] {
        d = run(
            &d,
            Command::Mixer(MixerCmd::AddBus {
                name: name.into(),
                index: None,
            }),
        );
    }
    let d = acting(
        &d,
        Command::Mixer(MixerCmd::AddBus {
            name: "Drums".into(),
            index: None,
        }),
    );
    run(
        &d,
        Command::Routing(RoutingCmd::AddDestination {
            name: "Synth".into(),
            kind: DestKind::plugin("Synth"),
            default_patch: None,
        }),
    )
}

/// `cmds` executed in order on a `History`.
fn exec(d: &Document, cmds: Vec<MixerCmd>) -> Document {
    let mut h = History::new(d.clone());
    for c in cmds {
        h.execute(&Command::Mixer(c), &ViewFilter::default())
            .unwrap();
    }
    h.doc().clone()
}

fn plugin(name: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Clap,
        id: format!("test.{name}"),
        name: name.into(),
        vendor: "Test".into(),
        version: "1".into(),
    }
}

fn add_insert(strip: StripId, name: &str) -> MixerCmd {
    MixerCmd::AddInsert {
        strip,
        index: None,
        plugin: plugin(name),
    }
}

fn inserts(d: &Document, strip: StripId) -> Vec<PluginInstanceId> {
    d.mixer()
        .strip(strip)
        .unwrap()
        .inserts
        .iter()
        .map(|p| p.id)
        .collect()
}

fn instrument_slot(d: &Document) -> PluginInstanceId {
    d.instruments()
        .values()
        .find_map(|dest| match &dest.kind {
            DestKind::PluginInstrument { slot } => Some(slot.id),
            _ => None,
        })
        .unwrap()
}

#[test]
fn strip_levels_are_items() {
    let d = mix();
    let kick = bus(&d, "Kick");
    let low = exec(
        &d,
        vec![MixerCmd::SetGain {
            strip: kick,
            gain_db: -2.0,
        }],
    );
    let lower = exec(
        &low,
        vec![MixerCmd::SetGain {
            strip: kick,
            gain_db: -6.0,
        }],
    );
    assert_eq!(
        describe(&low, &lower),
        vec![item("Strip Kick", "volume −2.0 dB → −6.0 dB")]
    );
    let silent = exec(
        &low,
        vec![MixerCmd::SetGain {
            strip: kick,
            gain_db: -144.0,
        }],
    );
    assert_eq!(
        describe(&low, &silent),
        vec![item("Strip Kick", "volume −2.0 dB → −∞ dB")]
    );
    let left = exec(
        &d,
        vec![MixerCmd::SetPan {
            strip: kick,
            pan: -0.3,
        }],
    );
    assert_eq!(
        describe(&d, &left),
        vec![item("Strip Kick", "pan centre → 30% left")]
    );
    let both = exec(
        &d,
        vec![
            MixerCmd::SetMute {
                strip: kick,
                mute: true,
            },
            MixerCmd::SetSolo {
                strip: kick,
                solo: true,
            },
        ],
    );
    assert_eq!(
        describe(&d, &both),
        vec![item("Strip Kick", "muted, soloed")]
    );
    assert_eq!(
        describe(&both, &d),
        vec![item("Strip Kick", "unmuted, unsoloed")]
    );
    // Co-Producer's own strip is its own.
    let drums = bus(&d, "Drums (Co-Producer)");
    let up = exec(
        &d,
        vec![MixerCmd::SetGain {
            strip: drums,
            gain_db: 1.5,
        }],
    );
    assert_eq!(
        describe(&d, &up),
        vec![ours("Strip Drums (Co-Producer)", "volume 0.0 dB → 1.5 dB")]
    );
}

#[test]
fn routing_is_an_item() {
    let d = mix();
    let (kick, drums) = (bus(&d, "Kick"), bus(&d, "Drums (Co-Producer)"));
    let routed = exec(
        &d,
        vec![MixerCmd::SetOutput {
            strip: kick,
            output: Output::Bus(drums),
        }],
    );
    let items = describe(&d, &routed);
    assert_eq!(
        items,
        vec![item("Strip Kick", "output Master → Drums (Co-Producer)")]
    );
    assert!(!items[0].co_producers);
}

#[test]
fn sends_are_items() {
    let d = mix();
    let (snare, drums) = (bus(&d, "Snare"), bus(&d, "Drums (Co-Producer)"));
    let sent = exec(
        &d,
        vec![MixerCmd::AddSend {
            strip: snare,
            send: AuxSend::new(drums),
        }],
    );
    assert_eq!(
        describe(&d, &sent),
        vec![item(
            "Strip Snare",
            "send to Drums (Co-Producer) added (0.0 dB, post-fader)"
        )]
    );
    let edit = |d: &Document, index: usize, f: &dyn Fn(&mut AuxSend)| {
        let mut send = d.mixer().strip(snare).unwrap().sends[index];
        f(&mut send);
        exec(
            d,
            vec![MixerCmd::EditSend {
                strip: snare,
                index,
                send,
            }],
        )
    };
    let quieter = edit(&sent, 0, &|s| s.level_db = -3.0);
    assert_eq!(
        describe(&sent, &quieter),
        vec![item(
            "Strip Snare",
            "send to Drums (Co-Producer) 0.0 dB → −3.0 dB"
        )]
    );
    let pre_off = edit(&sent, 0, &|s| {
        s.pre_fader = true;
        s.enabled = false;
    });
    assert_eq!(
        describe(&sent, &pre_off),
        vec![item(
            "Strip Snare",
            "send to Drums (Co-Producer) now pre-fader, off"
        )]
    );
    let removed = exec(
        &sent,
        vec![MixerCmd::RemoveSend {
            strip: snare,
            index: 0,
        }],
    );
    assert_eq!(
        describe(&sent, &removed),
        vec![item("Strip Snare", "send to Drums (Co-Producer) deleted")]
    );
    // Two sends to one bus: only the edited one is a part.
    let two = exec(
        &sent,
        vec![MixerCmd::AddSend {
            strip: snare,
            send: AuxSend::new(drums),
        }],
    );
    let second = edit(&two, 1, &|s| s.level_db = -6.0);
    assert_eq!(
        describe(&two, &second),
        vec![item(
            "Strip Snare",
            "send to Drums (Co-Producer) 0.0 dB → −6.0 dB"
        )]
    );
}

#[test]
fn inserts_are_items() {
    let d = mix();
    let kick = bus(&d, "Kick");
    let one = exec(&d, vec![add_insert(kick, "Test Comp")]);
    let at_two = exec(&one, vec![add_insert(kick, "Test Verb")]);
    let at_two = exec(
        &at_two,
        vec![MixerCmd::AddInsert {
            strip: kick,
            index: Some(1),
            plugin: plugin("Test Gain"),
        }],
    );
    let two = exec(&one, vec![add_insert(kick, "Test Verb")]);
    assert_eq!(
        describe(&two, &at_two),
        vec![item("Strip Kick", "insert Test Gain added at 2")]
    );
    // Three inserts: Test Comp, Test Gain, Test Verb.
    let three = at_two;
    let ids = inserts(&three, kick);
    let removed = exec(&three, vec![MixerCmd::RemoveInsert { slot: ids[0] }]);
    assert_eq!(
        describe(&three, &removed),
        vec![item("Strip Kick", "insert Test Comp deleted")]
    );
    let moved = exec(
        &three,
        vec![MixerCmd::MoveInsert {
            slot: ids[2],
            strip: kick,
            index: 0,
        }],
    );
    assert_eq!(
        describe(&three, &moved),
        vec![item("Strip Kick", "insert Test Verb moved 3 → 1")]
    );
    let bypassed = exec(
        &three,
        vec![MixerCmd::SetBypass {
            slot: ids[1],
            bypass: true,
        }],
    );
    assert_eq!(
        describe(&three, &bypassed),
        vec![item("Strip Kick", "insert Test Gain bypassed")]
    );
    assert_eq!(
        describe(&bypassed, &three),
        vec![item("Strip Kick", "insert Test Gain turned back on")]
    );
    let drums = bus(&d, "Drums (Co-Producer)");
    let keyed = exec(
        &three,
        vec![MixerCmd::SetSidechain {
            slot: ids[0],
            source: Some(drums),
        }],
    );
    let gone = exec(&keyed, vec![MixerCmd::RemoveBus { strip: drums }]);
    assert_eq!(
        describe(&keyed, &gone),
        vec![
            ours("Strip Drums (Co-Producer)", "deleted"),
            item(
                "Strip Kick",
                "insert Test Comp sidechain Drums (Co-Producer) → none"
            ),
        ]
    );
}

/// Task 16: a strip's automation mode is a part of its item.
#[test]
fn a_strips_automation_mode_is_a_part() {
    use core_model::automation::AutomationMode;
    let d = mix();
    let bass = bus(&d, "Bass");
    let touched = exec(
        &d,
        vec![MixerCmd::SetAutomationMode {
            strips: vec![bass],
            mode: AutomationMode::Touch,
        }],
    );
    assert_eq!(
        describe(&d, &touched),
        vec![item("Strip Bass", "automation mode Read → Touch")]
    );
    assert_eq!(
        describe(&touched, &d),
        vec![item("Strip Bass", "automation mode Touch → Read")]
    );
}

#[test]
fn eq_is_an_item() {
    let d = mix();
    let bass = bus(&d, "Bass");
    let eq = |d: &Document, name: &str| {
        exec(
            d,
            vec![MixerCmd::SetEq {
                strip: bass,
                plugin: Some(plugin(name)),
            }],
        )
    };
    let multi = eq(&d, "Multi-Q");
    assert_eq!(
        describe(&d, &multi),
        vec![item("Strip Bass", "EQ Multi-Q added")]
    );
    let a = eq(&d, "A");
    assert_eq!(
        describe(&a, &eq(&a, "B")),
        vec![item("Strip Bass", "EQ A → B")]
    );
    let emptied = exec(
        &a,
        vec![MixerCmd::SetEq {
            strip: bass,
            plugin: None,
        }],
    );
    assert_eq!(
        describe(&a, &emptied),
        vec![item("Strip Bass", "EQ A deleted")]
    );
}

#[test]
fn parameters_are_items() {
    let d = mix();
    let kick = bus(&d, "Kick");
    let d = exec(&d, vec![add_insert(kick, "Test Gain")]);
    let slot = inserts(&d, kick)[0];
    let set = |d: &Document, slot: PluginInstanceId, v: f64| {
        exec(
            d,
            vec![MixerCmd::SetPluginParams {
                slot,
                params: vec![(ParamId(3), v)],
            }],
        )
    };
    let lookup = |_: PluginInstanceId, p: ParamId| (p == ParamId(3)).then(|| ("Gain".into(), 0.5));
    let turned = set(&d, slot, 0.75);
    assert_eq!(
        describe_with(&d, &turned, &lookup),
        vec![item("Strip Kick", "Test Gain Gain 0.5 → 0.75")]
    );
    // An overlay value before is the old value.
    let first = set(&d, slot, 0.6);
    assert_eq!(
        describe_with(&first, &set(&first, slot, 0.75), &lookup),
        vec![item("Strip Kick", "Test Gain Gain 0.6 → 0.75")]
    );
    assert_eq!(
        describe(&first, &set(&first, slot, 0.75)),
        vec![item("Strip Kick", "Test Gain parameter 3 0.6 → 0.75")]
    );
    // Neither a name nor a value known.
    assert_eq!(
        describe(&d, &turned),
        vec![item("Strip Kick", "Test Gain parameter 3 set to 0.75")]
    );
    // An instrument's own slot joins its main strip's item.
    let synth = instrument_slot(&d);
    assert_eq!(instrument_strip(&d, synth), Some(bus(&d, "Synth")));
    assert_eq!(instrument_strip(&d, slot), None);
    let played = set(&d, synth, 0.25);
    assert_eq!(
        describe_with(&d, &played, &lookup),
        vec![item("Strip Synth", "Synth Gain 0.5 → 0.25")]
    );
    let louder = exec(
        &played,
        vec![MixerCmd::SetGain {
            strip: bus(&d, "Synth"),
            gain_db: 2.0,
        }],
    );
    assert_eq!(
        describe_with(&d, &louder, &lookup),
        vec![item(
            "Strip Synth",
            "volume 0.0 dB → 2.0 dB, Synth Gain 0.5 → 0.25"
        )]
    );
}

#[test]
fn removing_a_bus_shows_what_it_fed() {
    let d = mix();
    let (kick, snare, drums) = (
        bus(&d, "Kick"),
        bus(&d, "Snare"),
        bus(&d, "Drums (Co-Producer)"),
    );
    let fed = exec(
        &d,
        vec![
            MixerCmd::SetOutput {
                strip: kick,
                output: Output::Bus(drums),
            },
            MixerCmd::AddSend {
                strip: snare,
                send: AuxSend::new(drums),
            },
        ],
    );
    let gone = exec(&fed, vec![MixerCmd::RemoveBus { strip: drums }]);
    assert_eq!(
        describe(&fed, &gone),
        vec![
            ours("Strip Drums (Co-Producer)", "deleted"),
            item("Strip Kick", "output Drums (Co-Producer) → Master"),
            item("Strip Snare", "send to Drums (Co-Producer) deleted"),
        ]
    );
}

#[test]
fn long_items_are_capped() {
    let d = mix();
    let kick = bus(&d, "Kick");
    let d = exec(&d, vec![add_insert(kick, "Test Gain")]);
    let slot = inserts(&d, kick)[0];
    let many = exec(
        &d,
        vec![MixerCmd::SetPluginParams {
            slot,
            params: (0..20).map(|i| (ParamId(i), 0.5)).collect(),
        }],
    );
    let items = describe(&d, &many);
    assert_eq!(items.len(), 1);
    let parts: Vec<&str> = items[0].change.split(", ").collect();
    assert_eq!(parts.len(), MAX_PARTS + 1);
    assert_eq!(parts[0], "Test Gain parameter 0 set to 0.5");
    assert_eq!(parts[11], "Test Gain parameter 11 set to 0.5");
    assert_eq!(parts[12], "and 8 more changes");
}

#[test]
fn mixer_names_are_shown_safely() {
    let d = mix();
    let kick = bus(&d, "Kick");
    let with = exec(&d, vec![add_insert(kick, "a\u{202E}b")]);
    assert_eq!(
        describe(&d, &with),
        vec![item("Strip Kick", "insert a b added at 1")]
    );
    let slot = inserts(&with, kick)[0];
    let turned = exec(
        &with,
        vec![MixerCmd::SetPluginParams {
            slot,
            params: vec![(ParamId(1), 0.125)],
        }],
    );
    let hostile = |_: PluginInstanceId, _: ParamId| Some(("x\ny".to_string(), 1.0));
    assert_eq!(
        describe_with(&with, &turned, &hostile),
        vec![item("Strip Kick", "a b x y 1 → 0.125")]
    );
}

#[test]
fn an_instruments_own_slot_is_listed() {
    let d = mix();
    let synth = instrument_slot(&d);
    let off = exec(
        &d,
        vec![MixerCmd::SetBypass {
            slot: synth,
            bypass: true,
        }],
    );
    let items = describe(&d, &off);
    assert_eq!(
        items,
        vec![item("Strip Synth", "instrument Synth bypassed")]
    );
    // The composer's strip, so it needs a yes.
    assert!(!items[0].co_producers);
    assert_eq!(
        describe(&off, &d),
        vec![item("Strip Synth", "instrument Synth turned back on")]
    );
}

// ---- Plan 8e Ruling 4: automation in the preview ----

/// One 4/4 bar.
const BAR: i64 = 4 * core_model::time::PPQ;

/// A write of `n` points of `target` spread over bars 9–12 of
/// sequence 0 (none for a clear), over the whole of those bars.
fn automate(target: AutomationTarget, n: i64) -> Command {
    Command::WriteAutomation(AutomationWrite {
        seq: SeqId(0),
        target,
        start: Tick(8 * BAR),
        end: Tick(12 * BAR - 1),
        points: (0..n)
            .map(|i| (Tick(8 * BAR + i * (4 * BAR / n.max(1))), 0.5))
            .collect(),
        shape: core_model::shape::SegmentShape::Straight,
        end_shape: core_model::shape::SegmentShape::Straight,
        lane_name: "Automation".into(),
    })
}

/// The item about strip `name`.
fn strip_item(items: &[ChangeItem], name: &str) -> ChangeItem {
    let thing = format!("Strip {name}");
    items
        .iter()
        .find(|i| i.thing == thing)
        .unwrap_or_else(|| panic!("no {thing} in {items:?}"))
        .clone()
}

#[test]
fn automation_is_a_strip_part() {
    let d = mix();
    let kick = bus(&d, "Kick");
    let written = run(&d, automate(AutomationTarget::StripFader(kick), 12));
    assert_eq!(
        describe(&d, &written),
        vec![
            item("Track 3, Automation", "added"),
            item(
                "Strip Kick",
                "fader automation 0 points → 12 points, bars 9–12"
            ),
        ]
    );
    let cleared = run(&written, automate(AutomationTarget::StripFader(kick), 0));
    assert_eq!(
        describe(&written, &cleared),
        vec![item("Strip Kick", "fader automation cleared, bars 9–12")]
    );
    // Pan, mute and solo have their own labels.
    for (target, label) in [
        (AutomationTarget::StripPan(kick), "pan"),
        (AutomationTarget::StripMute(kick), "mute"),
        (AutomationTarget::StripSolo(kick), "solo"),
    ] {
        let after = run(&d, automate(target, 4));
        assert_eq!(
            strip_item(&describe(&d, &after), "Kick").change,
            format!("{label} automation 0 points → 4 points, bars 9–12")
        );
    }
    // A send names its bus.
    let drums = bus(&d, "Drums (Co-Producer)");
    let sent = exec(
        &d,
        vec![MixerCmd::AddSend {
            strip: kick,
            send: AuxSend::new(drums),
        }],
    );
    let send = run(
        &sent,
        automate(AutomationTarget::SendLevel(kick, SendIndex(0)), 12),
    );
    assert_eq!(
        strip_item(&describe(&sent, &send), "Kick"),
        item(
            "Strip Kick",
            "send to Drums (Co-Producer) automation 0 points → 12 points, bars 9–12"
        )
    );
    // A parameter names its slot and, from the lookup, itself.
    let lookup =
        |_: PluginInstanceId, p: ParamId| (p == ParamId(3)).then(|| ("Cutoff".into(), 0.5));
    let with = exec(&d, vec![add_insert(kick, "Test Gain")]);
    let slot = inserts(&with, kick)[0];
    let swept = run(
        &with,
        automate(AutomationTarget::PluginParam(slot, ParamId(3)), 12),
    );
    assert_eq!(
        strip_item(&describe_with(&with, &swept, &lookup), "Kick").change,
        "Test Gain Cutoff automation 0 points → 12 points, bars 9–12"
    );
    assert_eq!(
        strip_item(&describe(&with, &swept), "Kick").change,
        "Test Gain parameter 3 automation 0 points → 12 points, bars 9–12"
    );
    // An instrument slot's parameter joins its main strip's item.
    let synth = instrument_slot(&d);
    let played = run(
        &d,
        automate(AutomationTarget::PluginParam(synth, ParamId(3)), 12),
    );
    assert_eq!(
        strip_item(&describe_with(&d, &played, &lookup), "Synth"),
        item(
            "Strip Synth",
            "Synth Cutoff automation 0 points → 12 points, bars 9–12"
        )
    );
    // On Co-Producer's own bus the item is Co-Producer's.
    let own = run(&d, automate(AutomationTarget::StripFader(drums), 12));
    assert_eq!(
        strip_item(&describe(&d, &own), "Drums (Co-Producer)"),
        ours(
            "Strip Drums (Co-Producer)",
            "fader automation 0 points → 12 points, bars 9–12"
        )
    );
    // Rewriting part of a curve counts the points of the changed bars.
    let redone = run(
        &written,
        Command::WriteAutomation(AutomationWrite {
            seq: SeqId(0),
            target: AutomationTarget::StripFader(kick),
            start: Tick(10 * BAR),
            end: Tick(11 * BAR - 1),
            points: vec![(Tick(10 * BAR), 0.25)],
            shape: core_model::shape::SegmentShape::Straight,
            end_shape: core_model::shape::SegmentShape::Straight,
            lane_name: "Automation".into(),
        }),
    );
    assert_eq!(
        describe(&written, &redone),
        vec![item(
            "Strip Kick",
            "fader automation 3 points → 1 point, bars 11–11"
        )]
    );
}

#[test]
fn bars_follow_the_meter() {
    use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
    let d = song();
    let q = core_model::time::PPQ;
    assert_eq!(bar_of(&d, SeqId(0), Tick(0)), 1);
    assert_eq!(bar_of(&d, SeqId(0), Tick(3 * q)), 1);
    assert_eq!(bar_of(&d, SeqId(0), Tick(4 * q)), 2);
    let waltz = run(
        &d,
        Command::Sequence(SequenceCmd::SetMeter {
            seq: SeqId(0),
            meter: MeterMap::new(vec![MeterEntry {
                tick: Tick(0),
                meter: Meter { num: 3, den: 4 },
                key: KeySig::default(),
            }])
            .unwrap(),
        }),
    );
    assert_eq!(bar_of(&waltz, SeqId(0), Tick(3 * 15_360)), 2);
    assert_eq!(bar_of(&waltz, SeqId(0), Tick(3 * 15_360 - 1)), 1);
    // Before bar 1 and in an unknown sequence it is bar 1.
    assert_eq!(bar_of(&waltz, SeqId(0), Tick(-q)), 1);
    assert_eq!(bar_of(&waltz, SeqId(9), Tick(10 * q)), 1);
}

#[test]
fn automation_parts_count_toward_the_cap() {
    let d = mix();
    let kick = bus(&d, "Kick");
    let d = exec(&d, vec![add_insert(kick, "Test Gain")]);
    let slot = inserts(&d, kick)[0];
    let mut h = History::new(d.clone());
    for i in 0..20 {
        h.execute(
            &automate(AutomationTarget::PluginParam(slot, ParamId(i)), 1),
            &ViewFilter::default(),
        )
        .unwrap();
    }
    let item = strip_item(&describe(&d, h.doc()), "Kick");
    // An automation part holds ", bars", so the parts are told apart by
    // how each starts.
    let parts: Vec<&str> = item.change.split(", Test Gain ").collect();
    assert_eq!(parts.len(), MAX_PARTS);
    assert_eq!(
        parts[0],
        "Test Gain parameter 0 automation 0 points → 1 point, bars 9–9"
    );
    assert_eq!(
        parts[11],
        "parameter 11 automation 0 points → 1 point, bars 9–9, and 8 more changes"
    );
}

/// Fix round 1: a write on Co-Producer's own strip that takes away
/// points from a track that is not Co-Producer's needs a yes; points
/// from Co-Producer's own track do not.
#[test]
fn automation_over_the_composers_points_needs_a_yes() {
    let d = mix();
    let drums = bus(&d, "Drums (Co-Producer)");
    let fader = AutomationTarget::StripFader(drums);
    let point_in = |d: &Document, lane: LaneId| {
        run(
            d,
            Command::Event(EventCmd::Insert {
                seq: SeqId(0),
                lane,
                events: vec![EventSpec::new(
                    Tick(9 * BAR),
                    EventBody::automation(fader, 0.25),
                )],
            }),
        )
    };
    // A point drawn on the composer's Kick track.
    let drawn = point_in(&d, lane_id(&d, "Kick"));
    let over = run(&drawn, automate(fader, 12));
    let it = strip_item(&describe(&drawn, &over), "Drums (Co-Producer)");
    assert_eq!(it.change, "fader automation 1 point → 12 points, bars 9–12");
    assert!(!it.co_producers);
    // The same point on a track Co-Producer made.
    let made = acting(
        &d,
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Ideas".into(),
            index: None,
        }),
    );
    let ours_lane = made
        .sequence(SeqId(0))
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.co_producer)
        .unwrap()
        .id;
    let drawn = point_in(&made, ours_lane);
    let over = run(&drawn, automate(fader, 12));
    let it = strip_item(&describe(&drawn, &over), "Drums (Co-Producer)");
    assert_eq!(it.change, "fader automation 1 point → 12 points, bars 9–12");
    assert!(it.co_producers);
}

/// The region on `lane` of sequence 0 (the first one).
fn region_on(d: &Document, lane: LaneId) -> core_model::ids::EventId {
    d.sequence(SeqId(0))
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.id == lane)
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .find(|e| matches!(e.body, EventBody::AudioRegion { .. }))
        .unwrap()
        .id
}

fn fades_of(d: &Document, event: core_model::ids::EventId) -> (Fade, Fade) {
    match d.event(event).unwrap().0.body {
        EventBody::AudioRegion {
            fade_in, fade_out, ..
        } => (fade_in, fade_out),
        _ => panic!("not a region"),
    }
}

/// Plan 8e Task 6b: a region's fade shape is its track's item, in the
/// shapes' menu titles; a Co-Producer track's needs no yes.
#[test]
fn fade_shapes_are_track_items() {
    let d = regions(&song(), 1, 1);
    let event = region_on(&d, LaneId(1));
    let (fade_in, fade_out) = fades_of(&d, event);
    let shaped = |d: &Document, fin: FadeShape, fout: FadeShape| {
        run(
            d,
            Command::Audio(AudioCmd::SetFades {
                event,
                fade_in: Fade {
                    shape: fin,
                    ..fade_in
                },
                fade_out: Fade {
                    shape: fout,
                    ..fade_out
                },
            }),
        )
    };
    assert_eq!(
        describe(&d, &shaped(&d, FadeShape::SCurve, FadeShape::Linear)),
        vec![item("Track 2, Lead Vox", "fade in linear → s-curve")]
    );
    assert_eq!(
        describe(&d, &shaped(&d, FadeShape::Linear, FadeShape::EqualPower)),
        vec![item("Track 2, Lead Vox", "fade out linear → equal power")]
    );
    let both = shaped(&d, FadeShape::Exponential, FadeShape::SCurve);
    assert_eq!(
        describe(&d, &both),
        vec![item(
            "Track 2, Lead Vox",
            "fade in linear → exponential, fade out linear → s-curve"
        )]
    );
    // On a track Co-Producer made, the item is Co-Producer's.
    let made = acting(
        &d,
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Loop".into(),
            index: None,
        }),
    );
    let lane = lane_id(&made, "Loop (Co-Producer)");
    let made = regions(&made, lane.0, 1);
    let event = region_on(&made, lane);
    let (fade_in, fade_out) = fades_of(&made, event);
    let after = run(
        &made,
        Command::Audio(AudioCmd::SetFades {
            event,
            fade_in: Fade {
                shape: FadeShape::SCurve,
                ..fade_in
            },
            fade_out,
        }),
    );
    assert_eq!(
        describe(&made, &after),
        vec![ours(
            "Track 3, Loop (Co-Producer)",
            "fade in linear → s-curve"
        )]
    );
}

/// Plan 8e Task 6b: a track's output is its track's item, by the outputs'
/// names; none is "none".
#[test]
fn track_outputs_are_track_items() {
    let add = |d: &Document, name: &str| {
        run(
            d,
            Command::Routing(RoutingCmd::AddOutput {
                name: name.into(),
                reference: format!("hw:{name}"),
            }),
        )
    };
    let d = add(&add(&song(), "Main Out"), "Cue \u{202E}Out");
    let ids: Vec<_> = d.outputs().keys().copied().collect();
    let (main, cue) = (ids[ids.len() - 2], ids[ids.len() - 1]);
    let set = |d: &Document, lane: LaneId, output| {
        run(
            d,
            Command::Lane(LaneCmd::SetOutput {
                seq: SeqId(0),
                lane,
                output,
            }),
        )
    };
    let vox = lane_id(&d, "Lead Vox");
    let routed = set(&d, vox, Some(main));
    assert_eq!(
        describe(&d, &routed),
        vec![item("Track 2, Lead Vox", "output none → Main Out")]
    );
    assert_eq!(
        describe(&routed, &set(&routed, vox, Some(cue))),
        vec![item("Track 2, Lead Vox", "output Main Out → Cue  Out")]
    );
    assert_eq!(
        describe(&routed, &set(&routed, vox, None)),
        vec![item("Track 2, Lead Vox", "output Main Out → none")]
    );
    let made = acting(
        &d,
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Loop".into(),
            index: None,
        }),
    );
    let lane = lane_id(&made, "Loop (Co-Producer)");
    assert_eq!(
        describe(&made, &set(&made, lane, Some(main))),
        vec![ours(
            "Track 3, Loop (Co-Producer)",
            "output none → Main Out"
        )]
    );
}

/// A track's instrument (its MIDI destination, by name; none is "none") and
/// its mute are its item, and neither takes Co-Producer's work away.
#[test]
fn a_tracks_instrument_and_mute_are_listed() {
    let add = |d: &Document, name: &str| {
        run(
            d,
            Command::Routing(RoutingCmd::AddDestination {
                name: name.into(),
                kind: DestKind::MidiEndpoint {
                    endpoint_ref: format!("port:{name}"),
                    group: 0,
                    channel: 0,
                },
                default_patch: None,
            }),
        )
    };
    let d = add(&add(&song(), "Keys"), "Pad \u{202E}Synth");
    let ids: Vec<_> = d.instruments().keys().copied().collect();
    let (keys, pad) = (ids[ids.len() - 2], ids[ids.len() - 1]);
    let set = |d: &Document, lane: LaneId, dest| {
        run(
            d,
            Command::Lane(LaneCmd::SetDest {
                seq: SeqId(0),
                lane,
                dest,
            }),
        )
    };
    let mute = |d: &Document, lane: LaneId, on: bool| {
        run(
            d,
            Command::Lane(LaneCmd::SetFlags {
                seq: SeqId(0),
                lane,
                mute: Some(on),
                solo: None,
                arm: None,
            }),
        )
    };
    let vox = lane_id(&d, "Lead Vox");
    const VOX: &str = "Track 2, Lead Vox";
    let played = mute(&set(&d, vox, Some(keys)), vox, true);
    assert_eq!(
        describe(&d, &played),
        vec![item(VOX, "instrument none → Keys, muted")]
    );
    assert_eq!(
        describe(&played, &d),
        vec![item(VOX, "instrument Keys → none, unmuted")]
    );
    assert_eq!(
        describe(&played, &set(&played, vox, Some(pad))),
        vec![item(VOX, "instrument Keys → Pad  Synth")]
    );
    assert_eq!(
        describe(&played, &set(&played, vox, None)),
        vec![item(VOX, "instrument Keys → none")]
    );
    assert_eq!(
        describe(&played, &mute(&played, vox, false)),
        vec![item(VOX, "unmuted")]
    );
    let made = acting(
        &d,
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Bass".into(),
            index: None,
        }),
    );
    let bass = lane_id(&made, "Bass (Co-Producer)");
    assert_eq!(
        describe(&made, &mute(&set(&made, bass, Some(keys)), bass, true)),
        vec![ours(
            "Track 3, Bass (Co-Producer)",
            "instrument none → Keys, muted"
        )]
    );
}

/// Plan 8e Task 6b: the Built-in Synth's sound is one item, by its title.
#[test]
fn the_synth_sound_is_an_item() {
    use core_model::document::Patch;
    use core_model::mixer::BUILTIN_SYNTH_REF;
    let d = run(
        &song(),
        Command::Routing(RoutingCmd::AddDestination {
            name: "Built-in Synth".into(),
            kind: DestKind::MidiEndpoint {
                endpoint_ref: BUILTIN_SYNTH_REF.into(),
                group: 0,
                channel: 0,
            },
            default_patch: None,
        }),
    );
    let dest = *d
        .instruments()
        .iter()
        .find(|(_, x)| x.kind.is_builtin_synth())
        .unwrap()
        .0;
    let sound = |d: &Document, program: u8, channel: u8| {
        run(
            d,
            Command::Routing(RoutingCmd::EditDestination {
                dest,
                kind: DestKind::MidiEndpoint {
                    endpoint_ref: BUILTIN_SYNTH_REF.into(),
                    group: 0,
                    channel,
                },
                default_patch: Some(Patch {
                    program,
                    bank: None,
                }),
            }),
        )
    };
    let pad = sound(&d, 89, 0);
    assert_eq!(
        describe(&d, &pad),
        vec![item("Built-in Synth", "sound Piano → Pad")]
    );
    for (program, channel, title) in [(33, 0, "Bass"), (80, 0, "Lead"), (0, 9, "Drums")] {
        assert_eq!(
            describe(&pad, &sound(&pad, program, channel)),
            vec![item("Built-in Synth", &format!("sound Pad → {title}"))]
        );
    }
    // Piano again, and a program no sound uses.
    assert_eq!(
        describe(&pad, &sound(&pad, 0, 0)),
        vec![item("Built-in Synth", "sound Pad → Piano")]
    );
    assert_eq!(
        describe(&pad, &sound(&pad, 5, 0)),
        vec![item("Built-in Synth", "sound Pad → another sound")]
    );
}

// ---- groups-vcas-transport Task 7: the group and VCA items. ----

fn group(d: &Document, c: core_model::command::GroupCmd) -> Document {
    run(d, Command::Groups(c))
}

fn group_id(d: &Document, name: &str) -> core_model::ids::GroupId {
    d.mixer()
        .groups()
        .values()
        .find(|g| g.name == name)
        .unwrap()
        .id
}

fn vca_id(d: &Document, name: &str) -> core_model::ids::VcaId {
    d.mixer()
        .vcas()
        .values()
        .find(|v| v.name == name)
        .unwrap()
        .id
}

#[test]
fn group_and_vca_items_read_plainly() {
    use core_model::automation::AutomationMode;
    use core_model::command::GroupCmd as G;
    let d = mix();
    let (kick, snare, bass) = (bus(&d, "Kick"), bus(&d, "Snare"), bus(&d, "Bass"));
    let drums = bus(&d, "Drums (Co-Producer)");

    // A group: each part, in its order.
    let g0 = group(
        &d,
        G::NewGroup {
            name: "Drums".into(),
            colour: Swatch::Red,
            members: vec![kick, snare],
        },
    );
    assert_eq!(
        describe(&d, &g0),
        vec![item("Group Drums", "added, Kick added, Snare added")]
    );
    let g = group_id(&g0, "Drums");
    assert_eq!(
        describe(&g0, &d),
        vec![item("Group Drums", "deleted")],
        "undoing it deletes it"
    );
    let g1 = group(
        &g0,
        G::RenameGroup {
            group: g,
            name: "Kit".into(),
        },
    );
    assert_eq!(
        describe(&g0, &g1),
        vec![item("Group Drums", "renamed Drums → Kit")]
    );
    let g2 = group(
        &g1,
        G::SetGroupColour {
            group: g,
            colour: Swatch::Blue,
        },
    );
    assert_eq!(
        describe(&g1, &g2),
        vec![item("Group Kit", "colour red → blue")]
    );
    let g3 = group(
        &g2,
        G::AddToGroup {
            group: g,
            strips: vec![bass],
        },
    );
    assert_eq!(describe(&g2, &g3), vec![item("Group Kit", "Bass added")]);
    let g4 = group(
        &g3,
        G::RemoveFromGroup {
            group: g,
            strips: vec![snare],
        },
    );
    assert_eq!(describe(&g3, &g4), vec![item("Group Kit", "Snare removed")]);
    let g5 = group(
        &g4,
        G::SetGroupLinks {
            group: g,
            mute: Some(false),
            solo: Some(false),
        },
    );
    assert_eq!(
        describe(&g4, &g5),
        vec![item("Group Kit", "mute link off, solo link off")]
    );
    assert_eq!(
        describe(&g5, &g4),
        vec![item("Group Kit", "mute link on, solo link on")]
    );
    let g6 = group(&g5, G::DeleteGroup { group: g });
    assert_eq!(describe(&g5, &g6), vec![item("Group Kit", "deleted")]);

    // The mark and the members decide (Ruling 10; owner, 2026-11-19): a
    // group Co-Producer made, empty or of its own strips only, is
    // Co-Producer's.
    let e = acting(
        &d,
        Command::Groups(G::NewGroup {
            name: "Empty".into(),
            colour: Swatch::Green,
            members: vec![],
        }),
    );
    assert_eq!(describe(&d, &e), vec![ours("Group Empty", "added")]);
    let own = acting(
        &d,
        Command::Groups(G::NewGroup {
            name: "Own".into(),
            colour: Swatch::Green,
            members: vec![drums],
        }),
    );
    assert_eq!(
        describe(&d, &own),
        vec![ours("Group Own", "added, Drums (Co-Producer) added")]
    );
    let o = group_id(&own, "Own");
    let renamed = group(
        &own,
        G::RenameGroup {
            group: o,
            name: "Mine".into(),
        },
    );
    assert_eq!(
        describe(&own, &renamed),
        vec![ours("Group Own", "renamed Own → Mine")]
    );
    // A composer's strip joining, or leaving, is theirs.
    let joined = group(
        &own,
        G::AddToGroup {
            group: o,
            strips: vec![kick],
        },
    );
    assert_eq!(
        describe(&own, &joined),
        vec![item("Group Own", "Kick added")]
    );
    assert_eq!(
        describe(&joined, &own),
        vec![item("Group Own", "Kick removed")]
    );

    // A VCA: each part, and what it does to its members.
    let v0 = group(
        &d,
        G::NewVca {
            name: "Kit".into(),
            colour: Swatch::Teal,
            members: vec![kick],
        },
    );
    assert_eq!(
        describe(&d, &v0),
        vec![item("VCA Kit", "added, Kick assigned")]
    );
    let v = vca_id(&v0, "Kit");
    let named = group(
        &d,
        G::NewVca {
            name: "VCA 1".into(),
            colour: Swatch::Teal,
            members: vec![kick],
        },
    );
    assert_eq!(
        describe(&d, &named),
        vec![item("VCA 1", "added, Kick assigned")]
    );
    let level = |from: &Document, db: f64| {
        group(
            from,
            G::SetVcaLevel {
                vca: v,
                gain_db: db,
            },
        )
    };
    let v1 = level(&v0, -2.0);
    assert_eq!(
        describe(&v0, &v1),
        vec![
            item("Strip Kick", "heard 0.0 dB → −2.0 dB"),
            item("VCA Kit", "level 0.0 dB → −2.0 dB"),
        ]
    );
    let v2 = level(&v1, -5.0);
    assert_eq!(
        describe(&v1, &v2),
        vec![
            item("Strip Kick", "heard −2.0 dB → −5.0 dB"),
            item("VCA Kit", "level −2.0 dB → −5.0 dB"),
        ]
    );
    // Its own fader moving says only that.
    let own_move = exec(
        &v2,
        vec![MixerCmd::SetGain {
            strip: kick,
            gain_db: -1.0,
        }],
    );
    assert_eq!(
        describe(&v2, &own_move),
        vec![item("Strip Kick", "volume 0.0 dB → −1.0 dB")]
    );
    let muted = group(&v2, G::SetVcaMute { vca: v, mute: true });
    assert_eq!(
        describe(&v2, &muted),
        vec![
            item("Strip Kick", "muted by a VCA"),
            item("VCA Kit", "muted"),
        ]
    );
    assert_eq!(
        describe(&muted, &v2),
        vec![
            item("Strip Kick", "no longer muted by a VCA"),
            item("VCA Kit", "unmuted"),
        ]
    );
    let soloed = group(&v2, G::SetVcaSolo { vca: v, solo: true });
    assert_eq!(describe(&v2, &soloed), vec![item("VCA Kit", "soloed")]);
    assert_eq!(describe(&soloed, &v2), vec![item("VCA Kit", "unsoloed")]);
    let touch = group(
        &v2,
        G::SetVcaMode {
            vca: v,
            mode: AutomationMode::Touch,
        },
    );
    assert_eq!(
        describe(&v2, &touch),
        vec![item("VCA Kit", "mode Read → Touch")]
    );
    let more = group(
        &v2,
        G::AssignVca {
            vca: v,
            strips: vec![snare],
        },
    );
    assert_eq!(
        describe(&v2, &more),
        vec![
            item("Strip Snare", "heard 0.0 dB → −5.0 dB"),
            item("VCA Kit", "Snare assigned"),
        ]
    );
    let fewer = group(
        &more,
        G::UnassignVca {
            vca: v,
            strips: vec![snare],
        },
    );
    assert_eq!(
        describe(&more, &fewer),
        vec![
            item("Strip Snare", "heard −5.0 dB → 0.0 dB"),
            item("VCA Kit", "Snare unassigned"),
        ]
    );
    let named = group(
        &v2,
        G::RenameVca {
            vca: v,
            name: "Drums".into(),
        },
    );
    let named = group(
        &named,
        G::SetVcaColour {
            vca: v,
            colour: Swatch::Pink,
        },
    );
    assert_eq!(
        describe(&v2, &named),
        vec![item("VCA Kit", "renamed Kit → Drums, colour teal → pink")]
    );
    let gone = group(&v2, G::DeleteVca { vca: v });
    assert_eq!(
        describe(&v2, &gone),
        vec![
            item("Strip Kick", "heard −5.0 dB → 0.0 dB"),
            item("VCA Kit", "deleted"),
        ]
    );
    let floor = level(&v2, -144.0);
    assert_eq!(
        describe(&v2, &floor),
        vec![
            item("Strip Kick", "heard −5.0 dB → −∞ dB"),
            item("VCA Kit", "level −5.0 dB → −∞ dB"),
        ]
    );

    // A VCA Co-Producer made, of its own strips only, is Co-Producer's.
    let mine = acting(
        &d,
        Command::Groups(G::NewVca {
            name: "Mine".into(),
            colour: Swatch::Teal,
            members: vec![drums],
        }),
    );
    let m = vca_id(&mine, "Mine");
    let down = group(
        &mine,
        G::SetVcaLevel {
            vca: m,
            gain_db: -3.0,
        },
    );
    assert_eq!(
        describe(&mine, &down),
        vec![
            ours("Strip Drums (Co-Producer)", "heard 0.0 dB → −3.0 dB"),
            ours("VCA Mine", "level 0.0 dB → −3.0 dB"),
        ]
    );
}

/// Carry (b): a VCA's automation is its item's part, and deleting the VCA
/// says its automation no longer plays; whose it is follows the members.
#[test]
fn vca_automation_is_a_vca_part() {
    use core_model::command::GroupCmd as G;
    let d = mix();
    let (kick, drums) = (bus(&d, "Kick"), bus(&d, "Drums (Co-Producer)"));
    let with = group(
        &d,
        G::NewVca {
            name: "Kit".into(),
            colour: Swatch::Teal,
            members: vec![kick],
        },
    );
    let v = vca_id(&with, "Kit");
    let written = run(&with, automate(AutomationTarget::VcaFader(v), 12));
    assert_eq!(
        describe(&with, &written),
        vec![
            item("Track 3, Automation", "added"),
            item(
                "VCA Kit",
                "fader automation 0 points → 12 points, bars 9–12"
            ),
        ]
    );
    let gone = group(&written, G::DeleteVca { vca: v });
    assert_eq!(
        describe(&written, &gone),
        vec![item(
            "VCA Kit",
            "deleted, fader automation no longer plays (12 points, bars 9–12)"
        )]
    );
    // Co-Producer's own VCA with Co-Producer's own automation track is
    // Co-Producer's; on a composer's track, or with a composer's member,
    // it is not.
    let mine = acting(
        &d,
        Command::Groups(G::NewVca {
            name: "Mine".into(),
            colour: Swatch::Teal,
            members: vec![drums],
        }),
    );
    let m = vca_id(&mine, "Mine");
    let ours_written = acting(&mine, automate(AutomationTarget::VcaFader(m), 4));
    let deleted = group(&ours_written, G::DeleteVca { vca: m });
    assert_eq!(
        describe(&ours_written, &deleted),
        vec![ours(
            "VCA Mine",
            "deleted, fader automation no longer plays (4 points, bars 9–12)"
        )]
    );
    let theirs_written = run(&mine, automate(AutomationTarget::VcaFader(m), 4));
    let deleted = group(&theirs_written, G::DeleteVca { vca: m });
    assert_eq!(
        describe(&theirs_written, &deleted),
        vec![item(
            "VCA Mine",
            "deleted, fader automation no longer plays (4 points, bars 9–12)"
        )]
    );
}

/// Owner, 2026-11-19: a group or VCA is Co-Producer's only when it made
/// it (its mark) and every member, before and after, is its own. So the
/// composer's group or VCA asks, even empty.
#[test]
fn the_composers_empty_group_or_vca_asks() {
    use core_model::automation::AutomationMode;
    use core_model::command::GroupCmd as G;
    let d = mix();
    let drums = bus(&d, "Drums (Co-Producer)");
    let new_group = || G::NewGroup {
        name: "Empty".into(),
        colour: Swatch::Green,
        members: vec![],
    };
    let new_vca = || G::NewVca {
        name: "Ride".into(),
        colour: Swatch::Teal,
        members: vec![],
    };

    // The composer's empty group: every change is theirs.
    let e = group(&d, new_group());
    assert_eq!(describe(&d, &e), vec![item("Group Empty", "added")]);
    let g = group_id(&e, "Empty");
    for (c, change) in [
        (
            G::RenameGroup {
                group: g,
                name: "Kit".into(),
            },
            "renamed Empty → Kit",
        ),
        (
            G::SetGroupColour {
                group: g,
                colour: Swatch::Blue,
            },
            "colour green → blue",
        ),
        (
            G::SetGroupLinks {
                group: g,
                mute: Some(false),
                solo: None,
            },
            "mute link off",
        ),
        (G::DeleteGroup { group: g }, "deleted"),
        (
            G::AddToGroup {
                group: g,
                strips: vec![drums],
            },
            "Drums (Co-Producer) added",
        ),
    ] {
        let after = acting(&e, Command::Groups(c));
        assert_eq!(
            describe(&e, &after),
            vec![item("Group Empty", change)],
            "{change}"
        );
    }

    // The composer's empty VCA: the same.
    let e = group(&d, new_vca());
    assert_eq!(describe(&d, &e), vec![item("VCA Ride", "added")]);
    let v = vca_id(&e, "Ride");
    for (c, change) in [
        (
            G::RenameVca {
                vca: v,
                name: "Kit".into(),
            },
            "renamed Ride → Kit",
        ),
        (
            G::SetVcaColour {
                vca: v,
                colour: Swatch::Pink,
            },
            "colour teal → pink",
        ),
        (
            G::SetVcaLevel {
                vca: v,
                gain_db: -3.0,
            },
            "level 0.0 dB → −3.0 dB",
        ),
        (G::SetVcaMute { vca: v, mute: true }, "muted"),
        (
            G::SetVcaMode {
                vca: v,
                mode: AutomationMode::Touch,
            },
            "mode Read → Touch",
        ),
        (G::DeleteVca { vca: v }, "deleted"),
    ] {
        let after = acting(&e, Command::Groups(c));
        assert_eq!(
            describe(&e, &after),
            vec![item("VCA Ride", change)],
            "{change}"
        );
    }
    let filled = acting(
        &e,
        Command::Groups(G::AssignVca {
            vca: v,
            strips: vec![drums],
        }),
    );
    assert!(
        describe(&e, &filled).contains(&item("VCA Ride", "Drums (Co-Producer) assigned")),
        "{:?}",
        describe(&e, &filled)
    );

    // Co-Producer's own: made by it, with only its own strips, it is free.
    let own = acting(
        &d,
        Command::Groups(G::NewGroup {
            name: "Own".into(),
            colour: Swatch::Green,
            members: vec![drums],
        }),
    );
    assert_eq!(
        describe(&d, &own),
        vec![ours("Group Own", "added, Drums (Co-Producer) added")]
    );
    let o = group_id(&own, "Own");
    let renamed = acting(
        &own,
        Command::Groups(G::RenameGroup {
            group: o,
            name: "Mine".into(),
        }),
    );
    assert_eq!(
        describe(&own, &renamed),
        vec![ours("Group Own", "renamed Own → Mine")]
    );
    let gone = acting(&own, Command::Groups(G::DeleteGroup { group: o }));
    assert_eq!(describe(&own, &gone), vec![ours("Group Own", "deleted")]);
    let empty = acting(&d, Command::Groups(new_group()));
    assert_eq!(describe(&d, &empty), vec![ours("Group Empty", "added")]);
    let mine = acting(
        &d,
        Command::Groups(G::NewVca {
            name: "Mine".into(),
            colour: Swatch::Teal,
            members: vec![drums],
        }),
    );
    let m = vca_id(&mine, "Mine");
    let down = acting(
        &mine,
        Command::Groups(G::SetVcaLevel {
            vca: m,
            gain_db: -3.0,
        }),
    );
    assert_eq!(
        describe(&mine, &down),
        vec![
            ours("Strip Drums (Co-Producer)", "heard 0.0 dB → −3.0 dB"),
            ours("VCA Mine", "level 0.0 dB → −3.0 dB"),
        ]
    );

    // A composer's strip joining Co-Producer's group still asks.
    let kick = bus(&d, "Kick");
    let joined = acting(
        &own,
        Command::Groups(G::AddToGroup {
            group: o,
            strips: vec![kick],
        }),
    );
    assert_eq!(
        describe(&own, &joined),
        vec![item("Group Own", "Kick added")]
    );
}

/// Plan 8b Ruling 1, for groups and VCAs too: a hand rename of
/// Co-Producer's group or VCA takes it over, so Co-Producer then asks.
/// Its other group, not renamed, stays its own.
#[test]
fn a_hand_rename_takes_a_group_or_vca_over() {
    use core_model::command::GroupCmd as G;
    let d = mix();
    let drums = bus(&d, "Drums (Co-Producer)");
    let mut h = History::new(d.clone());
    h.begin_request("help").unwrap();
    h.set_acting(true).unwrap();
    for c in [
        G::NewGroup {
            name: "Drums".into(),
            colour: Swatch::Green,
            members: vec![drums],
        },
        G::NewGroup {
            name: "Other".into(),
            colour: Swatch::Green,
            members: vec![],
        },
        G::NewVca {
            name: "Ride".into(),
            colour: Swatch::Teal,
            members: vec![drums],
        },
    ] {
        h.execute(&Command::Groups(c), &ViewFilter::default())
            .unwrap();
    }
    let (g, other) = (group_id(h.doc(), "Drums"), group_id(h.doc(), "Other"));
    let v = vca_id(h.doc(), "Ride");
    h.set_acting(false).unwrap();
    for c in [
        G::RenameGroup {
            group: g,
            name: "Kit".into(),
        },
        G::RenameVca {
            vca: v,
            name: "Fader".into(),
        },
    ] {
        h.execute(&Command::Groups(c), &ViewFilter::default())
            .unwrap();
    }
    let taken = h.doc().clone();
    let m = taken.mixer();
    assert!(!m.groups()[&g].co_producer);
    assert!(!m.vcas()[&v].co_producer);
    assert!(m.groups()[&other].co_producer);

    let renamed = acting(
        &taken,
        Command::Groups(G::RenameGroup {
            group: g,
            name: "Drums".into(),
        }),
    );
    assert_eq!(
        describe(&taken, &renamed),
        vec![item("Group Kit", "renamed Kit → Drums")]
    );
    let renamed = acting(
        &taken,
        Command::Groups(G::RenameVca {
            vca: v,
            name: "Ride".into(),
        }),
    );
    assert_eq!(
        describe(&taken, &renamed),
        vec![item("VCA Fader", "renamed Fader → Ride")]
    );
    let renamed = acting(
        &taken,
        Command::Groups(G::RenameGroup {
            group: other,
            name: "Mine".into(),
        }),
    );
    assert_eq!(
        describe(&taken, &renamed),
        vec![ours("Group Other", "renamed Other → Mine")]
    );
}

/// Gap slice Task 6 (M10): a track's play quantize, by its grid name
/// ("off" for none, "custom" for anything else), and its play shift in
/// ticks, are parts of its item and take nothing away.
#[test]
fn a_tracks_play_settings_are_listed() {
    use core_model::lane::QuantizeSpec;
    let quantize = |d: &Document, lane: LaneId, q: Option<QuantizeSpec>| {
        run(
            d,
            Command::Lane(LaneCmd::SetPlayQuantize {
                seq: SeqId(0),
                lane,
                quantize: q,
            }),
        )
    };
    let shift = |d: &Document, lane: LaneId, t: i64| {
        run(
            d,
            Command::Lane(LaneCmd::SetPlayShift {
                seq: SeqId(0),
                lane,
                shift: Tick(t),
            }),
        )
    };
    let d = song();
    let vox = lane_id(&d, "Lead Vox");
    const VOX: &str = "Track 2, Lead Vox";
    let sixteenth = Some(QuantizeSpec::grid(Tick(PPQ / 4), 100));
    let q = quantize(&d, vox, sixteenth.clone());
    assert_eq!(
        describe(&d, &q),
        vec![item(VOX, "play quantize off → 1/16")]
    );
    let triplet = quantize(&q, vox, Some(QuantizeSpec::grid(Tick(PPQ / 3), 100)));
    assert_eq!(
        describe(&q, &triplet),
        vec![item(VOX, "play quantize 1/16 → 1/8t")]
    );
    let half = quantize(&q, vox, Some(QuantizeSpec::grid(Tick(PPQ / 4), 50)));
    assert_eq!(
        describe(&q, &half),
        vec![item(VOX, "play quantize 1/16 → custom")]
    );
    assert_eq!(
        describe(&q, &quantize(&q, vox, None)),
        vec![item(VOX, "play quantize 1/16 → off")]
    );
    assert_eq!(
        describe(&d, &shift(&d, vox, 120)),
        vec![item(VOX, "play shift 0 → 120 ticks")]
    );
    assert_eq!(
        describe(&d, &shift(&q, vox, -1)),
        vec![item(
            VOX,
            "play quantize off → 1/16, play shift 0 → -1 ticks"
        )]
    );
    let made = acting(
        &d,
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Bass".into(),
            index: None,
        }),
    );
    let bass = lane_id(&made, "Bass (Co-Producer)");
    assert_eq!(
        describe(&made, &shift(&made, bass, 240)),
        vec![ours(
            "Track 3, Bass (Co-Producer)",
            "play shift 0 → 240 ticks"
        )]
    );
}

/// Gap slice Task 7: a region's edits are parts of its track's item,
/// naming the region by its name, else its media's; the counts stay.
#[test]
fn region_edits_are_track_parts() {
    let d = regions(&song(), 1, 0);
    let d = run(
        &d,
        Command::Audio(AudioCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(1),
            tick: Tick(0),
            media: MediaId(0),
            source_offset: 0,
            length: 192_000,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
        }),
    );
    let event = region_on(&d, LaneId(1));
    // Unnamed: its media's name.
    let louder = run(
        &d,
        Command::Audio(AudioCmd::SetGain {
            event,
            gain_db: -3.0,
        }),
    );
    assert_eq!(
        describe(&d, &louder),
        vec![item(
            "Track 2, Lead Vox",
            "region \"a\" gain 0.0 dB → −3.0 dB"
        )]
    );
    let d = run(
        &d,
        Command::Audio(AudioCmd::SetName {
            event,
            name: Some("Gtr".into()),
        }),
    );
    let one = |after: Document, change: &str| {
        assert_eq!(
            describe(&d, &after),
            vec![item("Track 2, Lead Vox", change)]
        );
    };
    one(
        run(
            &d,
            Command::Audio(AudioCmd::SetGain {
                event,
                gain_db: -3.0,
            }),
        ),
        "region \"Gtr\" gain 0.0 dB → −3.0 dB",
    );
    one(
        run(
            &d,
            Command::Audio(AudioCmd::SetName {
                event,
                name: Some("Lead".into()),
            }),
        ),
        "region \"Gtr\" renamed to \"Lead\"",
    );
    one(
        run(&d, Command::Audio(AudioCmd::SetName { event, name: None })),
        "region \"Gtr\" name cleared",
    );
    one(
        run(
            &d,
            Command::Event(EventCmd::Move {
                events: vec![event],
                delta: Tick(16 * PPQ),
                to_lane: None,
            }),
        ),
        "region \"Gtr\" moved to 5.1.0",
    );
    one(
        run(
            &d,
            Command::Audio(AudioCmd::Trim {
                event,
                front_frames: 4_800,
                back_frames: 0,
            }),
        ),
        "region \"Gtr\" trimmed",
    );
    one(
        run(
            &d,
            Command::Audio(AudioCmd::SetFades {
                event,
                fade_in: Fade {
                    length_frames: 480,
                    ..Fade::default()
                },
                fade_out: Fade::default(),
            }),
        ),
        "region \"Gtr\" fade in 0 ms → 10 ms",
    );
    one(
        run(
            &d,
            Command::Audio(AudioCmd::Split {
                event,
                at: Tick(4 * PPQ),
            }),
        ),
        "1 region → 2 regions, region \"Gtr\" split at 2.1.0",
    );
    one(
        run(
            &d,
            Command::Event(EventCmd::Delete {
                events: vec![event],
            }),
        ),
        "1 region → 0 regions, region \"Gtr\" deleted",
    );
    // Onto another track: the counts on the track it left, "moved to" on
    // the track it reaches.
    let moved = run(
        &d,
        Command::Event(EventCmd::Move {
            events: vec![event],
            delta: Tick(0),
            to_lane: Some((SeqId(0), LaneId(0))),
        }),
    );
    assert_eq!(
        describe(&d, &moved),
        vec![
            item(
                "Track 1, Kick",
                "0 regions → 1 region, region \"Gtr\" moved to 1.1.0"
            ),
            item("Track 2, Lead Vox", "1 region → 0 regions"),
        ]
    );
}

/// `d` with `n` references in Song's lane 0 to sequence `target`.
fn references(d: &Document, target: u64, n: usize) -> Document {
    let mut d = d.clone();
    for i in 0..n {
        d = run(
            &d,
            Command::Reference(core_model::command::reference::ReferenceCmd::Insert {
                seq: SeqId(0),
                lane: LaneId(0),
                tick: Tick(i as i64 * 4 * PPQ),
                target: SeqId(target),
                length: None,
                loop_count: core_model::event::LoopCount::Count(1),
                transpose: 0,
            }),
        );
    }
    d
}

#[test]
fn a_deleted_sequence_names_the_references_that_go_with_it() {
    let two = run(
        &song(),
        Command::Sequence(SequenceCmd::New {
            name: "Verse".into(),
        }),
    );
    let delete = |d: &Document| {
        run(
            d,
            Command::Sequence(SequenceCmd::Delete {
                seq: SeqId(1),
                delete_references: true,
            }),
        )
    };
    let used = references(&two, 1, 3);
    assert_eq!(
        describe(&used, &delete(&used)),
        vec![item("Sequence 2, Verse", "deleted, with 3 references")]
    );
    let once = references(&two, 1, 1);
    assert_eq!(
        describe(&once, &delete(&once)),
        vec![item("Sequence 2, Verse", "deleted, with 1 reference")]
    );
    assert_eq!(
        describe(&two, &delete(&two)),
        vec![item("Sequence 2, Verse", "deleted")]
    );
}

#[test]
fn a_sequences_comment_and_key_slot_are_named() {
    let d = song();
    let commented = run(
        &d,
        Command::Sequence(SequenceCmd::SetComment {
            seq: SeqId(0),
            comment: "rough".into(),
        }),
    );
    assert_eq!(
        describe(&d, &commented),
        vec![item("Sequence 1, Song", "comment changed")]
    );
    let slot = |d: &Document, slot: Option<(&str, u8)>| {
        run(
            d,
            Command::Sequence(SequenceCmd::SetKeyboardSlot {
                seq: SeqId(0),
                slot: slot.map(|(key, modifiers)| core_model::sequence::KeySlot {
                    key: key.into(),
                    modifiers,
                }),
            }),
        )
    };
    let three = slot(&d, Some(("3", 0)));
    assert_eq!(
        describe(&d, &three),
        vec![item("Sequence 1, Song", "key slot none → 3")]
    );
    // Shift and command, in the menus' order.
    let chord = slot(&three, Some(("a", 9)));
    assert_eq!(
        describe(&three, &chord),
        vec![item("Sequence 1, Song", "key slot 3 → ⇧⌘A")]
    );
    assert_eq!(
        describe(&chord, &slot(&chord, None)),
        vec![item("Sequence 1, Song", "key slot ⇧⌘A → none")]
    );
}

/// Gap slice Task 13: a track's input, monitor, input effects and MPE
/// are parts of its item; a destination is its own song-wide item.
#[test]
fn a_tracks_inputs_and_a_destinations_settings_are_listed() {
    use core_model::document::MidiMix;
    use core_model::ids::DestId;
    use core_model::input_fx::{InputFx, InputFxKind};
    use core_model::lane::{InputChannels, LaneInput, MonitorMode};
    use core_model::mpe::MpeConfig;
    let lane_cmd = |d: &Document, lane: LaneId, c: fn(SeqId, LaneId) -> LaneCmd| {
        run(d, Command::Lane(c(SeqId(0), lane)))
    };
    let d = song();
    let vox = lane_id(&d, "Lead Vox");
    const VOX: &str = "Track 2, Lead Vox";
    let mono = lane_cmd(&d, vox, |seq, lane| LaneCmd::SetInput {
        seq,
        lane,
        input: Some(LaneInput::Audio {
            channels: InputChannels::Mono(0),
            return_of: None,
        }),
    });
    let stereo = lane_cmd(&mono, vox, |seq, lane| LaneCmd::SetInput {
        seq,
        lane,
        input: Some(LaneInput::Audio {
            channels: InputChannels::Stereo(2),
            return_of: None,
        }),
    });
    assert_eq!(describe(&d, &mono), vec![item(VOX, "input none → In 1")]);
    assert_eq!(
        describe(&mono, &stereo),
        vec![item(VOX, "input In 1 → In 3-4")]
    );
    let midi = lane_cmd(&stereo, vox, |seq, lane| LaneCmd::SetInput {
        seq,
        lane,
        input: Some(LaneInput::Midi {
            port: Some("Keys".into()),
            channel: Some(2),
        }),
    });
    assert_eq!(
        describe(&stereo, &midi),
        vec![item(VOX, "input In 3-4 → MIDI from Keys, ch 3")]
    );
    let off = lane_cmd(&d, vox, |seq, lane| LaneCmd::SetMonitor {
        seq,
        lane,
        monitor: MonitorMode::Off,
    });
    assert_eq!(describe(&d, &off), vec![item(VOX, "monitor auto → off")]);
    let fx = lane_cmd(&d, vox, |seq, lane| LaneCmd::SetInputFx {
        seq,
        lane,
        chain: vec![InputFx {
            kind: InputFxKind::Transpose { semitones: 12 },
            bypass: false,
        }],
    });
    assert_eq!(describe(&d, &fx), vec![item(VOX, "input effects changed")]);
    let playback = lane_cmd(&d, vox, |seq, lane| LaneCmd::SetFxActsOn {
        seq,
        lane,
        acts_on: core_model::lane::FxActsOn::Playback,
    });
    assert_eq!(
        describe(&d, &playback),
        vec![item(VOX, "MIDI effects act on playback")]
    );
    let input = lane_cmd(&playback, vox, |seq, lane| LaneCmd::SetFxActsOn {
        seq,
        lane,
        acts_on: core_model::lane::FxActsOn::Input,
    });
    assert_eq!(
        describe(&playback, &input),
        vec![item(VOX, "MIDI effects act on input")]
    );
    let mpe = lane_cmd(&d, vox, |seq, lane| LaneCmd::SetMpe {
        seq,
        lane,
        mpe: Some(MpeConfig::default()),
    });
    assert_eq!(describe(&d, &mpe), vec![item(VOX, "MPE on")]);
    let none = lane_cmd(&mpe, vox, |seq, lane| LaneCmd::SetMpe {
        seq,
        lane,
        mpe: None,
    });
    assert_eq!(describe(&mpe, &none), vec![item(VOX, "MPE off")]);

    // A destination: added, then each setting, then edited.
    let dest = DestId(d.counters().dest);
    let kind = |channel| DestKind::MidiEndpoint {
        endpoint_ref: "Port".into(),
        group: 0,
        channel,
    };
    let added = run(
        &d,
        Command::Routing(RoutingCmd::AddDestination {
            name: "Hardware".into(),
            kind: kind(0),
            default_patch: None,
        }),
    );
    const HW: &str = "Destination \"Hardware\"";
    assert_eq!(describe(&d, &added), vec![item(HW, "added")]);
    let routing = |d: &Document, c: RoutingCmd| run(d, Command::Routing(c));
    let latency = routing(&added, RoutingCmd::SetReturnLatency { dest, ms: 12.5 });
    assert_eq!(
        describe(&added, &latency),
        vec![item(HW, "return latency 0 ms → 12.5 ms")]
    );
    let mix = routing(
        &latency,
        RoutingCmd::SetMidiMix {
            dest,
            mix: MidiMix {
                volume: Some(100),
                pan: Some(64),
                mute: true,
            },
        },
    );
    assert_eq!(
        describe(&latency, &mix),
        vec![item(
            HW,
            "MIDI mix volume none → 100, MIDI mix pan none → 64, MIDI mix mute off → on"
        )]
    );
    let quieter = routing(
        &mix,
        RoutingCmd::SetMidiMix {
            dest,
            mix: MidiMix {
                volume: Some(90),
                pan: Some(64),
                mute: true,
            },
        },
    );
    assert_eq!(
        describe(&mix, &quieter),
        vec![item(HW, "MIDI mix volume 100 → 90")]
    );
    let with_mpe = routing(
        &quieter,
        RoutingCmd::SetMpe {
            dest,
            mpe: Some(MpeConfig::default()),
        },
    );
    assert_eq!(describe(&quieter, &with_mpe), vec![item(HW, "MPE changed")]);
    let moved = routing(
        &with_mpe,
        RoutingCmd::EditDestination {
            dest,
            kind: kind(3),
            default_patch: None,
        },
    );
    assert_eq!(describe(&with_mpe, &moved), vec![item(HW, "edited")]);
}

/// Gap slice Task 14 (M11): what a reference edit did is a part of its
/// track's item, naming the sequence it plays; removed fades are one part.
#[test]
fn reference_edits_and_removed_fades_are_track_parts() {
    use core_model::command::ReferenceCmd;
    use core_model::event::LoopCount;
    let mut d = song();
    for name in ["Verse", "Chorus"] {
        d = run(
            &d,
            Command::Sequence(SequenceCmd::New { name: name.into() }),
        );
    }
    let verse = d.sequences().values().find(|s| s.name == "Verse").unwrap();
    let (verse_id, verse_lane) = (verse.id, verse.lanes[0].id);
    let chorus = d
        .sequences()
        .values()
        .find(|s| s.name == "Chorus")
        .unwrap()
        .id;
    d = run(
        &d,
        Command::Event(EventCmd::Insert {
            seq: verse_id,
            lane: verse_lane,
            events: vec![EventSpec::new(
                Tick(0),
                EventBody::note(60, 0x8000, Tick(PPQ)),
            )],
        }),
    );
    d = run(
        &d,
        Command::Reference(ReferenceCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            tick: Tick(0),
            target: verse_id,
            length: None,
            loop_count: LoopCount::Count(1),
            transpose: 0,
        }),
    );
    let reference = d.sequence(SeqId(0)).unwrap().lanes[0]
        .active()
        .unwrap()
        .events
        .values()
        .find(|e| matches!(e.body, EventBody::Reference { .. }))
        .unwrap()
        .id;
    const KICK: &str = "Track 1, Kick";
    let set = |length: Option<Tick>, loop_count, transpose| {
        run(
            &d,
            Command::Reference(ReferenceCmd::SetParams {
                event: reference,
                length,
                loop_count,
                transpose,
            }),
        )
    };
    assert_eq!(
        describe(&d, &set(None, LoopCount::Count(1), 3)),
        vec![item(KICK, "reference to \"Verse\" changed (transpose)")]
    );
    assert_eq!(
        describe(&d, &set(Some(Tick(PPQ)), LoopCount::Fill, 0)),
        vec![item(KICK, "reference to \"Verse\" changed (length, loop)")]
    );
    let re_pointed = run(
        &d,
        Command::Reference(ReferenceCmd::RePoint {
            event: reference,
            target: chorus,
        }),
    );
    assert_eq!(
        describe(&d, &re_pointed),
        vec![item(
            KICK,
            "reference to \"Verse\" re-pointed to \"Chorus\""
        )]
    );
    let copied = run(
        &d,
        Command::Reference(ReferenceCmd::MakePrivateCopy { event: reference }),
    );
    let items = describe(&d, &copied);
    assert!(
        items.contains(&item(KICK, "reference to \"Verse\" made a private copy")),
        "{items:?}"
    );
    assert!(
        items.contains(&item("Sequence 4, Verse (copy)", "added")),
        "{items:?}"
    );
    let flat = run(
        &d,
        Command::Reference(ReferenceCmd::Flatten { event: reference }),
    );
    let items = describe(&d, &flat);
    assert_eq!(
        items[0],
        item(
            KICK,
            "0 regions → 1 region, 0 notes → 1 note, region \"Verse\" added at 1.1.0, reference to \"Verse\" flattened"
        ),
        "{items:?}"
    );

    // Both fades of a region gone: one part, not one per fade.
    let d = regions(&song(), 1, 1);
    let event = region_on(&d, LaneId(1));
    let faded = run(
        &d,
        Command::Audio(AudioCmd::SetFades {
            event,
            fade_in: Fade {
                length_frames: 480,
                shape: FadeShape::Linear,
            },
            fade_out: Fade {
                length_frames: 240,
                shape: FadeShape::Linear,
            },
        }),
    );
    let removed = run(
        &faded,
        Command::Audio(AudioCmd::RemoveFades {
            events: vec![event],
        }),
    );
    let items = describe(&faded, &removed);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].thing, "Track 2, Lead Vox");
    assert!(
        items[0].change.starts_with("fades removed from region \"")
            && !items[0].change.contains(", "),
        "{items:?}"
    );
}

/// Gap slice Task 15: a media item's rename and removal, the song info
/// and the click are items of their own, naming only what changed.
#[test]
fn media_song_info_and_click_are_items_of_their_own() {
    use core_model::command::SettingsCmd;
    use core_model::document::{ClickMode, ClickSettings, SongInfo};

    let d = regions(&song(), 1, 2);
    let media = MediaId(0);
    assert_eq!(d.media()[&media].name, "a");

    // A rename names the item as it was.
    let renamed = run(
        &d,
        Command::Media(MediaCmd::Rename {
            media,
            name: "Lead".into(),
        }),
    );
    assert_eq!(
        describe(&d, &renamed),
        vec![item("Media \"a\"", "renamed to \"Lead\"")]
    );

    // A removal counts the regions that used it (here deleted first), and
    // an item nothing used is just "removed".
    let events = d
        .all_events()
        .filter(|(_, e)| matches!(e.body, EventBody::AudioRegion { .. }))
        .map(|(_, e)| e.id)
        .collect::<Vec<_>>();
    let gone = run(&d, Command::Event(EventCmd::Delete { events }));
    let gone = run(
        &gone,
        Command::Media(MediaCmd::Remove {
            media,
            replacement: None,
        }),
    );
    let items = describe(&d, &gone);
    assert!(
        items.contains(&item("Media \"a\"", "removed, with 2 regions")),
        "{items:?}"
    );
    let unused = run(
        &gone,
        Command::Media(MediaCmd::Add {
            path: "Media/b.caf".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 1,
            content_hash: None,
            name: Some("Spare".into()),
            origin: None,
        }),
    );
    let removed = run(
        &unused,
        Command::Media(MediaCmd::Remove {
            media: MediaId(1),
            replacement: None,
        }),
    );
    assert_eq!(
        describe(&unused, &removed),
        vec![item("Media \"Spare\"", "removed")]
    );

    // Song info: the fields that changed, in the sheet's order.
    let info = run(
        &d,
        Command::Settings(SettingsCmd::SetInfo {
            info: SongInfo {
                title: Some("Night Drive".into()),
                original_artist: Some("Them".into()),
                artist: Some("Us".into()),
                ..SongInfo::default()
            },
        }),
    );
    assert_eq!(
        describe(&d, &info),
        vec![item(
            "The song",
            "song info changed (title, artist, original artist)"
        )]
    );
    // Clearing one is a change of that field alone.
    let cleared = run(
        &info,
        Command::Settings(SettingsCmd::SetInfo {
            info: SongInfo {
                title: Some("Night Drive".into()),
                artist: Some("Us".into()),
                ..SongInfo::default()
            },
        }),
    );
    assert_eq!(
        describe(&info, &cleared),
        vec![item("The song", "song info changed (original artist)")]
    );

    // The click: only what changed.
    let click = |on: bool, level_db: f64, mode: ClickMode| {
        Command::Settings(SettingsCmd::SetClick {
            click: ClickSettings { on, level_db, mode },
        })
    };
    let base = run(&d, click(false, -12.0, ClickMode::PlayAndRecord));
    let all = run(&base, click(true, -6.0, ClickMode::RecordOnly));
    assert_eq!(
        describe(&all, &base),
        vec![item(
            "The song",
            "click on → off, level −6.0 dB → −12.0 dB, mode record only → play and record"
        )]
    );
    let level = run(&base, click(false, -30.0, ClickMode::PlayAndRecord));
    assert_eq!(
        describe(&base, &level),
        vec![item("The song", "click level −12.0 dB → −30.0 dB")]
    );
    let on = run(&base, click(true, -12.0, ClickMode::PlayAndRecord));
    assert_eq!(
        describe(&base, &on),
        vec![item("The song", "click off → on")]
    );
}

/// Gap slice Task 20: a crossfade change on a region does not hide a
/// fade-out change made in the same plan.
#[test]
fn a_crossfade_change_still_says_the_fade_out() {
    use core_model::command::CrossfadeLength;

    let d = regions(&song(), 1, 1);
    let fade = Fade {
        length_frames: 0,
        shape: FadeShape::Linear,
    };
    let d = run(
        &d,
        Command::Audio(AudioCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(1),
            tick: Tick(500),
            media: MediaId(0),
            source_offset: 0,
            length: 1000,
            gain_db: 0.0,
            fade_in: fade,
            fade_out: fade,
        }),
    );
    let later = d
        .sequence(SeqId(0))
        .unwrap()
        .lane(LaneId(1))
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter(|e| matches!(e.body, EventBody::AudioRegion { .. }))
        .max_by_key(|e| e.tick)
        .unwrap()
        .id;
    let crossfade = |frames| {
        Command::Audio(AudioCmd::Crossfade {
            event: later,
            length: CrossfadeLength::Frames(frames),
            shape: FadeShape::Linear,
        })
    };
    let one = run(&d, crossfade(100));
    let two = run(&one, crossfade(200));
    let EventBody::AudioRegion { fade_in, .. } = two.event(later).unwrap().0.body else {
        panic!("a region");
    };
    // The same plan also gives the region a fade out.
    let both = run(
        &two,
        Command::Audio(AudioCmd::SetFades {
            event: later,
            fade_in,
            fade_out: Fade {
                length_frames: 240,
                shape: FadeShape::Linear,
            },
        }),
    );
    let items = describe(&one, &both);
    let said: Vec<&str> = items.iter().map(|i| i.change.as_str()).collect();
    assert!(said.iter().any(|c| c.contains("crossfade on")), "{items:?}");
    assert!(said.iter().any(|c| c.contains("fade out")), "{items:?}");
}

/// MIDI regions Task 17: lane 1 "Lead Vox" with a region `[0, 2 bars)`
/// named "Hook" and an unnamed one `[4 bars, 6 bars)`, seven notes each.
/// Returns the song and the two regions.
fn midi_regions_song() -> (Document, core_model::ids::EventId, core_model::ids::EventId) {
    use core_model::command::RegionCmd;
    let bar = 4 * PPQ;
    let d = song();
    let vox = lane_id(&d, "Lead Vox");
    let insert = |d: &Document, at: i64, name: Option<&str>| {
        let a = apply(
            d,
            &Command::Region(RegionCmd::Insert {
                seq: SeqId(0),
                lane: vox,
                tick: Tick(at),
                length: Tick(2 * bar),
                name: name.map(str::to_owned),
                events: (0..7)
                    .map(|i| {
                        EventSpec::new(
                            Tick(at + i * PPQ),
                            EventBody::note(60 + i as u8, 0x8000, Tick(PPQ / 2)),
                        )
                    })
                    .collect(),
            }),
        )
        .unwrap();
        let region = a
            .report
            .created
            .iter()
            .find_map(|id| match id {
                core_model::ids::AnyId::Event(e) => Some(*e),
                _ => None,
            })
            .unwrap();
        (a.doc, region)
    };
    let (d, hook) = insert(&d, 0, Some("Hook"));
    let (d, plain) = insert(&d, 4 * bar, None);
    (d, hook, plain)
}

#[test]
fn the_diff_counts_midi_regions() {
    use core_model::command::RegionCmd;
    let bar = 4 * PPQ;
    let (d, hook, plain) = midi_regions_song();
    let vox = lane_id(&d, "Lead Vox");
    // Made: the regions and their notes are counted.
    assert_eq!(
        describe(&song(), &d),
        vec![item(
            "Track 2, Lead Vox",
            "0 regions → 2 regions, 0 notes → 14 notes"
        )]
    );
    // A track deleted says what it held: "2 regions, 14 notes".
    let gone = run(
        &d,
        Command::Lane(LaneCmd::Remove {
            seq: SeqId(0),
            lane: vox,
        }),
    );
    assert_eq!(
        describe(&d, &gone),
        vec![item(
            "Track 2, Lead Vox",
            "deleted, with 2 regions and 14 notes"
        )]
    );
    let region = |c: RegionCmd| run(&d, Command::Region(c));
    let change = |after: &Document| -> String {
        let items = describe(&d, after);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].thing, "Track 2, Lead Vox");
        items[0].change.clone()
    };
    // A move is the region's, not its notes'.
    let moved = region(RegionCmd::Move {
        regions: vec![hook],
        delta: Tick(2 * bar),
        to_lane: None,
    });
    assert_eq!(change(&moved), "region \"Hook\" moved to 3.1.0");
    // An unnamed region is named by its track.
    let moved = region(RegionCmd::Move {
        regions: vec![plain],
        delta: Tick(bar),
        to_lane: None,
    });
    assert_eq!(change(&moved), "region \"Lead Vox\" moved to 6.1.0");
    let trimmed = region(RegionCmd::Trim {
        region: hook,
        start: Tick(0),
        length: Tick(bar),
    });
    assert_eq!(change(&trimmed), "region \"Hook\" trimmed");
    let split = region(RegionCmd::Split {
        regions: vec![hook],
        at: Tick(bar),
    });
    assert_eq!(
        change(&split),
        "2 regions → 3 regions, region \"Hook\" split at 2.1.0"
    );
    let renamed = region(RegionCmd::SetName {
        region: hook,
        name: Some("Chorus".into()),
    });
    assert_eq!(change(&renamed), "region \"Hook\" renamed to \"Chorus\"");
    let muted = run(
        &d,
        Command::Event(EventCmd::SetMute {
            events: vec![hook],
            mute: true,
        }),
    );
    assert_eq!(change(&muted), "region \"Hook\" muted");
    let unmuted = run(
        &muted,
        Command::Event(EventCmd::SetMute {
            events: vec![hook],
            mute: false,
        }),
    );
    assert_eq!(
        describe(&muted, &unmuted)[0].change,
        "region \"Hook\" unmuted"
    );
    let deleted = run(&d, Command::Event(EventCmd::Delete { events: vec![hook] }));
    assert_eq!(
        change(&deleted),
        "2 regions → 1 region, 14 notes → 7 notes, region \"Hook\" deleted"
    );
}

/// MIDI regions Task 18: a region's loop is worded as the menu names it.
#[test]
fn the_diff_words_a_region_loop() {
    use core_model::command::RegionCmd;
    use core_model::event::LoopCount;
    let (d, hook, _) = midi_regions_song();
    let looped = |d: &Document, loop_count| {
        run(
            d,
            Command::Region(RegionCmd::SetLoop {
                regions: vec![hook],
                loop_count,
            }),
        )
    };
    let change = |a: &Document, b: &Document| -> String {
        let items = describe(a, b);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].thing, "Track 2, Lead Vox");
        items[0].change.clone()
    };
    let four = looped(&d, LoopCount::Count(4));
    assert_eq!(change(&d, &four), "region \"Hook\" loops 4 times");
    let fill = looped(&four, LoopCount::Fill);
    assert_eq!(
        change(&four, &fill),
        "region \"Hook\" loops until the next region"
    );
    let off = looped(&fill, LoopCount::Count(1));
    assert_eq!(change(&fill, &off), "region \"Hook\" loop off");
}

/// MIDI regions Task 19: a join is worded as one, not as a trim and a
/// delete, and on Co-Producer's own track it takes nothing away.
#[test]
fn the_diff_words_a_join() {
    use core_model::command::RegionCmd;
    let bar = 4 * PPQ;
    let (d, hook, plain) = midi_regions_song();
    let join = |d: &Document, regions| run(d, Command::Region(RegionCmd::Join { regions }));
    let items = describe(&d, &join(&d, vec![hook, plain]));
    assert_eq!(
        items,
        vec![item(
            "Track 2, Lead Vox",
            "2 regions → 1 region, region \"Hook\" joined with region \"Lead Vox\""
        )]
    );
    // Three into one: the others are counted.
    let third = run(
        &d,
        Command::Region(RegionCmd::Insert {
            seq: SeqId(0),
            lane: lane_id(&d, "Lead Vox"),
            tick: Tick(8 * bar),
            length: Tick(bar),
            name: None,
            events: vec![],
        }),
    );
    let last = third
        .sequence(SeqId(0))
        .unwrap()
        .lanes
        .iter()
        .flat_map(|l| l.takes.iter().flat_map(|t| t.events.values()))
        .find(|e| e.tick == Tick(8 * bar))
        .unwrap()
        .id;
    assert_eq!(
        describe(&third, &join(&third, vec![hook, plain, last]))[0].change,
        "3 regions → 1 region, region \"Hook\" joined with 2 regions"
    );
    // On a track Co-Producer made, a join is its own; a delete is not.
    let made = acting(
        &song(),
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Ideas".into(),
            index: None,
        }),
    );
    let ideas = made
        .sequence(SeqId(0))
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.co_producer)
        .unwrap()
        .id;
    let mut own = made.clone();
    let mut ids = Vec::new();
    for at in [0, 2 * bar] {
        let a = apply(
            &own,
            &Command::Region(RegionCmd::Insert {
                seq: SeqId(0),
                lane: ideas,
                tick: Tick(at),
                length: Tick(bar),
                name: Some("Idea".into()),
                events: vec![EventSpec::new(
                    Tick(at),
                    EventBody::note(60, 0x8000, Tick(PPQ)),
                )],
            }),
        )
        .unwrap();
        ids.push(match a.report.created[0] {
            core_model::ids::AnyId::Event(e) => e,
            other => panic!("{other:?}"),
        });
        own = a.doc;
    }
    let joined = describe(&own, &join(&own, ids.clone()));
    assert_eq!(joined.len(), 1, "{joined:?}");
    assert!(joined[0].change.contains("joined with"), "{joined:?}");
    assert!(joined[0].co_producers, "{joined:?}");
    let deleted = describe(
        &own,
        &run(
            &own,
            Command::Event(EventCmd::Delete {
                events: vec![ids[1]],
            }),
        ),
    );
    assert!(!deleted[0].co_producers, "{deleted:?}");
}

/// Hide and Lock Tracks, Task 7: each flag in one word; neither takes work
/// away.
#[test]
fn the_sheet_names_hiding_and_locking() {
    let made = acting(
        &song(),
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Bass".into(),
            index: None,
        }),
    );
    let bass = lane_id(&made, "Bass (Co-Producer)");
    let n = made.sequence(SeqId(0)).unwrap().lanes.len();
    let track = format!("Track {n}, Bass (Co-Producer)");
    let hide = |d: &Document, hidden| {
        let (seq, lanes) = (SeqId(0), vec![bass]);
        run(d, Command::Lane(LaneCmd::SetHidden { seq, lanes, hidden }))
    };
    let lock = |d: &Document, locked| {
        let (seq, lanes) = (SeqId(0), vec![bass]);
        run(d, Command::Lane(LaneCmd::SetLocked { seq, lanes, locked }))
    };
    let hidden = hide(&made, true);
    let both = lock(&hidden, true);
    for (before, after, words) in [
        (&made, &hidden, "hidden"),
        (&hidden, &both, "locked"),
        (&made, &both, "hidden, locked"),
        (&both, &hidden, "unlocked"),
        (&hidden, &made, "shown"),
        (&both, &made, "shown, unlocked"),
    ] {
        assert_eq!(describe(before, after), vec![ours(&track, words)]);
    }
}

/// Step sequencer Task 6: sequence 0 with a pattern "Beat" of one bar on
/// lane 1 "Lead Vox": Kick `x...x...x...x...`, Snare `....x.......x...`
/// and Closed Hi-Hat, empty. Returns the song and the region.
fn pattern_song(d: &Document, lane: LaneId) -> (Document, core_model::ids::EventId) {
    use core_model::command::PatternCmd;
    let create = PatternCmd::Create {
        seq: SeqId(0),
        lane,
        tick: Tick(0),
        length: Tick(4 * PPQ),
        name: Some("Beat".into()),
    };
    let a = apply(d, &Command::Pattern(create)).unwrap();
    let core_model::ids::AnyId::Event(region) = a.report.created[0] else {
        panic!("{:?}", a.report);
    };
    let d = set_steps(&a.doc, region, 0, &[0, 4, 8, 12], true);
    (set_steps(&d, region, 1, &[4, 12], true), region)
}

/// The row at `index` of the pattern in `region`.
fn step_row(
    d: &Document,
    region: core_model::ids::EventId,
    index: usize,
) -> core_model::ids::StepRowId {
    d.event(region).unwrap().0.pattern().unwrap().rows[index].id
}

fn set_steps(
    d: &Document,
    region: core_model::ids::EventId,
    row: usize,
    steps: &[u8],
    on: bool,
) -> Document {
    use core_model::pattern::{NEW_HIT, Step};
    let step = Step {
        velocity: if on { NEW_HIT } else { 0 },
        repeats: 1,
    };
    let set = core_model::command::PatternCmd::SetSteps {
        region,
        row: step_row(d, region, row),
        steps: steps.iter().map(|i| (*i, step)).collect(),
    };
    run(d, Command::Pattern(set))
}

fn set_row(
    d: &Document,
    region: core_model::ids::EventId,
    row: usize,
    change: core_model::command::RowChange,
) -> Document {
    let row = step_row(d, region, row);
    let set = core_model::command::PatternCmd::SetRow {
        region,
        row,
        change,
    };
    run(d, Command::Pattern(set))
}

#[test]
fn the_diff_words_a_patterns_edits() {
    use core_model::command::{PatternCmd, RowChange};
    use core_model::pattern::StepSize;
    let base = song();
    let (d, region) = pattern_song(&base, lane_id(&base, "Lead Vox"));
    let change = |after: &Document| -> String {
        let items = describe(&d, after);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].thing, "Track 2, Lead Vox");
        items[0].change.clone()
    };
    let six = set_steps(&d, region, 0, &[1, 2, 3, 5, 6, 7], true);
    assert_eq!(change(&six), "region \"Beat\": 6 steps on in Kick");
    let one = set_steps(&d, region, 0, &[0, 1], false);
    assert_eq!(change(&one), "region \"Beat\": 1 step off in Kick");
    let row = |i, c| change(&set_row(&d, region, i, c));
    let none = RowChange::default;
    let quarters = RowChange {
        steps: Some(6),
        size: Some(StepSize::Quarter),
        ..none()
    };
    assert_eq!(
        row(0, quarters),
        "region \"Beat\": Kick is now 6 steps of 1/4, losing 2 that were on"
    );
    let single = RowChange {
        steps: Some(1),
        ..none()
    };
    assert_eq!(
        row(0, single),
        "region \"Beat\": Kick is now 1 step of 1/16, losing 3 that were on"
    );
    let named = RowChange {
        name: Some("Boom".into()),
        note: Some(35),
        ..none()
    };
    assert_eq!(
        row(0, named),
        "region \"Beat\": Row Kick renamed to \"Boom\", region \"Beat\": Boom plays B1, not C2"
    );
    let short = RowChange {
        hit_len: Some(80),
        mute: Some(true),
        ..none()
    };
    assert_eq!(
        row(1, short),
        "region \"Beat\": Snare hits are now 80 % long, region \"Beat\": Row Snare muted"
    );
    let edit = |c| change(&run(&d, Command::Pattern(c)));
    let snare = step_row(&d, region, 1);
    let remove = PatternCmd::RemoveRow { region, row: snare };
    assert_eq!(edit(remove), "region \"Beat\": Row Snare removed");
    let to = PatternCmd::MoveRow {
        region,
        row: snare,
        to: 0,
    };
    assert_eq!(edit(to), "region \"Beat\": Rows in a new order");
    let add = PatternCmd::AddRow {
        region,
        note: 50,
        name: "Tom\n".into(),
    };
    assert_eq!(
        edit(add),
        format!(
            "region \"Beat\": Row {} added",
            core_model::diff::shown_name("Tom\n")
        )
    );
    assert_eq!(
        edit(PatternCmd::SetSwing { region, swing: 58 }),
        "region \"Beat\": Swing is now 58"
    );
    // The hits stay, so only the kind changes.
    let regions = vec![region];
    let notes = run(&d, Command::Pattern(PatternCmd::ToNotes { regions }));
    assert_eq!(change(&notes), "region \"Beat\" converted to notes");
    let back = run(&notes, Command::Pattern(PatternCmd::FromNotes { region }));
    assert_eq!(
        describe(&notes, &back)[0].change,
        "region \"Beat\" made a pattern"
    );
}

/// The yes rests on these words, so they say what happens to the steps.
#[test]
fn the_diff_says_what_happens_to_a_rows_steps() {
    use core_model::command::PatternCmd;
    use core_model::pattern::{NEW_HIT, Step};
    let base = song();
    let (d, region) = pattern_song(&base, lane_id(&base, "Lead Vox"));
    let kick = step_row(&d, region, 0);
    let edit = |d: &Document, steps: &[(u8, u16, u8)]| {
        let step = |(i, velocity, repeats): &(u8, u16, u8)| {
            let (velocity, repeats) = (*velocity, *repeats);
            (*i, Step { velocity, repeats })
        };
        let set = PatternCmd::SetSteps {
            region,
            row: kick,
            steps: steps.iter().map(step).collect(),
        };
        run(d, Command::Pattern(set))
    };
    let words = |before: &Document, after: &Document| -> String {
        let items = describe(before, after);
        assert_eq!(items.len(), 1, "{items:?}");
        let change = items[0].change.strip_prefix("region \"Beat\": ");
        change.expect("the region's words").to_owned()
    };
    let hit = NEW_HIT;
    let (soft, loud) = (hit / 2, hit + 512);
    // The kick is on at 0, 4, 8 and 12.
    for (steps, want) in [
        (
            vec![(1, hit, 1), (2, hit, 1), (0, 0, 1)],
            "2 steps on, 1 off in Kick",
        ),
        (vec![(0, 0, 1), (4, 0, 1)], "2 steps off in Kick"),
        (
            vec![(0, soft, 1), (4, soft, 1), (8, soft, 1)],
            "3 steps quieter in Kick",
        ),
        (vec![(0, loud, 1)], "1 step louder in Kick"),
        (vec![(0, hit, 4)], "1 step with more repeats in Kick"),
        (vec![(1, 0, 3)], "1 silent step changed in Kick"),
        (
            vec![
                (1, hit, 1),
                (0, 0, 1),
                (4, soft, 1),
                (8, loud, 1),
                (12, hit, 2),
            ],
            "1 step on, 1 off, 1 louder, 1 quieter, 1 with more repeats in Kick",
        ),
        // A step changed twice is one step.
        (
            vec![(0, soft, 4), (4, hit, 4)],
            "1 step quieter with more repeats, 1 with more repeats in Kick",
        ),
        (
            vec![(0, loud, 2)],
            "1 step louder with more repeats in Kick",
        ),
    ] {
        assert_eq!(words(&d, &edit(&d, &steps)), want);
    }
    let rolled = edit(&d, &[(0, hit, 4)]);
    assert_eq!(
        words(&rolled, &edit(&rolled, &[(0, hit, 3)])),
        "1 step with fewer repeats in Kick"
    );
    assert_eq!(
        words(&rolled, &edit(&rolled, &[(0, soft, 1)])),
        "1 step quieter with fewer repeats in Kick"
    );
    let row = kick;
    let turned = run(
        &d,
        Command::Pattern(PatternCmd::Turn { region, row, by: 1 }),
    );
    assert_eq!(words(&d, &turned), "4 steps on, 4 off in Kick");
}

#[test]
fn removing_a_row_or_clearing_steps_counts_as_a_removal() {
    use core_model::command::{PatternCmd, RowChange};
    let made = acting(
        &song(),
        Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Ideas".into(),
            index: None,
        }),
    );
    let mut lanes = made.sequence(SeqId(0)).unwrap().lanes.iter();
    let ideas = lanes.find(|l| l.co_producer).unwrap().id;
    let (d, region) = pattern_song(&made, ideas);
    // Whether Co-Producer may do it on its own track without a yes.
    let free = |after: &Document| {
        let items = describe(&d, after);
        assert_eq!(items.len(), 1, "{items:?}");
        items[0].co_producers
    };
    let cmd = |c| run(&d, Command::Pattern(c));
    let steps = |n| RowChange {
        steps: Some(n),
        ..RowChange::default()
    };
    assert!(free(&set_steps(&d, region, 0, &[1], true)));
    assert!(!free(&set_steps(&d, region, 0, &[0], false)));
    // A roll with fewer repeats loses hits.
    let roll = |d: &Document, repeats| {
        let step = core_model::pattern::Step {
            velocity: core_model::pattern::NEW_HIT,
            repeats,
        };
        let set = PatternCmd::SetSteps {
            region,
            row: step_row(d, region, 0),
            steps: vec![(0, step)],
        };
        run(d, Command::Pattern(set))
    };
    let rolled = roll(&d, 4);
    assert!(free(&rolled));
    assert!(!describe(&rolled, &roll(&rolled, 3))[0].co_producers);
    assert!(describe(&rolled, &roll(&rolled, 5))[0].co_producers);
    // Shorter takes hits away only where there were some.
    assert!(free(&set_row(&d, region, 0, steps(13))));
    assert!(!free(&set_row(&d, region, 0, steps(12))));
    for i in [1, 2] {
        let row = step_row(&d, region, i);
        assert!(!free(&cmd(PatternCmd::RemoveRow { region, row })));
        assert!(free(&cmd(PatternCmd::MoveRow { region, row, to: 0 })));
    }
    // Turned, every hit is still there.
    let row = step_row(&d, region, 1);
    assert!(free(&cmd(PatternCmd::Turn { region, row, by: 1 })));
    // As notes, too.
    let regions = vec![region];
    assert!(free(&cmd(PatternCmd::ToNotes { regions })));
    let gone = run(
        &d,
        Command::Event(EventCmd::Delete {
            events: vec![region],
        }),
    );
    assert!(!free(&gone));
}

#[test]
fn a_deleted_pattern_is_deleted_not_joined() {
    use core_model::command::RegionCmd;
    let base = song();
    let vox = lane_id(&base, "Lead Vox");
    let (d, beat) = pattern_song(&base, vox);
    // An empty region after it.
    let a = apply(
        &d,
        &Command::Region(RegionCmd::Insert {
            seq: SeqId(0),
            lane: vox,
            tick: Tick(4 * PPQ),
            length: Tick(4 * PPQ),
            name: Some("Next".into()),
            events: vec![],
        }),
    )
    .unwrap();
    let core_model::ids::AnyId::Event(next) = a.report.created[0] else {
        panic!("{:?}", a.report);
    };
    // One goes, and the other grows over its place.
    let grown = |gone, kept| {
        let delete = EventCmd::Delete { events: vec![gone] };
        let after = run(&a.doc, Command::Event(delete));
        let trim = RegionCmd::Trim {
            region: kept,
            start: Tick(0),
            length: Tick(8 * PPQ),
        };
        describe(&a.doc, &run(&after, Command::Region(trim)))[0]
            .change
            .clone()
    };
    assert_eq!(
        grown(beat, next),
        "2 regions → 1 region, 6 notes → 0 notes, region \"Next\" trimmed, region \"Beat\" deleted"
    );
    assert_eq!(
        grown(next, beat),
        "2 regions → 1 region, 6 notes → 12 notes, region \"Beat\" trimmed, region \"Next\" deleted"
    );
}

#[test]
fn counts_include_a_patterns_hits() {
    let base = song();
    let vox = lane_id(&base, "Lead Vox");
    let (d, region) = pattern_song(&base, vox);
    assert_eq!(
        describe(&base, &d)[0].change,
        "0 regions → 1 region, 0 notes → 6 notes, pattern \"Beat\" added at 1.1.0"
    );
    let remove = LaneCmd::Remove {
        seq: SeqId(0),
        lane: vox,
    };
    assert_eq!(
        describe(&d, &run(&d, Command::Lane(remove)))[0].change,
        "deleted, with 1 region and 6 notes"
    );
    // A pattern's own words say what changed in it, not the count: other
    // notes are counted beside it as it was.
    let more = notes(&d, vox.0, 2);
    let edited = set_steps(&more, region, 0, &[1], true);
    assert_eq!(
        describe(&d, &edited)[0].change,
        "1 region → 2 regions, 6 notes → 8 notes, region \"Lead Vox\" added at 1.1.0, region \"Beat\": 1 step on in Kick"
    );
    // Half as long, it plays half.
    let trim = core_model::command::RegionCmd::Trim {
        region,
        start: Tick(0),
        length: Tick(2 * PPQ),
    };
    assert_eq!(
        describe(&d, &run(&d, Command::Region(trim)))[0].change,
        "6 notes → 3 notes, region \"Beat\" trimmed"
    );
    // A take that goes says so too.
    let take = LaneCmd::AddTake {
        seq: SeqId(0),
        lane: vox,
        name: "Take 2".into(),
    };
    let two = run(&d, Command::Lane(take));
    let old = d.lane(SeqId(0), vox).unwrap().active_take;
    let remove = LaneCmd::RemoveTake {
        seq: SeqId(0),
        lane: vox,
        take: old,
    };
    let said = describe(&two, &run(&two, Command::Lane(remove)))[0]
        .change
        .clone();
    assert!(
        said.contains("deleted, with 1 region and 6 notes"),
        "{said}"
    );
}

/// Two rows with one name are told apart by their place: as the composer
/// sees them now, or for a new row where it comes.
#[test]
fn rows_with_one_name_are_told_apart() {
    use core_model::command::{PatternCmd, RowChange};
    let base = song();
    let (d, region) = pattern_song(&base, lane_id(&base, "Lead Vox"));
    let named = |d: &Document, row, name: &str| {
        let name = Some(name.into());
        let change = RowChange {
            name,
            ..RowChange::default()
        };
        set_row(d, region, row, change)
    };
    let words = |before: &Document, after: &Document| -> String {
        let items = describe(before, after);
        assert_eq!(items.len(), 1, "{items:?}");
        items[0].change.replace("region \"Beat\": ", "")
    };
    let two = named(&d, 1, "Kick");
    assert_eq!(
        words(&two, &set_steps(&two, region, 1, &[0], true)),
        "1 step on in row 2, Kick"
    );
    assert_eq!(
        words(&two, &set_steps(&two, region, 2, &[0], true)),
        "1 step on in Closed Hi-Hat"
    );
    assert_eq!(
        words(&two, &named(&two, 0, "Boom")),
        "Row 1, Kick renamed to \"Boom\""
    );
    let mute = RowChange {
        mute: Some(true),
        steps: Some(8),
        ..RowChange::default()
    };
    assert_eq!(
        words(&two, &set_row(&two, region, 0, mute)),
        "Row 1, Kick is now 8 steps of 1/16, losing 2 that were on, Row 1, Kick muted"
    );
    let row = step_row(&two, region, 0);
    let gone = run(
        &two,
        Command::Pattern(PatternCmd::RemoveRow { region, row }),
    );
    assert_eq!(words(&two, &gone), "Row 1, Kick removed");
    let add = PatternCmd::AddRow {
        region,
        note: 35,
        name: "Kick".into(),
    };
    assert_eq!(
        words(&d, &run(&d, Command::Pattern(add))),
        "Row 4, Kick added"
    );
}

/// A new region says what it is and where, and that a loop "until next
/// region" ends with it: the count alone told the composer neither.
#[test]
fn a_new_region_says_where_and_what_loop_it_ends() {
    use core_model::command::{PatternCmd, RegionCmd};
    let base = song();
    let vox = lane_id(&base, "Lead Vox");
    let bar = 4 * PPQ;
    let insert = |d: &Document, at: i64, name: Option<&str>| {
        run(
            d,
            Command::Region(RegionCmd::Insert {
                seq: SeqId(0),
                lane: vox,
                tick: Tick(at * bar),
                length: Tick(bar),
                name: name.map(str::to_owned),
                events: vec![],
            }),
        )
    };
    let words = |before: &Document, after: &Document| describe(before, after)[0].change.clone();
    let (d, beat) = pattern_song(&base, vox);
    assert_eq!(
        words(&d, &insert(&d, 4, None)),
        "1 region → 2 regions, region \"Lead Vox\" added at 5.1.0"
    );
    let fill = |d: &Document, region| {
        run(
            d,
            Command::Region(RegionCmd::SetLoop {
                regions: vec![region],
                loop_count: core_model::event::LoopCount::Fill,
            }),
        )
    };
    let looped = fill(&insert(&d, 8, Some("End")), beat);
    assert_eq!(
        words(&looped, &insert(&looped, 4, Some("Fill"))),
        "2 regions → 3 regions, region \"Fill\" added at 5.1.0, region \"Beat\" now loops only until 5.1.0"
    );
    let create = PatternCmd::Create {
        seq: SeqId(0),
        lane: vox,
        tick: Tick(4 * bar),
        length: Tick(bar),
        name: None,
    };
    assert_eq!(
        words(&looped, &run(&looped, Command::Pattern(create))),
        "2 regions → 3 regions, pattern \"Lead Vox\" added at 5.1.0, region \"Beat\" now loops only until 5.1.0"
    );
    // After the loop's end, nothing ends.
    assert_eq!(
        words(&looped, &insert(&looped, 12, Some("Late"))),
        "2 regions → 3 regions, region \"Late\" added at 13.1.0"
    );
    // With nothing after the loop, a later region gives it longer.
    let last = fill(&d, beat);
    let longer = words(&last, &insert(&last, 400, Some("Far")));
    assert!(
        longer.ends_with("region \"Beat\" now loops until 401.1.0"),
        "{longer}"
    );
    // For more new regions the count says it; the loop still does.
    let both = insert(&insert(&looped, 4, Some("A")), 6, Some("B"));
    assert_eq!(
        words(&looped, &both),
        "2 regions → 4 regions, region \"Beat\" now loops only until 5.1.0"
    );
}

/// A plug-in's own settings, for a step that changes nothing else.
#[test]
fn a_plugins_settings_are_listed_when_nothing_else_changed() {
    let state = |d: &Document, slot: PluginInstanceId, bytes: &[u8]| {
        exec(
            d,
            vec![MixerCmd::SetPluginState {
                slot,
                bytes: std::sync::Arc::from(bytes),
            }],
        )
    };
    let d = mix();
    let kick = bus(&d, "Kick");
    let d = exec(&d, vec![add_insert(kick, "Test Comp")]);
    let slot = inserts(&d, kick)[0];
    let (a, b) = (state(&d, slot, b"a"), state(&d, slot, b"b"));
    assert_eq!(
        describe(&a, &b),
        vec![item("Strip Kick", "insert Test Comp settings changed")]
    );
    // With something to say, what the song stored besides is left out.
    let louder = exec(
        &b,
        vec![MixerCmd::SetGain {
            strip: kick,
            gain_db: -6.0,
        }],
    );
    assert_eq!(
        describe(&a, &louder),
        vec![item("Strip Kick", "volume 0.0 dB → −6.0 dB")]
    );
}
