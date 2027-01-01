//! What Bounce in Place takes: the channels a track sounds through, who
//! else sounds there, and the time it covers.

use core_model::command::{
    AudioCmd, Command, CrossfadeLength, EventCmd, GroupCmd, LaneCmd, MediaCmd, MixerCmd, RegionCmd,
    RoutingCmd, SequenceCmd, apply,
};
use core_model::document::{DestKind, Document, DocumentRepr};
use core_model::event::{EventBody, EventSpec, Fade, FadeShape, LoopCount};
use core_model::ids::{DestId, EventId, LaneId, OutputPathId, SeqId, StepRowId, StripId, VcaId};
use core_model::input_fx::{
    Arp, Euclid, EuclidOrder, EuclidSource, InputFx, InputFxKind, VelocityFx,
};
use core_model::lane::FxActsOn;
use core_model::mixer::{BUILTIN_SYNTH_REF, StripKind, Swatch};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::query::bounced::{
    Part, Taken, audible_copy, in_part, loose_notes_overlap, part_plays_on,
    plays_on_between_regions, strip_of_event, taken, with_overlaps,
};
use core_model::query::{ResolvedEvent, flatten};
use core_model::selection::ViewFilter;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};
use std::collections::BTreeSet;
use std::sync::Arc;

const Q: i64 = PPQ;
const SONG: SeqId = SeqId(0);

fn make(d: &mut Document, c: Command) {
    *d = apply(d, &c).unwrap().doc;
}

fn dest(d: &mut Document, name: &str, kind: DestKind) -> DestId {
    make(
        d,
        Command::Routing(RoutingCmd::AddDestination {
            name: name.into(),
            kind,
            default_patch: None,
        }),
    );
    *d.instruments().keys().next_back().unwrap()
}

fn endpoint(reference: &str) -> DestKind {
    DestKind::MidiEndpoint {
        endpoint_ref: reference.into(),
        group: 0,
        channel: 0,
    }
}

fn lane(d: &mut Document, seq: SeqId, to: Option<DestId>) -> LaneId {
    make(
        d,
        Command::Lane(LaneCmd::Add {
            seq,
            name: "Track".into(),
            index: None,
        }),
    );
    let lane = d.sequence(seq).unwrap().lanes.last().unwrap().id;
    set_dest(d, seq, lane, to);
    lane
}

fn set_dest(d: &mut Document, seq: SeqId, lane: LaneId, dest: Option<DestId>) {
    make(d, Command::Lane(LaneCmd::SetDest { seq, lane, dest }));
}

fn insert(d: &mut Document, seq: SeqId, lane: LaneId, events: Vec<EventSpec>) {
    make(d, Command::Event(EventCmd::Insert { seq, lane, events }));
}

fn note(beat: i64, beats: i64) -> EventSpec {
    EventSpec::new(Tick(beat * Q), EventBody::note(60, 100, Tick(beats * Q)))
}

/// A MIDI region of `beats` at `beat`, filled by one note.
fn region(d: &mut Document, lane: LaneId, beat: i64, beats: i64) -> EventId {
    make(
        d,
        Command::Region(RegionCmd::Insert {
            seq: SONG,
            lane,
            tick: Tick(beat * Q),
            length: Tick(beats * Q),
            name: None,
            events: vec![note(beat, beats)],
        }),
    );
    let take = d.lane(SONG, lane).unwrap().active().unwrap();
    take.events
        .values()
        .find(|e| e.tick == Tick(beat * Q) && matches!(e.body, EventBody::MidiRegion { .. }))
        .unwrap()
        .id
}

/// A song whose track 0 plays plug-in instrument 0.
fn song() -> (Document, LaneId, DestId) {
    let mut d = Document::new();
    make(
        &mut d,
        Command::Sequence(SequenceCmd::New {
            name: "Song".into(),
        }),
    );
    let keys = dest(&mut d, "Keys", DestKind::plugin("Keys"));
    let track = d.sequence(SONG).unwrap().lanes[0].id;
    set_dest(&mut d, SONG, track, Some(keys));
    (d, track, keys)
}

/// A second sequence with one track on `to`.
fn sub(d: &mut Document, to: DestId) -> (SeqId, LaneId) {
    make(
        d,
        Command::Sequence(SequenceCmd::New { name: "Sub".into() }),
    );
    let seq = *d.sequences().keys().next_back().unwrap();
    let inner = d.sequence(seq).unwrap().lanes[0].id;
    set_dest(d, seq, inner, Some(to));
    (seq, inner)
}

fn whole(lane: LaneId) -> Part {
    Part {
        lane,
        regions: None,
    }
}

fn flat(d: &Document) -> Vec<ResolvedEvent> {
    flatten(d, SONG, None, &ViewFilter::default())
        .unwrap()
        .collect()
}

fn take(d: &Document, part: &Part) -> Taken {
    taken(d, SONG, part, &flat(d))
}

fn strip(d: &Document, kind: StripKind) -> StripId {
    d.mixer().find_kind(kind).unwrap()
}

fn strips(t: &Taken) -> Vec<StripId> {
    t.channels.iter().map(|c| c.strip).collect()
}

fn beats(from: i64, to: i64) -> Option<(Tick, Tick)> {
    Some((Tick(from * Q), Tick(to * Q)))
}

fn audio_path(d: &mut Document, name: &str) -> OutputPathId {
    make(
        d,
        Command::Routing(RoutingCmd::AddOutput {
            name: name.into(),
            reference: name.into(),
        }),
    );
    *d.outputs().keys().next_back().unwrap()
}

/// Puts one second (2 beats) of audio at `beat` on `lane`, playing to `path`.
fn audio(d: &mut Document, lane: LaneId, path: OutputPathId, beat: i64) {
    make(
        d,
        Command::Lane(LaneCmd::SetOutput {
            seq: SONG,
            lane,
            output: Some(path),
        }),
    );
    make(
        d,
        Command::Media(MediaCmd::Add {
            path: format!("Media/{beat}.wav"),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 48_000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    );
    let media = *d.media().keys().next_back().unwrap();
    make(
        d,
        Command::Audio(AudioCmd::Insert {
            seq: SONG,
            lane,
            tick: Tick(beat * Q),
            media,
            source_offset: 0,
            length: 48_000,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
        }),
    );
}

#[test]
fn a_track_takes_its_channel() {
    let (mut d, track, keys) = song();
    insert(&mut d, SONG, track, vec![note(4, 1)]);
    let t = take(&d, &whole(track));
    assert_eq!(strips(&t), vec![strip(&d, StripKind::Instrument(keys))]);
    assert!(t.channels[0].others.is_empty());
    assert!(t.external.is_empty());
    assert_eq!(t.span, beats(4, 5));
}

#[test]
fn a_shared_instrument_names_the_other_track() {
    let (mut d, track, keys) = song();
    let two = lane(&mut d, SONG, Some(keys));
    insert(&mut d, SONG, track, vec![note(0, 1)]);
    insert(&mut d, SONG, two, vec![note(8, 1)]);
    let t = take(&d, &whole(track));
    assert_eq!(t.channels.len(), 1);
    assert_eq!(t.channels[0].others, BTreeSet::from([two]));
    assert_eq!(t.span, beats(0, 1), "the other track adds no time");
}

#[test]
fn every_output_of_the_instrument_is_a_channel() {
    let (mut d, track, keys) = song();
    let two = lane(&mut d, SONG, Some(keys));
    // Made in the other order: the outputs come back by number.
    for index in [3, 2] {
        make(
            &mut d,
            Command::Mixer(MixerCmd::AddInstrumentOutput {
                dest: keys,
                index,
                name: format!("Out {index}"),
            }),
        );
    }
    insert(&mut d, SONG, track, vec![note(0, 1)]);
    insert(&mut d, SONG, two, vec![note(0, 1)]);
    let t = take(&d, &whole(track));
    assert_eq!(
        strips(&t),
        vec![
            strip(&d, StripKind::Instrument(keys)),
            strip(&d, StripKind::InstrumentOutput(keys, 2)),
            strip(&d, StripKind::InstrumentOutput(keys, 3)),
        ]
    );
    for c in &t.channels {
        assert_eq!(c.others, BTreeSet::from([two]), "on every output");
    }
}

#[test]
fn an_event_with_its_own_destination_adds_a_channel() {
    let (mut d, track, keys) = song();
    let bass = dest(&mut d, "Bass", DestKind::plugin("Bass"));
    let mut own = note(2, 1);
    own.dest = Some(bass);
    insert(&mut d, SONG, track, vec![note(0, 1), own]);
    let t = take(&d, &whole(track));
    assert_eq!(
        strips(&t),
        vec![
            strip(&d, StripKind::Instrument(keys)),
            strip(&d, StripKind::Instrument(bass)),
        ]
    );
    assert_eq!(t.span, beats(0, 3));
}

#[test]
fn a_reference_adds_the_channels_inside_it() {
    let (mut d, track, _) = song();
    let bass = dest(&mut d, "Bass", DestKind::plugin("Bass"));
    let two = lane(&mut d, SONG, None);
    let (seq, inner) = sub(&mut d, bass);
    insert(&mut d, seq, inner, vec![note(1, 1)]);
    let at = |beat: i64| EventSpec::new(Tick(beat * Q), EventBody::reference(seq));
    insert(&mut d, SONG, track, vec![at(4)]);
    insert(&mut d, SONG, two, vec![at(8)]);
    let t = take(&d, &whole(track));
    assert_eq!(strips(&t), vec![strip(&d, StripKind::Instrument(bass))]);
    // The owner is the track holding the reference, not the one inside.
    assert_eq!(t.channels[0].others, BTreeSet::from([two]));
    assert_eq!(t.span, beats(5, 6));
}

#[test]
fn a_muted_region_is_not_taken() {
    let (mut d, track, _) = song();
    let bass = dest(&mut d, "Bass", DestKind::plugin("Bass"));
    region(&mut d, track, 0, 4);
    let muted = region(&mut d, track, 8, 4);
    let notes: Vec<EventId> = d
        .lane(SONG, track)
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter(|e| e.region == Some(muted))
        .map(|e| e.id)
        .collect();
    assert_eq!(notes.len(), 1);
    make(
        &mut d,
        Command::Event(EventCmd::SetDest {
            events: notes,
            dest: Some(bass),
        }),
    );
    assert_eq!(take(&d, &whole(track)).channels.len(), 2);
    make(
        &mut d,
        Command::Event(EventCmd::SetMute {
            events: vec![muted],
            mute: true,
        }),
    );
    let t = take(&d, &whole(track));
    assert_eq!(t.channels.len(), 1);
    assert_eq!(t.span, beats(0, 4));
}

#[test]
fn only_the_chosen_regions_count() {
    let (mut d, track, _) = song();
    region(&mut d, track, 0, 4);
    let second = region(&mut d, track, 8, 4);
    let part = Part {
        lane: track,
        regions: Some(BTreeSet::from([second])),
    };
    let t = take(&d, &part);
    assert_eq!(t.span, beats(8, 12));
    assert!(t.channels[0].others.is_empty(), "its own track is no other");
    let kept: Vec<bool> = flat(&d).iter().map(|e| in_part(&d, &part, e)).collect();
    assert_eq!(kept, vec![false, true]);
}

#[test]
fn a_chosen_audio_region_or_reference_counts_by_itself() {
    let (mut d, track, keys) = song();
    let path = audio_path(&mut d, "Out");
    audio(&mut d, track, path, 0);
    audio(&mut d, track, path, 4);
    let (seq, inner) = sub(&mut d, keys);
    insert(&mut d, seq, inner, vec![note(0, 1)]);
    let reference = EventSpec::new(Tick(8 * Q), EventBody::reference(seq));
    insert(&mut d, SONG, track, vec![reference]);
    let chosen = |tick: i64| {
        let events = &d.lane(SONG, track).unwrap().active().unwrap().events;
        let id = events.values().find(|e| e.tick == Tick(tick * Q));
        Part {
            lane: track,
            regions: Some(BTreeSet::from([id.unwrap().id])),
        }
    };
    assert_eq!(take(&d, &chosen(4)).span, beats(4, 6));
    assert_eq!(take(&d, &chosen(8)).span, beats(8, 9));
}

#[test]
fn a_looped_region_ends_after_its_last_pass() {
    let (mut d, track, _) = song();
    let r = region(&mut d, track, 0, 1);
    make(
        &mut d,
        Command::Region(RegionCmd::SetLoop {
            regions: vec![r],
            loop_count: LoopCount::Count(4),
        }),
    );
    assert_eq!(take(&d, &whole(track)).span, beats(0, 4));
}

#[test]
fn audio_paths_come_after_the_instruments() {
    let (mut d, track, keys) = song();
    let other = lane(&mut d, SONG, None);
    let path = audio_path(&mut d, "Out");
    audio(&mut d, track, path, 0);
    audio(&mut d, other, path, 4);
    let synth = dest(&mut d, "Synth", endpoint(BUILTIN_SYNTH_REF));
    let mut own = note(6, 1);
    own.dest = Some(synth);
    insert(&mut d, SONG, track, vec![own, note(8, 1)]);
    let t = take(&d, &whole(track));
    assert_eq!(
        strips(&t),
        vec![
            strip(&d, StripKind::Instrument(keys)),
            strip(&d, StripKind::BuiltinSynth),
            strip(&d, StripKind::AudioPath(path)),
        ]
    );
    let others: Vec<usize> = t.channels.iter().map(|c| c.others.len()).collect();
    assert_eq!(others, vec![0, 0, 1]);
    assert_eq!(t.span, beats(0, 9));
}

#[test]
fn an_external_instrument_is_listed() {
    let (mut d, track, _) = song();
    let ext = dest(&mut d, "Ext", endpoint("port:1"));
    set_dest(&mut d, SONG, track, Some(ext));
    insert(&mut d, SONG, track, vec![note(0, 1)]);
    let t = take(&d, &whole(track));
    assert!(t.channels.is_empty());
    assert_eq!(t.external, BTreeSet::from([ext]));
    assert_eq!(strip_of_event(&d, &flat(&d)[0]), None);
}

#[test]
fn an_empty_track_has_no_span() {
    let (mut d, track, keys) = song();
    let t = take(&d, &whole(track));
    assert!(t.channels.is_empty());
    assert_eq!(t.span, None);
    // Controllers make no sound, and a note with no destination plays
    // nothing.
    let cc = EventBody::Cc { index: 1, value: 0 };
    insert(&mut d, SONG, track, vec![EventSpec::new(Tick(0), cc)]);
    assert_eq!(
        strip_of_event(&d, &flat(&d)[0]),
        Some(strip(&d, StripKind::Instrument(keys)))
    );
    let loose = lane(&mut d, SONG, None);
    insert(&mut d, SONG, loose, vec![note(0, 1)]);
    for l in [track, loose] {
        let t = take(&d, &whole(l));
        assert!(t.channels.is_empty());
        assert_eq!(t.span, None);
    }
}

#[test]
fn the_copy_keeps_other_mutes() {
    let (mut d, one, keys) = song();
    let two = lane(&mut d, SONG, Some(keys));
    let three = lane(&mut d, SONG, Some(keys));
    let flags = |lane, mute, solo| {
        Command::Lane(LaneCmd::SetFlags {
            seq: SONG,
            lane,
            mute,
            solo,
            arm: None,
        })
    };
    make(&mut d, flags(one, Some(true), None));
    make(&mut d, flags(two, Some(true), None));
    make(&mut d, flags(three, None, Some(true)));
    let channel = strip(&d, StripKind::Instrument(keys));
    make(
        &mut d,
        Command::Mixer(MixerCmd::SetSolo {
            strip: channel,
            solo: true,
        }),
    );
    make(
        &mut d,
        Command::Mixer(MixerCmd::SetMute {
            strip: channel,
            mute: true,
        }),
    );
    make(
        &mut d,
        Command::Groups(GroupCmd::NewVca {
            name: "VCA".into(),
            colour: Swatch::Red,
            members: vec![channel],
        }),
    );
    let vca: VcaId = *d.mixer().vcas().keys().next().unwrap();
    make(
        &mut d,
        Command::Groups(GroupCmd::SetVcaSolo { vca, solo: true }),
    );
    let before = d.clone();

    let copy = audible_copy(&d, SONG, &[whole(one)]);
    let lanes = &copy.sequence(SONG).unwrap().lanes;
    let muted: Vec<LaneId> = lanes.iter().filter(|l| l.mute).map(|l| l.id).collect();
    assert_eq!(muted, vec![two]);
    assert!(lanes.iter().all(|l| !l.solo));
    assert!(copy.mixer().strips().values().all(|s| !s.solo));
    assert!(copy.mixer().vcas().values().all(|v| !v.solo));
    assert!(copy.mixer().strip(channel).unwrap().mute, "mutes stay");
    assert_eq!(d, before);
}

#[test]
fn the_copy_keeps_a_solo_inside_a_reference() {
    let (mut d, track, keys) = song();
    let (seq, soloed) = sub(&mut d, keys);
    let plain = lane(&mut d, seq, Some(keys));
    insert(&mut d, seq, soloed, vec![note(0, 1)]);
    insert(&mut d, seq, plain, vec![note(2, 1)]);
    let reference = EventSpec::new(Tick(4 * Q), EventBody::reference(seq));
    insert(&mut d, SONG, track, vec![reference]);
    for (seq, lane) in [(SONG, track), (seq, soloed)] {
        make(
            &mut d,
            Command::Lane(LaneCmd::SetFlags {
                seq,
                lane,
                mute: None,
                solo: Some(true),
                arm: None,
            }),
        );
    }
    let copy = audible_copy(&d, SONG, &[whole(track)]);
    assert!(!copy.lane(SONG, track).unwrap().solo);
    let heard: Vec<(Tick, LaneId)> = flat(&copy)
        .iter()
        .map(|e| (e.tick, e.path.last().unwrap().lane))
        .collect();
    assert_eq!(heard, vec![(Tick(4 * Q), soloed)]);
}

#[test]
fn what_is_silent_in_the_song_is_not_taken_from_the_copy() {
    let (mut d, track, keys) = song();
    let ext = dest(&mut d, "Ext", endpoint("port:1"));
    let (seq, inner) = sub(&mut d, keys);
    let muted_inner = lane(&mut d, seq, Some(ext));
    insert(&mut d, seq, inner, vec![note(0, 1)]);
    insert(&mut d, seq, muted_inner, vec![note(2, 1)]);
    let reference = EventSpec::new(Tick(4 * Q), EventBody::reference(seq));
    insert(&mut d, SONG, track, vec![reference]);
    let muted = lane(&mut d, SONG, Some(keys));
    let heard = lane(&mut d, SONG, Some(keys));
    insert(&mut d, SONG, muted, vec![note(0, 1)]);
    insert(&mut d, SONG, heard, vec![note(0, 1)]);
    // The part's own track is muted too, and is taken all the same.
    for (seq, lane) in [(SONG, track), (SONG, muted), (seq, muted_inner)] {
        make(
            &mut d,
            Command::Lane(LaneCmd::SetFlags {
                seq,
                lane,
                mute: Some(true),
                solo: None,
                arm: None,
            }),
        );
    }
    let part = whole(track);
    let copy = audible_copy(&d, SONG, std::slice::from_ref(&part));
    let t = taken(&d, SONG, &part, &flat(&copy));
    assert_eq!(strips(&t), vec![strip(&d, StripKind::Instrument(keys))]);
    assert_eq!(t.channels[0].others, BTreeSet::from([heard]));
    assert!(t.external.is_empty());
    assert_eq!(t.span, beats(4, 5));
}

#[test]
fn a_note_cut_at_its_regions_end_ends_there() {
    let (mut d, track, _) = song();
    make(
        &mut d,
        Command::Region(RegionCmd::Insert {
            seq: SONG,
            lane: track,
            tick: Tick(0),
            length: Tick(4 * Q),
            name: None,
            events: vec![note(2, 8)],
        }),
    );
    // The song goes on, so only the region's end cuts the note.
    let two = lane(&mut d, SONG, None);
    insert(&mut d, SONG, two, vec![note(15, 1)]);
    assert_eq!(take(&d, &whole(track)).span, beats(2, 4));
}

#[test]
fn a_reference_inside_a_reference_belongs_to_the_top_one() {
    let (mut d, track, keys) = song();
    let two = lane(&mut d, SONG, None);
    let (deep, deep_lane) = sub(&mut d, keys);
    let (middle, middle_lane) = sub(&mut d, keys);
    let at = |beat: i64, seq| EventSpec::new(Tick(beat * Q), EventBody::reference(seq));
    insert(&mut d, deep, deep_lane, vec![note(1, 1)]);
    insert(&mut d, middle, middle_lane, vec![at(4, deep)]);
    insert(&mut d, SONG, track, vec![at(0, middle), at(16, middle)]);
    insert(&mut d, SONG, two, vec![at(8, middle)]);
    let top = d.lane(SONG, track).unwrap().active().unwrap();
    let second = top.events.values().find(|e| e.tick == Tick(16 * Q));
    let part = Part {
        lane: track,
        regions: Some(BTreeSet::from([second.unwrap().id])),
    };
    let t = take(&d, &part);
    assert_eq!(strips(&t), vec![strip(&d, StripKind::Instrument(keys))]);
    assert_eq!(t.channels[0].others, BTreeSet::from([two]));
    assert_eq!(t.span, beats(21, 22));
}

#[test]
fn a_chosen_region_on_a_looped_track_is_taken_on_every_pass() {
    let (mut d, track, keys) = song();
    region(&mut d, track, 0, 1);
    let second = region(&mut d, track, 4, 1);
    make(
        &mut d,
        Command::Lane(LaneCmd::SetLength {
            seq: SONG,
            lane: track,
            length: Some(Tick(8 * Q)),
            looped: true,
            locked: false,
        }),
    );
    // Another track makes the song 16 beats long: two passes.
    let two = lane(&mut d, SONG, Some(keys));
    insert(&mut d, SONG, two, vec![note(15, 1)]);
    let part = Part {
        lane: track,
        regions: Some(BTreeSet::from([second])),
    };
    let ours: Vec<Tick> = flat(&d)
        .iter()
        .filter(|e| in_part(&d, &part, e))
        .map(|e| e.tick)
        .collect();
    assert_eq!(ours, vec![Tick(4 * Q), Tick(12 * Q)]);
    assert_eq!(take(&d, &part).span, beats(4, 13));
}

/// A song with an audio track and one long media item.
fn audio_song() -> (Document, LaneId) {
    let (mut d, _, _) = song();
    let track = lane(&mut d, SONG, None);
    let path = audio_path(&mut d, "Out");
    make(
        &mut d,
        Command::Lane(LaneCmd::SetOutput {
            seq: SONG,
            lane: track,
            output: Some(path),
        }),
    );
    make(
        &mut d,
        Command::Media(MediaCmd::Add {
            path: "Media/long.wav".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 480_000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    );
    (d, track)
}

/// An audio region of `frames` at `tick` (120 BPM: 24 000 frames a beat).
fn clip(d: &mut Document, lane: LaneId, tick: i64, frames: u64) -> EventId {
    let before: BTreeSet<EventId> = ids(d, lane);
    make(
        d,
        Command::Audio(AudioCmd::Insert {
            seq: SONG,
            lane,
            tick: Tick(tick),
            media: *d.media().keys().next().unwrap(),
            source_offset: 0,
            length: frames,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
        }),
    );
    *ids(d, lane).difference(&before).next().unwrap()
}

fn ids(d: &Document, lane: LaneId) -> BTreeSet<EventId> {
    let take = d.lane(SONG, lane).unwrap().active().unwrap();
    take.events.values().map(|e| e.id).collect()
}

fn mute(d: &mut Document, event: EventId) {
    make(
        d,
        Command::Event(EventCmd::SetMute {
            events: vec![event],
            mute: true,
        }),
    );
}

/// What a bounce of region `chosen` alone takes along.
fn along(d: &Document, lane: LaneId, chosen: EventId) -> BTreeSet<EventId> {
    let part = Part {
        lane,
        regions: Some(BTreeSet::from([chosen])),
    };
    let copy = audible_copy(d, SONG, std::slice::from_ref(&part));
    let got = with_overlaps(d, SONG, &part, &flat(&copy));
    assert_eq!(got.lane, lane);
    got.regions.unwrap()
}

/// Choosing any of `group` takes exactly `group`.
#[track_caller]
fn assert_together(d: &Document, lane: LaneId, group: &[EventId]) {
    for id in group {
        let want: BTreeSet<EventId> = group.iter().copied().collect();
        assert_eq!(along(d, lane, *id), want, "from {id}");
    }
}

#[test]
fn overlapping_audio_regions_go_together() {
    let (mut d, track) = audio_song();
    let a = clip(&mut d, track, 0, 24_000);
    let b = clip(&mut d, track, Q / 2, 24_000);
    let far = clip(&mut d, track, 8 * Q, 24_000);
    assert_together(&d, track, &[a, b]);
    assert_together(&d, track, &[far]);
    make(
        &mut d,
        Command::Audio(AudioCmd::Crossfade {
            event: b,
            length: CrossfadeLength::Frames(400),
            shape: FadeShape::Linear,
        }),
    );
    assert_together(&d, track, &[a, b]);
    // The track's own mute changes nothing.
    make(
        &mut d,
        Command::Lane(LaneCmd::SetFlags {
            seq: SONG,
            lane: track,
            mute: Some(true),
            solo: None,
            arm: None,
        }),
    );
    assert_together(&d, track, &[a, b]);
}

#[test]
fn a_region_inside_another_and_a_chain_go_together() {
    let (mut d, track) = audio_song();
    // B is inside A, and C overlaps only A's end, after B.
    let a = clip(&mut d, track, 0, 48_000);
    let b = clip(&mut d, track, Q / 2, 6_000);
    let c = clip(&mut d, track, 3 * Q / 2, 24_000);
    assert_together(&d, track, &[a, b, c]);
    // A chain: each overlaps only the next.
    let x = clip(&mut d, track, 8 * Q, 30_000);
    let y = clip(&mut d, track, 9 * Q, 30_000);
    let z = clip(&mut d, track, 10 * Q, 30_000);
    assert_together(&d, track, &[x, y, z]);
}

#[test]
fn a_muted_region_neither_joins_nor_connects() {
    let (mut d, track) = audio_song();
    let x = clip(&mut d, track, 0, 30_000);
    let y = clip(&mut d, track, Q, 30_000);
    let z = clip(&mut d, track, 2 * Q, 30_000);
    mute(&mut d, y);
    assert_together(&d, track, &[x]);
    assert_together(&d, track, &[z]);
}

#[test]
fn regions_that_touch_stay_apart() {
    let (mut d, track) = audio_song();
    // A tick between two frames: both halves round.
    let whole = clip(&mut d, track, 0, 48_000);
    make(
        &mut d,
        Command::Audio(AudioCmd::Split {
            event: whole,
            at: Tick(Q / 2 + 1),
        }),
    );
    let halves: Vec<EventId> = ids(&d, track).into_iter().collect();
    assert_eq!(halves.len(), 2);
    for half in halves {
        assert_together(&d, track, &[half]);
    }
    // One frame over the next region is rounding; two are an overlap.
    let one = clip(&mut d, track, 8 * Q, 24_001);
    let next = clip(&mut d, track, 9 * Q, 24_002);
    let last = clip(&mut d, track, 10 * Q, 24_000);
    assert_together(&d, track, &[one]);
    assert_together(&d, track, &[next, last]);
}

#[test]
fn references_and_other_tracks_do_not_join() {
    let (mut d, track) = audio_song();
    make(
        &mut d,
        Command::Sequence(SequenceCmd::New { name: "Sub".into() }),
    );
    let sub = *d.sequences().keys().next_back().unwrap();
    let two = lane(&mut d, SONG, None);
    let a = clip(&mut d, track, 0, 48_000);
    clip(&mut d, two, 0, 48_000);
    let reference = EventSpec::new(Tick(Q), EventBody::reference(sub));
    insert(&mut d, SONG, track, vec![reference]);
    let r = *ids(&d, track).iter().find(|id| **id != a).unwrap();
    assert_together(&d, track, &[a]);
    assert_together(&d, track, &[r]);
}

#[test]
fn a_whole_track_stays_whole() {
    let (mut d, track) = audio_song();
    clip(&mut d, track, 0, 24_000);
    clip(&mut d, track, Q / 2, 24_000);
    let part = whole(track);
    assert_eq!(with_overlaps(&d, SONG, &part, &flat(&d)), part);
}

fn effects(d: &mut Document, lane: LaneId, chain: Vec<InputFx>, acts_on: FxActsOn) {
    make(
        d,
        Command::Lane(LaneCmd::SetInputFx {
            seq: SONG,
            lane,
            chain,
        }),
    );
    make(
        d,
        Command::Lane(LaneCmd::SetFxActsOn {
            seq: SONG,
            lane,
            acts_on,
        }),
    );
}

#[test]
fn midi_regions_go_together_only_under_playback_effects() {
    let (mut d, track, _) = song();
    let a = region(&mut d, track, 0, 4);
    let b = region(&mut d, track, 2, 4);
    let touching = region(&mut d, track, 6, 2);
    let looped = region(&mut d, track, 12, 1);
    let under = region(&mut d, track, 14, 2);
    let muted = region(&mut d, track, 5, 2);
    mute(&mut d, muted);
    make(
        &mut d,
        Command::Region(RegionCmd::SetLoop {
            regions: vec![looped],
            loop_count: LoopCount::Count(3),
        }),
    );
    let arp = InputFx::new(InputFxKind::Arpeggiator(Arp::default()));
    let off = InputFx {
        bypass: true,
        ..arp.clone()
    };
    for (chain, on) in [
        (vec![], FxActsOn::Playback),
        (vec![off], FxActsOn::Playback),
        (vec![arp.clone()], FxActsOn::Input),
    ] {
        effects(&mut d, track, chain, on);
        for id in [a, b, touching, looped, under] {
            assert_together(&d, track, &[id]);
        }
    }
    effects(&mut d, track, vec![arp], FxActsOn::Playback);
    assert_together(&d, track, &[a, b]);
    assert_together(&d, track, &[touching]);
    assert_together(&d, track, &[looped, under]);
}

fn own_pattern() -> Vec<InputFx> {
    vec![InputFx::new(InputFxKind::Euclidean(Euclid {
        source: EuclidSource::Own { pitch: 36 },
        ..Euclid::default()
    }))]
}

/// A pattern of its own with no hits.
fn silent_pattern() -> Vec<InputFx> {
    vec![InputFx::new(InputFxKind::Euclidean(Euclid {
        source: EuclidSource::Own { pitch: 36 },
        hits: 0,
        ..Euclid::default()
    }))]
}

fn latched_arp() -> Vec<InputFx> {
    vec![InputFx::new(InputFxKind::Arpeggiator(Arp {
        latch: true,
        ..Arp::default()
    }))]
}

fn latched_pattern() -> Vec<InputFx> {
    vec![InputFx::new(InputFxKind::Euclidean(Euclid {
        source: EuclidSource::Held {
            order: EuclidOrder::Up,
            latch: true,
        },
        ..Euclid::default()
    }))]
}

/// The song is 16 beats long: another track ends it.
fn effect_song() -> (Document, LaneId, DestId, LaneId) {
    let (mut d, track, keys) = song();
    let bass = dest(&mut d, "Bass", DestKind::plugin("Bass"));
    let two = lane(&mut d, SONG, Some(bass));
    insert(&mut d, SONG, two, vec![note(15, 1)]);
    (d, track, keys, two)
}

#[test]
fn a_pattern_of_its_own_is_something_to_play() {
    let (mut d, track, keys, _) = effect_song();
    effects(&mut d, track, own_pattern(), FxActsOn::Playback);
    let t = take(&d, &whole(track));
    assert_eq!(strips(&t), vec![strip(&d, StripKind::Instrument(keys))]);
    assert_eq!(t.span, beats(0, 16));
    // One note does not end it.
    insert(&mut d, SONG, track, vec![note(4, 1)]);
    assert_eq!(take(&d, &whole(track)).span, beats(0, 16));
    // On live input or bypassed it is silent.
    let mut off = own_pattern();
    off[0].bypass = true;
    for (chain, on) in [(own_pattern(), FxActsOn::Input), (off, FxActsOn::Playback)] {
        effects(&mut d, track, chain, on);
        assert_eq!(take(&d, &whole(track)).span, beats(4, 5));
    }
    // An external instrument is named, so it can be refused.
    let ext = dest(&mut d, "Ext", endpoint("port:1"));
    let loose = lane(&mut d, SONG, Some(ext));
    effects(&mut d, loose, own_pattern(), FxActsOn::Playback);
    let t = take(&d, &whole(loose));
    assert!(t.channels.is_empty());
    assert_eq!(t.external, BTreeSet::from([ext]));
    assert_eq!(t.span, beats(0, 16));
}

#[test]
fn a_latched_effect_plays_from_its_first_note_to_the_songs_end() {
    let (mut d, track, _, _) = effect_song();
    for chain in [latched_arp(), latched_pattern()] {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert_eq!(take(&d, &whole(track)).span, None, "no note to hold");
    }
    insert(&mut d, SONG, track, vec![note(4, 1)]);
    for chain in [latched_arp(), latched_pattern()] {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert_eq!(take(&d, &whole(track)).span, beats(4, 16));
    }
    let arp = vec![InputFx::new(InputFxKind::Arpeggiator(Arp::default()))];
    effects(&mut d, track, arp, FxActsOn::Playback);
    assert_eq!(take(&d, &whole(track)).span, beats(4, 5));
}

#[test]
fn a_track_that_only_effects_play_is_another_user() {
    let (mut d, track, keys, two) = effect_song();
    insert(&mut d, SONG, track, vec![note(4, 1)]);
    let three = lane(&mut d, SONG, Some(keys));
    effects(&mut d, three, own_pattern(), FxActsOn::Playback);
    let t = take(&d, &whole(track));
    assert_eq!(t.channels[0].others, BTreeSet::from([three]));
    assert_eq!(t.span, beats(4, 5), "it adds no time");
    assert!(take(&d, &whole(two)).channels[0].others.is_empty());
    // With no note to hold, or no hit to play, it is silent.
    for chain in [latched_arp(), latched_pattern(), silent_pattern()] {
        effects(&mut d, three, chain.clone(), FxActsOn::Playback);
        let t = take(&d, &whole(track));
        assert!(t.channels[0].others.is_empty(), "{chain:?}");
        let t = take(&d, &whole(three));
        assert!(t.channels.is_empty(), "{chain:?}");
        assert_eq!(t.span, None, "{chain:?}");
    }
    effects(&mut d, three, own_pattern(), FxActsOn::Playback);
    let flags = |lane| {
        Command::Lane(LaneCmd::SetFlags {
            seq: SONG,
            lane,
            mute: Some(true),
            solo: None,
            arm: None,
        })
    };
    // Muted, it is silent; a muted part plays all the same.
    make(&mut d, flags(three));
    assert!(take(&d, &whole(track)).channels[0].others.is_empty());
    effects(&mut d, three, own_pattern(), FxActsOn::Playback);
    let part = whole(three);
    let copy = audible_copy(&d, SONG, std::slice::from_ref(&part));
    for doc in [&d, &copy] {
        assert_eq!(taken(doc, SONG, &part, &flat(&copy)).span, beats(0, 16));
    }
}

#[test]
fn which_tracks_play_on_between_regions() {
    let (mut d, track, _, _) = effect_song();
    let plays_on = |d: &Document| plays_on_between_regions(d.lane(SONG, track).unwrap());
    assert!(!plays_on(&d));
    for chain in [own_pattern(), latched_arp(), latched_pattern()] {
        effects(&mut d, track, chain.clone(), FxActsOn::Playback);
        assert!(plays_on(&d), "{chain:?}");
        effects(&mut d, track, chain.clone(), FxActsOn::Input);
        assert!(!plays_on(&d), "on live input");
        let off = chain.into_iter().map(|f| InputFx { bypass: true, ..f });
        effects(&mut d, track, off.collect(), FxActsOn::Playback);
        assert!(!plays_on(&d), "bypassed");
    }
    let arp = InputFx::new(InputFxKind::Arpeggiator(Arp::default()));
    let held = InputFx::new(InputFxKind::Euclidean(Euclid {
        source: EuclidSource::Held {
            order: EuclidOrder::Up,
            latch: false,
        },
        ..Euclid::default()
    }));
    effects(&mut d, track, vec![arp, held], FxActsOn::Playback);
    assert!(!plays_on(&d));
    effects(&mut d, track, silent_pattern(), FxActsOn::Playback);
    assert!(!plays_on(&d), "no hits");
}

/// An effect that hears overlapping notes as one chord.
fn chord_effects() -> [Vec<InputFx>; 2] {
    let held = Euclid::default();
    [
        vec![InputFx::new(InputFxKind::Arpeggiator(Arp::default()))],
        vec![InputFx::new(InputFxKind::Euclidean(held))],
    ]
}

/// Effects that treat each note alone.
fn note_effects() -> Vec<InputFx> {
    [
        InputFxKind::Transpose { semitones: 12 },
        InputFxKind::Velocity(VelocityFx::default()),
        InputFxKind::Chord { intervals: vec![7] },
    ]
    .map(InputFx::new)
    .into()
}

#[test]
fn effects_on_single_notes_do_not_join_regions() {
    let (mut d, track, _) = song();
    let a = region(&mut d, track, 0, 4);
    let b = region(&mut d, track, 2, 4);
    for chain in [note_effects(), own_pattern()] {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert_together(&d, track, &[a]);
        assert_together(&d, track, &[b]);
    }
    for chain in chord_effects() {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert_together(&d, track, &[a, b]);
    }
}

/// The one reference on `lane` at `beat`.
fn reference(d: &mut Document, lane: LaneId, beat: i64, seq: SeqId) -> EventId {
    let before = ids(d, lane);
    let spec = EventSpec::new(Tick(beat * Q), EventBody::reference(seq));
    insert(d, SONG, lane, vec![spec]);
    *ids(d, lane).difference(&before).next().unwrap()
}

#[test]
fn a_reference_in_the_chord_goes_along() {
    let (mut d, track, keys) = song();
    // One bar long.
    let (seq, inner) = sub(&mut d, keys);
    insert(&mut d, seq, inner, vec![note(0, 4)]);
    let bass = dest(&mut d, "Bass", DestKind::plugin("Bass"));
    let (other, inner) = sub(&mut d, bass);
    insert(&mut d, other, inner, vec![note(0, 4)]);
    let a = region(&mut d, track, 0, 4);
    let r = reference(&mut d, track, 2, seq);
    let b = region(&mut d, track, 8, 4);
    // It plays another instrument, past the effects.
    let past = reference(&mut d, track, 9, other);
    for id in [a, r, b, past] {
        assert_together(&d, track, &[id]);
    }
    for chain in chord_effects() {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert_together(&d, track, &[a, r]);
        assert_together(&d, track, &[b]);
        assert_together(&d, track, &[past]);
    }
}

/// Puts `spec` on `lane` in no region, as an old song has it.
fn loose(d: &mut Document, lane: LaneId, spec: EventSpec) {
    let mut repr = DocumentRepr::from(d.clone());
    let e = spec.with_id(EventId(repr.counters.event));
    repr.counters.event += 1;
    let lanes = &mut repr.sequences[0].lanes;
    let l = lanes.iter_mut().find(|l| l.id == lane).unwrap();
    let active = l.active_take;
    let take = l.takes.iter_mut().find(|t| t.id == active).unwrap();
    take.events.insert(e.key(), e);
    *d = Document::from_parts(repr).unwrap();
}

#[test]
fn loose_notes_in_the_chord_are_told() {
    let (mut d, track, _) = song();
    let bass = dest(&mut d, "Bass", DestKind::plugin("Bass"));
    let a = region(&mut d, track, 0, 4);
    let b = region(&mut d, track, 8, 4);
    let c = region(&mut d, track, 16, 4);
    loose(&mut d, track, note(3, 2));
    // It only touches B, and one in C plays another instrument.
    loose(&mut d, track, note(7, 1));
    let mut own = note(17, 1);
    own.dest = Some(bass);
    loose(&mut d, track, own);
    let told = |d: &Document, regions: Option<EventId>| {
        let part = Part {
            lane: track,
            regions: regions.map(|r| BTreeSet::from([r])),
        };
        loose_notes_overlap(d, SONG, &part, &flat(d))
    };
    for chain in [vec![], note_effects()] {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert!(!told(&d, Some(a)), "nothing mixes the notes");
    }
    for chain in chord_effects() {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert!(told(&d, Some(a)));
        assert!(!told(&d, Some(b)));
        assert!(!told(&d, Some(c)));
        assert!(!told(&d, None), "the whole track has them");
    }
}

#[test]
fn audio_that_overlaps_only_on_a_later_faster_pass_goes_together() {
    let (mut d, track) = audio_song();
    let flags = Command::Lane(LaneCmd::SetLength {
        seq: SONG,
        lane: track,
        length: Some(Tick(8 * Q)),
        looped: true,
        locked: false,
    });
    make(&mut d, flags);
    // Two beats long at 120 BPM and four at 240: A reaches B, and B does
    // not reach the third.
    let a = clip(&mut d, track, 0, 48_000);
    let b = clip(&mut d, track, 3 * Q, 24_000);
    let far = clip(&mut d, track, 6 * Q, 6_000);
    // Two passes.
    let two = lane(&mut d, SONG, None);
    insert(&mut d, SONG, two, vec![note(15, 1)]);
    for id in [a, b, far] {
        assert_together(&d, track, &[id]);
    }
    let points = [(0, 120), (8, 240)];
    let points = points.map(|(beat, bpm)| TempoPoint::hold(Tick(beat * Q), Bpm::whole(bpm)));
    make(
        &mut d,
        Command::Sequence(SequenceCmd::SetTempo {
            seq: SONG,
            tempo: TempoMap::new(points.into()).unwrap(),
        }),
    );
    assert_together(&d, track, &[a, b]);
    assert_together(&d, track, &[far]);
}

/// A latched effect holds only the notes that go through it.
#[test]
fn a_part_whose_notes_pass_no_latched_effect_does_not_play_on() {
    let (mut d, track, keys, _) = effect_song();
    let bass = dest(&mut d, "Sub Bass", DestKind::plugin("Sub Bass"));
    let (seq, inner) = sub(&mut d, bass);
    insert(&mut d, seq, inner, vec![note(0, 4)]);
    let past = reference(&mut d, track, 4, seq);
    let (seq, inner) = sub(&mut d, keys);
    insert(&mut d, seq, inner, vec![note(0, 4)]);
    let through = reference(&mut d, track, 4, seq);
    let part = |id| Part {
        lane: track,
        regions: Some(BTreeSet::from([id])),
    };
    let on = |d: &Document, p: &Part| part_plays_on(d, d.lane(SONG, track).unwrap(), p, &flat(d));
    for chain in [latched_arp(), latched_pattern()] {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert!(!on(&d, &part(past)));
        assert_eq!(take(&d, &part(past)).span, beats(4, 8));
        for p in [part(through), whole(track)] {
            assert!(on(&d, &p));
            assert_eq!(take(&d, &p).span, beats(4, 16));
        }
    }
    // A pattern of its own is heard whatever is chosen.
    effects(&mut d, track, own_pattern(), FxActsOn::Playback);
    assert!(on(&d, &part(past)));
    effects(&mut d, track, vec![], FxActsOn::Playback);
    assert!(!on(&d, &part(through)));
}

/// A pattern region of four beats at `beat`, with a hit on each, whose row
/// plays on `to`, or on the track's instrument as the track does.
fn steps(d: &mut Document, lane: LaneId, beat: i64, to: Option<DestId>) -> EventId {
    let before = ids(d, lane);
    let hit = Step {
        velocity: 40_000,
        repeats: 1,
    };
    let row = StepRow {
        id: StepRowId(1),
        name: "Kick".into(),
        note: 36,
        dest: to,
        mute: false,
        size: StepSize::Quarter,
        hit_len: 50,
        steps: vec![hit; 4],
    };
    let body = EventBody::MidiRegion {
        length: Tick(4 * Q),
        name: None,
        loop_count: LoopCount::Count(1),
        fill_cap: None,
        pattern: Some(Arc::new(StepPattern {
            phase: Tick(0),
            swing: 50,
            rows: vec![row],
        })),
    };
    insert(d, SONG, lane, vec![EventSpec::new(Tick(beat * Q), body)]);
    *ids(d, lane).difference(&before).next().unwrap()
}

/// A hit leads to its region, which is in no region; it is no loose note.
#[test]
fn a_patterns_hits_are_not_loose_notes() {
    let (mut d, track, _) = song();
    let a = steps(&mut d, track, 0, None);
    let b = steps(&mut d, track, 8, None);
    let told = |d: &Document, id| {
        let part = Part {
            lane: track,
            regions: Some(BTreeSet::from([id])),
        };
        loose_notes_overlap(d, SONG, &part, &flat(d))
    };
    for chain in chord_effects() {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert!(!told(&d, a) && !told(&d, b));
    }
    loose(&mut d, track, note(1, 2));
    for chain in chord_effects() {
        effects(&mut d, track, chain, FxActsOn::Playback);
        assert!(told(&d, a), "a real one is told");
        assert!(!told(&d, b));
    }
}

/// A row with a route of its own plays past the track's MIDI effects, also
/// when that is the track's own instrument.
#[test]
fn a_row_with_its_own_route_passes_no_effect() {
    let (mut d, track, keys, _) = effect_song();
    let past = steps(&mut d, track, 0, Some(keys));
    let through = steps(&mut d, track, 8, None);
    for chain in [latched_arp(), latched_pattern()] {
        effects(&mut d, track, chain, FxActsOn::Playback);
        for (id, on, span) in [
            (past, false, (Tick(0), Tick(3 * Q + Q / 2))),
            (through, true, (Tick(8 * Q), Tick(16 * Q))),
        ] {
            let p = Part {
                lane: track,
                regions: Some(BTreeSet::from([id])),
            };
            let l = d.lane(SONG, track).unwrap();
            assert_eq!(part_plays_on(&d, l, &p, &flat(&d)), on);
            assert_eq!(take(&d, &p).span, Some(span));
        }
    }
}
