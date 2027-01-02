//! Bounce in Place, Task 3: a schedule that plays only the chosen parts on
//! the channels they are taken from, with everything else as it was.

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{BAR, Builder, Q, cc32, demo_audio_document};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::schedule::{CompileOptions, PlayOnly, Schedule, TargetKind, TargetTable, compile};
use core_model::automation::AutomationTarget;
use core_model::command::{
    AudioCmd, Command, CrossfadeLength, EventCmd, LaneCmd, RegionCmd, RoutingCmd,
};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, Fade, FadeShape};
use core_model::ids::{AnyId, DestId, EventId, LaneId, MediaId, SeqId};
use core_model::input_fx::{Arp, Euclid, EuclidSource, InputFx, InputFxKind};
use core_model::lane::FxActsOn;
use core_model::mixer::{PluginRef, StripKind};
use core_model::mpe::MpeConfig;
use core_model::query::bounced::{Part, with_overlaps};
use core_model::query::flatten;
use core_model::selection::ViewFilter;
use core_model::shape::SegmentShape;
use core_model::time::Tick;
use std::collections::{BTreeMap, BTreeSet};

const SR: f64 = 48_000.0;
/// Frames of a quarter at 120 BPM.
const QF: u64 = 24_000;

fn compiled(doc: &Document, seq: SeqId, only: Option<PlayOnly>) -> Schedule {
    let mut opts = CompileOptions::new(SR);
    opts.only = only;
    let mut table = TargetTable::new();
    compile(doc, seq, &opts, &mut |k: &TargetKind| {
        table.intern(k.clone()).map(Ok)
    })
    .unwrap()
    .0
}

/// `(frame, pitch)` of the schedule's note-ons.
fn ons(s: &Schedule) -> Vec<(u64, u8)> {
    s.entries
        .iter()
        .filter_map(|e| match *s.bytes(&e.msg) {
            [st, p, v] if st & 0xF0 == 0x90 && v > 0 => Some((e.frame, p)),
            _ => None,
        })
        .collect()
}

/// The parts of `lane` (all of it, or `regions`) on the strips of `kinds`.
fn only(b: &Builder, lane: LaneId, regions: Option<&[EventId]>, kinds: &[StripKind]) -> PlayOnly {
    PlayOnly {
        parts: vec![Part {
            lane,
            regions: regions.map(|r| r.iter().copied().collect()),
        }],
        strips: kinds.iter().map(|k| b.strip_of(*k).unwrap()).collect(),
    }
}

fn plugin(b: &mut Builder, name: &str) -> DestId {
    b.plugin_dest(name, PluginRef::from_legacy("test:synth"))
        .unwrap()
        .0
}

/// Tracks "One" (60 at beat 0) and "Two" (64 at beat 1) on one instrument.
fn shared() -> (Builder, SeqId, LaneId, LaneId, DestId) {
    let mut b = Builder::new();
    let pad = plugin(&mut b, "Pad");
    let (seq, one) = b.sequence("Song", "One", Some(pad)).unwrap();
    let two = b.lane(seq, "Two", Some(pad)).unwrap();
    b.notes(seq, one, &[(0, 60, 0x8000, Q)]).unwrap();
    b.notes(seq, two, &[(Q, 64, 0x8000, Q)]).unwrap();
    (b, seq, one, two, pad)
}

#[test]
fn another_track_on_the_instrument_is_silent() {
    let (b, seq, one, _, pad) = shared();
    assert_eq!(ons(&compiled(b.doc(), seq, None)), [(0, 60), (QF, 64)]);
    let o = only(&b, one, None, &[StripKind::Instrument(pad)]);
    assert_eq!(ons(&compiled(b.doc(), seq, Some(o))), [(0, 60)]);
}

#[test]
fn the_other_tracks_controller_stays() {
    let (mut b, seq, one, two, pad) = shared();
    let cc = EventBody::Cc {
        index: 7,
        value: cc32(90),
    };
    b.event(seq, two, Q, cc).unwrap();
    let program = EventBody::Program {
        program: 5,
        bank: None,
    };
    b.event(seq, two, 2 * Q, program).unwrap();
    let sysex = EventBody::SysEx {
        data: vec![1, 2].into(),
        eight_bit: false,
    };
    b.event(seq, two, 3 * Q, sysex).unwrap();
    let o = only(&b, one, None, &[StripKind::Instrument(pad)]);
    let s = compiled(b.doc(), seq, Some(o));
    let rest: Vec<(u64, Vec<u8>)> = s
        .entries
        .iter()
        .map(|e| (e.frame, s.bytes(&e.msg).to_vec()))
        .filter(|(_, m)| !matches!(m[0] & 0xF0, 0x80 | 0x90))
        .collect();
    assert_eq!(
        rest,
        [
            (QF, vec![0xB0, 7, 90]),
            (2 * QF, vec![0xC0, 5]),
            (3 * QF, vec![0xF0, 1, 2, 0xF7]),
        ]
    );
    assert_eq!(ons(&s), [(0, 60)]);
}

/// On an MPE instrument poly pressure belongs to its note: without it, it
/// would go to the whole zone, which the song never does.
#[test]
fn another_tracks_poly_pressure_goes_with_its_note_on_an_mpe_instrument() {
    let (mut b, seq, one, two, pad) = shared();
    let pressure = |pitch| EventBody::PolyPressure {
        pitch,
        value: cc32(64),
    };
    b.event(seq, one, Q / 2, pressure(60)).unwrap();
    b.event(seq, two, Q + Q / 2, pressure(64)).unwrap();
    let o = only(&b, one, None, &[StripKind::Instrument(pad)]);
    let sent = |doc: &Document, only| -> Vec<(u64, Vec<u8>)> {
        let s = compiled(doc, seq, only);
        let bytes = s
            .entries
            .iter()
            .map(|e| (e.frame, s.bytes(&e.msg).to_vec()));
        bytes.collect()
    };
    // A plain instrument gets the message as any controller.
    let plain = sent(b.doc(), Some(o.clone()));
    assert!(
        plain.contains(&(QF + QF / 2, vec![0xA0, 64, 64])),
        "{plain:?}"
    );

    b.run(Command::Routing(RoutingCmd::SetMpe {
        dest: pad,
        mpe: Some(MpeConfig::default()),
    }))
    .unwrap();
    let got = sent(b.doc(), Some(o));
    let pressed: Vec<&(u64, Vec<u8>)> = got.iter().filter(|(_, m)| m[0] & 0xF0 == 0xD0).collect();
    assert!(pressed.iter().any(|(f, m)| (*f, m[1]) == (QF / 2, 64)));
    b.run(Command::Lane(LaneCmd::Remove { seq, lane: two }))
        .unwrap();
    assert_eq!(got, sent(b.doc(), None), "as without the other track");
}

#[test]
fn a_key_track_still_plays() {
    let (mut b, seq, one, _, pad) = shared();
    let kick = plugin(&mut b, "Kick");
    let key = b.lane(seq, "Key", Some(kick)).unwrap();
    b.notes(seq, key, &[(2 * Q, 36, 0x8000, Q)]).unwrap();
    let o = only(&b, one, None, &[StripKind::Instrument(pad)]);
    assert_eq!(
        ons(&compiled(b.doc(), seq, Some(o))),
        [(0, 60), (2 * QF, 36)]
    );
}

#[test]
fn a_region_not_chosen_is_silent_and_its_automation_plays() {
    let mut b = Builder::new();
    let pad = plugin(&mut b, "Pad");
    let (seq, lane) = b.sequence("Song", "One", Some(pad)).unwrap();
    let strip = b.strip_of(StripKind::Instrument(pad)).unwrap();
    let mut region = |bar: i64, pitch: u8| {
        let at = Tick(bar * BAR);
        b.run(Command::Region(RegionCmd::Insert {
            seq,
            lane,
            tick: at,
            length: Tick(BAR),
            name: None,
            events: vec![EventSpec::new(at, EventBody::note(pitch, 0x8000, Tick(Q)))],
        }))
        .unwrap();
        // Regions hold no automation: the points under it are the track's.
        let point = EventBody::Automation {
            target: AutomationTarget::StripFader(strip),
            value: 0.5,
            shape: SegmentShape::Hold,
        };
        b.event(seq, lane, bar * BAR + Q, point).unwrap();
        let take = b.doc().lane(seq, lane).unwrap().active().unwrap();
        take.events
            .values()
            .find(|e| e.tick == at && matches!(e.body, EventBody::MidiRegion { .. }))
            .unwrap()
            .id
    };
    region(0, 60);
    let second = region(1, 62);
    let o = only(&b, lane, Some(&[second]), &[StripKind::Instrument(pad)]);
    let s = compiled(b.doc(), seq, Some(o));
    assert_eq!(ons(&s), [(4 * QF, 62)]);
    let frames: Vec<u64> = s
        .automation
        .lanes()
        .iter()
        .flat_map(|l| s.automation.points(l))
        .map(|p| p.frame)
        .collect();
    assert_eq!(frames, [QF, 5 * QF]);
}

#[test]
fn another_audio_track_on_the_same_output_is_silent() {
    let mut b = Builder::new();
    let (seq, one) = b.sequence("Song", "One", None).unwrap();
    let two = b.lane(seq, "Two", None).unwrap();
    let key = b.lane(seq, "Key", None).unwrap();
    let mut output = |name: &str| {
        let add = RoutingCmd::AddOutput {
            name: name.into(),
            reference: name.into(),
        };
        let r = b.run(Command::Routing(add)).unwrap();
        r.created
            .iter()
            .find_map(|id| match id {
                AnyId::Output(o) => Some(*o),
                _ => None,
            })
            .unwrap()
    };
    let (main, side) = (output("Main"), output("Side"));
    for (n, (lane, out)) in [(one, main), (two, main), (key, side)]
        .into_iter()
        .enumerate()
    {
        b.run(Command::Lane(LaneCmd::SetOutput {
            seq,
            lane,
            output: Some(out),
        }))
        .unwrap();
        let media = b.media(&format!("Media/{n}.caf"), 480_000, 2).unwrap();
        let f = Fade::default();
        b.region(seq, lane, 0, media, 0, QF, 0.0, f, f).unwrap();
    }
    let o = only(&b, one, None, &[StripKind::AudioPath(main)]);
    let s = compiled(b.doc(), seq, Some(o));
    let media = |path| -> Vec<MediaId> { s.audio.segments(path).iter().map(|s| s.media).collect() };
    assert_eq!(media(main), [MediaId(0)]);
    assert_eq!(media(side), [MediaId(2)]);
}

#[test]
fn a_nested_sequence_is_split_by_its_top_track() {
    let mut b = Builder::new();
    let pad = plugin(&mut b, "Pad");
    let (riff, inner) = b.sequence("Riff", "In", Some(pad)).unwrap();
    b.notes(riff, inner, &[(0, 60, 0x8000, Q)]).unwrap();
    let (seq, one) = b.sequence("Song", "One", None).unwrap();
    let two = b.lane(seq, "Two", None).unwrap();
    b.reference(seq, one, BAR, riff, 1, 0).unwrap();
    b.reference(seq, two, 0, riff, 1, 0).unwrap();
    assert_eq!(ons(&compiled(b.doc(), seq, None)), [(0, 60), (4 * QF, 60)]);
    let o = only(&b, one, None, &[StripKind::Instrument(pad)]);
    assert_eq!(ons(&compiled(b.doc(), seq, Some(o))), [(4 * QF, 60)]);
}

fn playback_fx(b: &mut Builder, seq: SeqId, lane: LaneId, kind: InputFxKind) {
    b.run(Command::Lane(LaneCmd::SetInputFx {
        seq,
        lane,
        chain: vec![InputFx::new(kind)],
    }))
    .unwrap();
    b.run(Command::Lane(LaneCmd::SetFxActsOn {
        seq,
        lane,
        acts_on: FxActsOn::Playback,
    }))
    .unwrap();
}

/// The messages two bars of `doc` send, as `(frame, bytes)`.
fn played(doc: &Document, seq: SeqId, only: Option<PlayOnly>) -> Vec<(u64, Vec<u8>)> {
    let sinks = OfflineSinks::new(100_000);
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(SR), Box::new(sinks)).unwrap();
    engine.set_play_only(only);
    engine.load(doc, seq).unwrap();
    let mut be = OfflineBackend::new(SR, 256);
    be.start(renderer).unwrap();
    engine.play().unwrap();
    be.run_frames(8 * 24_000);
    log.drain()
        .into_iter()
        .map(|r| (r.frame, r.bytes().to_vec()))
        .collect()
}

fn note_ons(log: &[(u64, Vec<u8>)]) -> Vec<(u64, u8)> {
    log.iter()
        .filter(|(_, m)| m[0] & 0xF0 == 0x90 && m[2] > 0)
        .map(|(f, m)| (*f, m[1]))
        .collect()
}

/// Track "One": an arpeggio over a held chord on the built-in synth, with
/// a last note at bar 4. Track "Two" is empty and plays there too.
fn arpeggio() -> (Builder, SeqId, LaneId, LaneId) {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, one) = b.sequence("Song", "One", Some(synth)).unwrap();
    let two = b.lane(seq, "Two", Some(synth)).unwrap();
    let chord = [60, 64, 67].map(|p| (0, p, 0x8000, BAR));
    b.notes(seq, one, &chord).unwrap();
    b.notes(seq, one, &[(3 * BAR, 30, 0x8000, Q)]).unwrap();
    playback_fx(&mut b, seq, one, InputFxKind::Arpeggiator(Arp::default()));
    (b, seq, one, two)
}

#[test]
fn playback_midi_effects_run_on_what_is_left() {
    let (mut b, seq, one, two) = arpeggio();
    let notes = [(0, 72, 0x8000, BAR), (Q, 76, 0x8000, BAR)];
    b.notes(seq, two, &notes).unwrap();
    playback_fx(&mut b, seq, two, InputFxKind::Arpeggiator(Arp::default()));
    let o = only(&b, one, None, &[StripKind::BuiltinSynth]);
    let all = note_ons(&played(b.doc(), seq, None));
    let got = note_ons(&played(b.doc(), seq, Some(o)));
    b.run(Command::Lane(LaneCmd::Remove { seq, lane: two }))
        .unwrap();
    let want = note_ons(&played(b.doc(), seq, None));
    assert_eq!(want.len(), 16, "{want:?}");
    assert_eq!(got, want);
    assert!(all.len() > want.len());
}

/// A pattern effect with a note of its own needs no event to sound.
#[test]
fn another_tracks_own_pattern_is_silent_and_its_controller_stays() {
    let (mut b, seq, one, two) = arpeggio();
    let own = Euclid {
        source: EuclidSource::Own { pitch: 36 },
        ..Euclid::default()
    };
    playback_fx(&mut b, seq, two, InputFxKind::Euclidean(own));
    let cc = EventBody::Cc {
        index: 7,
        value: cc32(90),
    };
    b.event(seq, two, Q, cc).unwrap();
    let is_own = |log: &[(u64, Vec<u8>)]| note_ons(log).iter().any(|n| n.1 == 36);
    assert!(is_own(&played(b.doc(), seq, None)));

    let synth = [StripKind::BuiltinSynth];
    let log = played(b.doc(), seq, Some(only(&b, one, None, &synth)));
    assert!(!is_own(&log), "{log:?}");
    assert_eq!(note_ons(&log).len(), 16);
    assert!(log.contains(&(QF, vec![0xB0, 7, 90])), "{log:?}");
    // The chosen track's own pattern plays, and so does a key's.
    let log = played(b.doc(), seq, Some(only(&b, two, None, &synth)));
    assert!(is_own(&log));
    let log = played(b.doc(), seq, Some(only(&b, one, None, &[])));
    assert!(is_own(&log));
}

/// FNV-1a over everything the demo song's schedule sends and plays.
fn fingerprint(s: &Schedule) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
    };
    for e in s.entries.iter() {
        add(&e.frame.to_le_bytes());
        add(&[e.target.0]);
        add(s.bytes(&e.msg));
    }
    for (path, segments) in s.audio.paths() {
        add(&path.0.to_le_bytes());
        for g in segments {
            for v in [g.start, g.frames, g.media.0, g.file_frame] {
                add(&v.to_le_bytes());
            }
        }
    }
    add(&s.length_frames.to_le_bytes());
    h
}

#[test]
fn without_a_filter_nothing_changes() {
    let doc = demo_audio_document().unwrap();
    let song = doc.sequences().values().find(|s| s.name == "Song").unwrap();
    assert_eq!(CompileOptions::new(SR).only, None);
    let s = compiled(&doc, song.id, None);
    assert!(!s.entries.is_empty() && !s.audio.is_empty());
    // Taken from the compiler before it had a filter.
    assert_eq!(fingerprint(&s), 0x0f0e_f7a0_7253_bdc9);
    // A filter that takes no channel keeps everything.
    let all = PlayOnly {
        parts: Vec::new(),
        strips: Default::default(),
    };
    assert_eq!(compiled(&doc, song.id, Some(all)), s);
}

/// What each schedule frame sounds: `(media, file frame, gain)` of every
/// segment there, in order.
fn sounds(s: &Schedule) -> BTreeMap<u64, Vec<(u64, u64, u32)>> {
    let mut out: BTreeMap<u64, Vec<_>> = BTreeMap::new();
    for g in s.audio.paths().flat_map(|(_, segments)| segments) {
        for k in 0..g.frames {
            let f = g.file_frame + k;
            let at = out.entry(g.start + k).or_default();
            at.push((g.media.0, f, g.gain_at(f).to_bits()));
        }
    }
    for v in out.values_mut() {
        v.sort_unstable();
    }
    out
}

/// The frames where a bounce of region `chosen` and the regions that go
/// with it, plus the song with those muted, differ from the song.
fn changed(b: &Builder, seq: SeqId, lane: LaneId, chosen: EventId) -> Vec<u64> {
    let part = Part {
        lane,
        regions: Some([chosen].into()),
    };
    let flat: Vec<_> = flatten(b.doc(), seq, None, &ViewFilter::default())
        .unwrap()
        .collect();
    let part = with_overlaps(b.doc(), seq, &part, &flat);
    let taken = part.regions.clone().unwrap();
    let path = b.doc().lane(seq, lane).unwrap().audio_out.unwrap();
    let only = PlayOnly {
        parts: vec![part],
        strips: [b.strip_of(StripKind::AudioPath(path)).unwrap()].into(),
    };
    let song = sounds(&compiled(b.doc(), seq, None));
    let mut both = sounds(&compiled(b.doc(), seq, Some(only)));
    assert!(!both.is_empty());
    let mut stays = b.clone();
    stays
        .run(Command::Event(EventCmd::SetMute {
            events: taken.into_iter().collect(),
            mute: true,
        }))
        .unwrap();
    let rest = sounds(&compiled(stays.doc(), seq, None));
    assert!(!rest.is_empty());
    for (f, mut v) in rest {
        let at = both.entry(f).or_default();
        at.append(&mut v);
        at.sort_unstable();
    }
    let frames: BTreeSet<u64> = song.keys().chain(both.keys()).copied().collect();
    frames
        .into_iter()
        .filter(|f| song.get(f) != both.get(f))
        .collect()
}

/// An audio track with regions `(tick, frames)`, each of its own media, and
/// one more at beat 8, which overlaps nothing.
fn clips(regions: &[(i64, u64)]) -> (Builder, SeqId, LaneId, Vec<EventId>) {
    let mut b = Builder::new();
    let (seq, lane) = b.sequence("Song", "Audio", None).unwrap();
    let f = Fade::default();
    let ids = regions
        .iter()
        .chain(&[(8 * Q, 3_000)])
        .enumerate()
        .map(|(n, (tick, frames))| {
            let m = b.media(&format!("Media/{n}.caf"), 480_000, 2).unwrap();
            b.region(seq, lane, *tick, m, 0, *frames, 0.0, f, f)
                .unwrap()
        })
        .collect();
    (b, seq, lane, ids)
}

/// The print and what stays are the song, frame by frame, whichever of the
/// overlapping regions is chosen.
#[test]
fn overlapping_regions_bounce_as_in_the_song() {
    // An eighth of a beat is 3 000 frames.
    let e = Q / 8;
    for regions in [
        vec![(0, 6_000), (e, 6_000)],
        vec![(0, 9_000), (e, 3_000)],
        vec![(0, 4_000), (e, 4_000), (2 * e, 4_000)],
    ] {
        let (mut b, seq, lane, ids) = clips(&regions);
        for crossfaded in [false, true] {
            if crossfaded {
                for later in &ids[1..regions.len()] {
                    b.run(Command::Audio(AudioCmd::Crossfade {
                        event: *later,
                        length: CrossfadeLength::Frames(800),
                        shape: FadeShape::EqualPower,
                    }))
                    .unwrap();
                }
            }
            for id in &ids {
                let got = changed(&b, seq, lane, *id);
                assert_eq!(got, [0u64; 0], "{regions:?}, {crossfaded}, {id}");
            }
        }
    }
}

/// Two halves of a split stay apart. Each then meets silence at the cut, so
/// each ramps there: the left half's last 71 frames and the right half's
/// first 72 (the 72nd from the end is at full level).
#[test]
fn a_split_differs_only_in_the_ramps_at_the_cut() {
    let (mut b, seq, lane, ids) = clips(&[(0, 12_000)]);
    b.run(Command::Audio(AudioCmd::Split {
        event: ids[0],
        at: Tick(Q / 4),
    }))
    .unwrap();
    let take = b.doc().lane(seq, lane).unwrap().active().unwrap();
    let halves: Vec<EventId> = take
        .events
        .values()
        .filter(|e| e.tick < Tick(8 * Q))
        .map(|e| e.id)
        .collect();
    assert_eq!(halves.len(), 2);
    let ramps: Vec<u64> = (6_000 - 71..6_000 + 72).collect();
    for half in halves {
        assert_eq!(changed(&b, seq, lane, half), ramps);
    }
}
