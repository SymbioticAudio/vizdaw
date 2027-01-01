//! A MIDI region that loops until the next region, with none after it, in a
//! song that plays another sequence: every export counts what the song's end
//! cuts off that sequence, and must not play the loop to the end of time to
//! do it.
//!
//! The allocator here refuses to pass [`LIMIT`], so a failure ends this test
//! program instead of taking the machine's memory.

use core_engine::fixtures::{BAR, Builder, Q};
use core_io::aaf::export::{AafOptions, Fps, Stereo};
use core_io::dawproject::export::{
    ClipRule, ExportEnv, ExportOptions, LeftOutAudio, RegionGain, export,
};
use core_io::dawproject::plugins::NoPlist;
use core_io::midi_out::{SmfOptions, to_smf};
use core_io::report::{ItemKind, Report};
use core_io::smf::SmfEvent;
use core_model::command::{Command, LaneCmd, RegionCmd, SequenceCmd};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::format::BitDepth;
use core_model::ids::{AnyId, EventId, LaneId, SeqId};
use core_model::mixer::BUILTIN_SYNTH_REF;
use core_model::sequence::SeqLength;
use core_model::time::Tick;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The most this test program may hold at once. The exports here need far
/// less than a megabyte each.
const LIMIT: usize = 128 << 20;

struct Capped;

static LIVE: AtomicUsize = AtomicUsize::new(0);

/// Takes `n` bytes of the limit, if they are left.
fn take(n: usize) -> bool {
    let fits = LIVE.fetch_add(n, Ordering::Relaxed).saturating_add(n) <= LIMIT;
    if !fits {
        LIVE.fetch_sub(n, Ordering::Relaxed);
    }
    fits
}

// SAFETY: every call goes to the system allocator with the caller's
// arguments, or fails with null, which the contract allows.
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if !take(l.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: forwarded contract.
        unsafe { System.alloc(l) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        // SAFETY: forwarded contract.
        unsafe { System.dealloc(p, l) }
    }
    // `alloc_zeroed` and `realloc` go through `alloc` and `dealloc`.
}

#[global_allocator]
static A: Capped = Capped;

const OUTSIDE: &str = "Events outside the sequence";
const FILL: LoopCount = LoopCount::Fill;

/// "Song", locked to some bars, with a track "Loop" to loop on and a track
/// that plays "Riff" from bar 1. Riff has a track "Notes" with a note at
/// each of bars 1 to 4, and a track "Loop" to loop on.
struct Song {
    b: Builder,
    song: SeqId,
    song_loop: LaneId,
    riff: SeqId,
    riff_loop: LaneId,
}

impl Song {
    fn new(bars: i64) -> Song {
        let mut b = Builder::new();
        let synth = b.dest("Synth", BUILTIN_SYNTH_REF, 0).unwrap();
        let (riff, notes) = b.sequence("Riff", "Notes", Some(synth)).unwrap();
        b.notes(
            riff,
            notes,
            &[0, 1, 2, 3].map(|bar| (bar * BAR, 60, 0x8000, Q)),
        )
        .unwrap();
        let riff_loop = b.lane(riff, "Loop", Some(synth)).unwrap();
        let (song, song_loop) = b.sequence("Song", "Loop", Some(synth)).unwrap();
        let refs = b.lane(song, "Refs", Some(synth)).unwrap();
        b.events(
            song,
            refs,
            vec![EventSpec::new(Tick::ZERO, EventBody::reference(riff))],
        )
        .unwrap();
        b.run(Command::Sequence(SequenceCmd::SetLength {
            seq: song,
            length: SeqLength::Locked(Tick(bars * BAR)),
        }))
        .unwrap();
        Song {
            b,
            song,
            song_loop,
            riff,
            riff_loop,
        }
    }

    /// A region of one bar at `bar` (from 0) with one note, looping as
    /// `loop_count` says.
    fn region(&mut self, (seq, lane): (SeqId, LaneId), bar: i64, loop_count: LoopCount) {
        let made = self
            .b
            .run(Command::Region(RegionCmd::Insert {
                seq,
                lane,
                tick: Tick(bar * BAR),
                length: Tick(BAR),
                name: None,
                events: vec![EventSpec::new(
                    Tick(bar * BAR),
                    EventBody::note(72, 0x8000, Tick(Q)),
                )],
            }))
            .unwrap();
        let region: EventId = made
            .created
            .iter()
            .find_map(|id| match id {
                AnyId::Event(e) => Some(*e),
                _ => None,
            })
            .unwrap();
        self.b
            .run(Command::Region(RegionCmd::SetLoop {
                regions: vec![region],
                loop_count,
            }))
            .unwrap();
    }

    fn in_song(&mut self, bar: i64, loop_count: LoopCount) {
        self.region((self.song, self.song_loop), bar, loop_count);
    }

    fn in_riff(&mut self, bar: i64, loop_count: LoopCount) {
        self.region((self.riff, self.riff_loop), bar, loop_count);
    }

    /// The notes a MIDI file holds, and how many events the MIDI and the
    /// DAWproject export each say the song's end cut off.
    fn exported(&self) -> (usize, u64, u64) {
        let doc = self.b.doc();
        let (notes, midi) = midi(doc, self.song);
        (notes, outside(&midi), outside(&dawproject(doc, self.song)))
    }
}

fn midi(doc: &Document, seq: SeqId) -> (usize, Report) {
    let (f, r) = to_smf(
        doc,
        &SmfOptions {
            seq,
            lanes: Vec::new(),
            type0: false,
            ppq: 960,
            mpe: false,
        },
    )
    .unwrap();
    let notes = f
        .tracks
        .iter()
        .flat_map(|t| &t.events)
        .filter(|(_, e)| {
            matches!(e, SmfEvent::Channel(m) if m.bytes[0] & 0xF0 == 0x90 && m.bytes[2] > 0)
        })
        .count();
    (notes, r)
}

fn dawproject(doc: &Document, seq: SeqId) -> Report {
    let env = ExportEnv {
        plist: &NoPlist,
        app_version: "1.2.3",
        project_id: "00000000-0000-4000-8000-000000000001",
        export_id: "E1",
        exported_at: 1_700_000_000,
    };
    let opts = ExportOptions {
        seq,
        region_gain: RegionGain::Apply,
        clips: ClipRule::SilenceGap(Tick(4 * Q)),
        left_out: LeftOutAudio::new(),
    };
    export(doc, &opts, &env, &AtomicBool::new(false))
        .unwrap()
        .report
}

fn outside(r: &Report) -> u64 {
    r.items
        .iter()
        .filter(|i| i.kind == ItemKind::LeftOut && i.what == OUTSIDE)
        .map(|i| i.count)
        .sum()
}

/// Two bars of a song whose track loops for ever: 2 of the loop's notes and
/// 2 of Riff's 4 play.
fn endless() -> Song {
    let mut s = Song::new(2);
    s.in_song(0, FILL);
    s
}

#[test]
fn midi_export_of_an_endless_loop_beside_a_reference() {
    let s = endless();
    let (notes, r) = midi(s.b.doc(), s.song);
    assert_eq!((notes, outside(&r)), (4, 2));
}

#[test]
fn dawproject_export_of_an_endless_loop_beside_a_reference() {
    let s = endless();
    assert_eq!(outside(&dawproject(s.b.doc(), s.song)), 2);
}

#[test]
fn aaf_export_of_an_endless_loop_beside_a_reference() {
    let s = endless();
    let opts = AafOptions {
        seq: s.song,
        embed: true,
        depth: BitDepth::Int24,
        stereo: Stereo::MonoPairs,
        hour_start: false,
        fps: Fps::F25,
        clip_gain: true,
        automation: true,
        left_out: LeftOutAudio::new(),
    };
    core_io::aaf::export::check(s.b.doc(), &opts).unwrap();
}

/// The count works on a copy of the song, where no lock holds.
#[test]
fn a_locked_track_with_an_endless_loop_counts_the_same() {
    let mut s = endless();
    let (seq, lanes) = (s.song, vec![s.song_loop]);
    let locked = true;
    s.b.run(Command::Lane(LaneCmd::SetLocked { seq, lanes, locked }))
        .unwrap();
    assert_eq!(s.exported(), (4, 2, 2));
}

#[test]
fn a_loop_with_a_huge_count_is_as_cheap() {
    let mut s = Song::new(2);
    s.in_song(0, LoopCount::Count(1 << 20));
    assert_eq!(s.exported(), (4, 2, 2));
}

#[test]
fn a_loop_with_a_region_after_it_leaves_the_count_alone() {
    // Bars 1 and 2 loop, bar 3 is the next region's, bar 4 is empty; none
    // of Riff is cut. A song that ends after bar 1 cuts 3 of Riff's notes
    // and the next region's; the loop's own repeats are not counted.
    for (bars, want) in [(4, (3 + 4, 0, 0)), (1, (1 + 1, 3 + 1, 3 + 1))] {
        let mut s = Song::new(bars);
        s.in_song(0, FILL);
        s.in_song(2, LoopCount::Count(1));
        assert_eq!(s.exported(), want, "{bars} bars");
    }
}

#[test]
fn repeats_of_a_loop_inside_the_referenced_sequence_are_counted() {
    // Riff's loop plays in each of its 4 bars, to Riff's end; the song's
    // end cuts 2 of them, and 2 of Riff's other notes.
    let mut s = Song::new(2);
    s.in_riff(0, FILL);
    assert_eq!(s.exported(), (4, 4, 4));
    // An endless loop in the song itself changes only what plays.
    s.in_song(0, FILL);
    assert_eq!(s.exported(), (6, 4, 4));
}

#[test]
fn repeats_up_to_a_next_region_inside_the_referenced_sequence_are_counted() {
    // In Riff bars 1 to 3 loop and bar 4 is the next region's.
    let mut s = Song::new(2);
    s.in_riff(0, FILL);
    s.in_riff(3, LoopCount::Count(1));
    s.in_song(0, FILL);
    assert_eq!(s.exported(), (6, 4, 4));
}
