//! Loops in the song (looper plan Task 5): a looper effect's loops live on
//! its plug-in slot, as rows of layers over media items, changed by
//! commands with undo.

use core_model::command::{
    AudioCmd, Command, EventCmd, LaneCmd, LoopChange, LoopCopy, LoopTrack, LooperCmd, MediaCmd,
    MixerCmd, NewLoop, NewMedia, RoutingCmd, SequenceCmd,
};
use core_model::document::{DestKind, Document, MediaOrigin};
use core_model::event::{EventBody, EventSpec, Fade, LoopCount};
use core_model::history::History;
use core_model::ids::{AnyId, MediaId, PluginInstanceId, SeqId, StripId};
use core_model::looper::{LoopPlace, LoopRow, LoopSet, LoopStopAt, LoopUnit, MAX_LAYERS};
use core_model::mixer::{Output, PluginFormat, PluginRef, PluginSlot};
use core_model::query::seq_length;
use core_model::rules::validate;
use core_model::selection::ViewFilter;
use core_model::time::{PPQ, Tick};
use core_model::{ModelError, Result};
use std::sync::Arc;

fn plugin(id: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Builtin,
        id: id.into(),
        name: "Looper".into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    }
}

struct Song {
    h: History,
    slot: PluginInstanceId,
    strip: StripId,
    files: u32,
}

impl Song {
    /// Sequences 0 "A" and 1 "B", a bus, and a looper on it.
    fn new() -> Song {
        let mut s = Song {
            h: History::new(Document::new()),
            slot: PluginInstanceId(0),
            strip: StripId(0),
            files: 0,
        };
        for name in ["A", "B"] {
            s.run(Command::Sequence(SequenceCmd::New { name: name.into() }));
        }
        s.strip = s.bus("Bus");
        s.slot = s.insert(plugin("looper"));
        s
    }

    fn try_run(&mut self, c: Command) -> Result<core_model::command::Report> {
        self.h.execute(&c, &ViewFilter::default())
    }

    fn run(&mut self, c: Command) -> core_model::command::Report {
        let r = self.try_run(c).unwrap();
        assert_eq!(validate(self.h.doc()), Vec::<String>::new());
        r
    }

    fn bus(&mut self, name: &str) -> StripId {
        let r = self.run(Command::Mixer(MixerCmd::AddBus {
            name: name.into(),
            index: None,
        }));
        match r.created[0] {
            AnyId::Strip(id) => id,
            _ => panic!("no strip"),
        }
    }

    fn insert(&mut self, plugin: PluginRef) -> PluginInstanceId {
        let r = self.run(Command::Mixer(MixerCmd::AddInsert {
            strip: self.strip,
            index: None,
            plugin,
        }));
        match r.created[0] {
            AnyId::Plugin(id) => id,
            _ => panic!("no slot"),
        }
    }

    /// The command that adds a layer over a new file to loop `loop_`.
    fn layer(&mut self, loop_: u8, seq: u64) -> Command {
        self.files += 1;
        Command::Looper(LooperCmd::AddLayer {
            slot: self.slot,
            seq: SeqId(seq),
            loop_,
            media: NewMedia {
                path: path(self.files),
                sample_rate: 48_000,
                channels: 2,
                length_frames: 96_000,
                content_hash: format!("hash-{}", self.files),
                name: format!("Loop {}", self.files),
            },
            row: made(),
        })
    }

    fn add(&mut self, loop_: u8, seq: u64) -> MediaId {
        let c = self.layer(loop_, seq);
        let r = self.run(c);
        r.created
            .iter()
            .find_map(|c| match c {
                AnyId::Media(m) => Some(*m),
                _ => None,
            })
            .unwrap()
    }

    fn show(&mut self, shown: u16) {
        self.run(Command::Looper(LooperCmd::ShowLayers {
            slot: self.slot,
            loop_: 0,
            shown,
        }));
    }

    fn clear(&mut self, loops: [bool; 2]) {
        self.run(Command::Looper(LooperCmd::Clear {
            slot: self.slot,
            loops,
        }));
    }

    fn set(&mut self, loop_: u8, change: LoopChange) {
        self.run(Command::Looper(LooperCmd::Set {
            slot: self.slot,
            loop_,
            change,
        }));
    }

    fn loops(&self) -> Option<&LoopSet> {
        self.h.doc().plugin_slot(self.slot)?.looper.as_deref()
    }

    fn row(&self, i: usize) -> &LoopRow {
        &self.loops().unwrap().loops[i]
    }

    fn layers(&self, i: usize) -> Vec<MediaId> {
        self.row(i).layers.iter().map(|l| l.media).collect()
    }

    fn label(&self) -> &str {
        self.h.undo_label().unwrap()
    }
}

fn path(n: u32) -> String {
    format!("Media/Loops/Loop {n}.caf")
}

/// A one-bar loop at 120 BPM, playing.
fn made() -> NewLoop {
    NewLoop {
        unit: LoopUnit::Beats,
        count: 0,
        beats: Some(4),
        frames_exact: 96_000.0,
        rate: 48_000.0,
        bpm: 120.0,
        beats_per_bar: 4,
        offset_beats: 1.5,
        on: true,
        speed: 1.0,
        reversed: false,
    }
}

#[test]
fn a_first_layer_makes_the_loop_and_its_media() {
    let mut s = Song::new();
    let m = s.add(0, 1);
    assert_eq!(s.label(), "Record Loop");
    let item = s.h.doc().media().get(&m).unwrap();
    assert_eq!(item.origin, MediaOrigin::Looped);
    assert_eq!(item.path, path(1));
    assert_eq!(item.name, "Loop 1");
    assert_eq!((item.sample_rate, item.channels), (48_000, 2));
    assert_eq!(item.length_frames, 96_000);
    assert_eq!(item.content_hash.as_deref(), Some("hash-1"));
    let set = s.loops().unwrap();
    assert_eq!(set.seq, SeqId(1));
    assert!(set.with_song && !set.take_turns);
    assert_eq!(set.stop_at, LoopStopAt::Now);
    let row = s.row(0);
    assert_eq!((row.unit, row.count), (LoopUnit::Beats, 0));
    assert_eq!(row.beats, Some(4));
    assert_eq!((row.frames_exact, row.rate), (96_000.0, 48_000.0));
    assert_eq!((row.bpm, row.beats_per_bar), (120.0, 4));
    assert_eq!(row.offset_beats, 1.5);
    assert!(row.on);
    assert_eq!(row.shown, 1);
    assert_eq!(s.layers(0), [m]);
    assert!(s.row(1).layers.is_empty());
    // One step takes back both.
    s.h.undo().unwrap();
    assert!(s.loops().is_none());
    assert!(s.h.doc().media().is_empty());
}

#[test]
fn an_overdub_adds_a_layer_and_keeps_the_loops_facts() {
    let mut s = Song::new();
    let a = s.add(0, 0);
    let before = s.row(0).clone();
    let mut c = s.layer(0, 0);
    if let Command::Looper(LooperCmd::AddLayer { row, .. }) = &mut c {
        *row = NewLoop {
            frames_exact: 1.0,
            bpm: 60.0,
            on: false,
            speed: 2.0,
            reversed: true,
            ..made()
        };
    }
    s.run(c);
    assert_eq!(s.label(), "Overdub Loop");
    let row = s.row(0).clone();
    assert_eq!(row.shown, 2);
    assert_eq!(row.layers[0].media, a);
    assert_eq!((row.layers[0].speed, row.layers[0].reversed), (1.0, false));
    assert_eq!((row.layers[1].speed, row.layers[1].reversed), (2.0, true));
    assert_eq!(
        LoopRow {
            shown: 1,
            layers: before.layers.clone(),
            ..row
        },
        before
    );
}

#[test]
fn an_overdub_after_undone_layers_drops_them() {
    let mut s = Song::new();
    let a = s.add(0, 0);
    let b = s.add(0, 0);
    let c = s.add(0, 0);
    s.show(1);
    assert_eq!(s.layers(0), [a, b, c]);
    let new = s.add(0, 0);
    assert_eq!(s.layers(0), [a, new]);
    assert_eq!(s.row(0).shown, 2);
    // The song no longer lists the dropped files; the history does.
    assert_eq!(
        s.h.doc().media().keys().copied().collect::<Vec<_>>(),
        [a, new]
    );
    let held = s.h.referenced_media_anywhere();
    assert!(held.contains_key(&path(2)) && held.contains_key(&path(3)));
    s.h.undo().unwrap();
    assert_eq!(s.layers(0), [a, b, c]);
    assert_eq!(s.row(0).shown, 1);
    assert!(s.h.doc().media().contains_key(&b));
}

#[test]
fn clear_and_undo_bring_the_loop_back() {
    let mut s = Song::new();
    let a = s.add(0, 0);
    s.add(0, 0);
    let c = s.add(1, 0);
    s.set(0, LoopChange::Level(-6.0));
    s.set(0, LoopChange::Reverse(true));
    s.set(0, LoopChange::Half(true));
    let before = s.h.doc().clone();
    s.clear([true, false]);
    assert_eq!(s.label(), "Clear Loop");
    let row = s.row(0);
    assert_eq!(
        *row,
        LoopRow {
            unit: LoopUnit::Beats,
            count: 0,
            level_db: -6.0,
            ..LoopRow::default()
        }
    );
    assert!(!row.on && !row.reverse && !row.half && row.shown == 0);
    assert_eq!(s.layers(1), [c]);
    assert!(!s.h.doc().media().contains_key(&a));
    assert!(s.h.referenced_media_anywhere().contains_key(&path(1)));
    s.h.undo().unwrap();
    assert_eq!(*s.h.doc(), before);
    s.clear([true, true]);
    assert_eq!(s.label(), "Clear Loops");
    assert!(s.h.doc().media().is_empty());
    s.h.undo().unwrap();
    assert_eq!(*s.h.doc(), before);
}

#[test]
fn clearing_nothing_is_no_step() {
    let mut s = Song::new();
    let depth = s.h.undo_depth();
    s.clear([true, true]);
    s.show(1);
    assert_eq!(s.h.undo_depth(), depth);
    assert!(s.loops().is_none());
}

#[test]
fn a_loop_file_a_region_plays_stays_when_the_loop_is_cleared() {
    let mut s = Song::new();
    let m = s.add(0, 0);
    let lane = s.h.doc().sequence(SeqId(0)).unwrap().lanes[0].id;
    s.run(Command::Audio(AudioCmd::Insert {
        seq: SeqId(0),
        lane,
        tick: Tick(0),
        media: m,
        source_offset: 0,
        length: 48_000,
        gain_db: 0.0,
        fade_in: Fade::default(),
        fade_out: Fade::default(),
    }));
    s.clear([true, false]);
    assert!(s.h.doc().media().contains_key(&m));
}

#[test]
fn undo_layer_and_redo_layer_keep_at_least_one_and_at_most_all() {
    let mut s = Song::new();
    s.add(0, 0);
    s.add(0, 0);
    s.show(1);
    assert_eq!((s.row(0).shown, s.label()), (1, "Undo Layer"));
    let depth = s.h.undo_depth();
    s.show(0);
    assert_eq!(s.row(0).shown, 1);
    assert_eq!(s.h.undo_depth(), depth, "nothing changed");
    s.show(9);
    assert_eq!((s.row(0).shown, s.label()), (2, "Redo Layer"));
}

#[test]
fn media_of_a_loop_cannot_be_removed() {
    let mut s = Song::new();
    let m = s.add(0, 0);
    let other = s.run(Command::Media(MediaCmd::Add {
        path: "Media/a.caf".into(),
        sample_rate: 48_000,
        channels: 2,
        length_frames: 96_000,
        content_hash: None,
        name: None,
        origin: None,
    }));
    let AnyId::Media(other) = other.created[0] else {
        panic!("no media")
    };
    let before = s.h.doc().clone();
    for replacement in [None, Some(other)] {
        let e = s
            .try_run(Command::Media(MediaCmd::Remove {
                media: m,
                replacement,
            }))
            .unwrap_err();
        assert_eq!(e, ModelError::UsedByLooper);
    }
    assert_eq!(*s.h.doc(), before);
    // An undone layer's file is in use too, and Remove Unused leaves it.
    let b = s.add(0, 0);
    s.show(1);
    s.run(Command::Media(MediaCmd::Compact));
    let left: Vec<MediaId> = s.h.doc().media().keys().copied().collect();
    assert_eq!(left, [m, b]);
}

#[test]
fn a_loop_file_is_not_relinked_to_a_shorter_one() {
    let mut s = Song::new();
    let m = s.add(0, 0);
    let relink = |frames: u64, rate: u32| {
        Command::Media(MediaCmd::Relink {
            media: m,
            path: "Media/Loops/found.caf".into(),
            content_hash: None,
            length_frames: frames,
            channels: 2,
            sample_rate: rate,
        })
    };
    assert!(matches!(
        s.try_run(relink(95_999, 48_000)),
        Err(ModelError::OutOfRange {
            field: "relink.length_frames",
            ..
        })
    ));
    s.run(relink(192_000, 96_000));
    // The loop's length is in frames at the rate it was made at.
    assert_eq!((s.row(0).frames_exact, s.row(0).rate), (96_000.0, 48_000.0));
    assert_eq!(s.layers(0), [m]);
}

#[test]
fn moving_the_insert_keeps_its_loops() {
    let mut s = Song::new();
    s.add(0, 0);
    s.add(1, 0);
    let before = s.loops().unwrap().clone();
    let media = s.h.doc().media().clone();
    let to = s.bus("Other");
    s.run(Command::Mixer(MixerCmd::MoveInsert {
        slot: s.slot,
        strip: to,
        index: 0,
    }));
    assert_eq!(s.h.doc().mixer().strip(to).unwrap().inserts.len(), 1);
    assert_eq!(*s.loops().unwrap(), before);
    assert_eq!(*s.h.doc().media(), media);
}

#[test]
fn duplicating_the_sequence_leaves_the_loops_with_the_first() {
    let mut s = Song::new();
    s.add(0, 0);
    let before = s.loops().unwrap().clone();
    s.run(Command::Sequence(SequenceCmd::Duplicate { seq: SeqId(0) }));
    assert_eq!(*s.loops().unwrap(), before);
}

#[test]
fn removing_the_insert_and_undo() {
    let mut s = Song::new();
    s.add(0, 0);
    let before = s.h.doc().clone();
    s.run(Command::Mixer(MixerCmd::RemoveInsert { slot: s.slot }));
    assert!(s.loops().is_none());
    assert!(s.h.doc().media().is_empty(), "no one uses the file");
    assert!(s.h.referenced_media_anywhere().contains_key(&path(1)));
    s.h.undo().unwrap();
    assert_eq!(*s.h.doc(), before);
    // The same when its strip goes.
    s.run(Command::Mixer(MixerCmd::RemoveBus { strip: s.strip }));
    assert!(s.h.doc().media().is_empty());
    s.h.undo().unwrap();
    assert_eq!(*s.h.doc(), before);
}

#[test]
fn deleting_its_sequence_keeps_the_loops() {
    let mut s = Song::new();
    s.add(0, 0);
    let before = s.h.doc().clone();
    let rows = s.loops().unwrap().loops.clone();
    let delete = |seq| {
        Command::Sequence(SequenceCmd::Delete {
            seq: SeqId(seq),
            delete_references: true,
        })
    };
    s.run(delete(0));
    let set = s.loops().unwrap();
    assert_eq!(set.seq, SeqId(1));
    assert!(!set.with_song);
    assert_eq!(set.loops, rows);
    // The last sequence stays while loops belong to it.
    assert!(s.try_run(delete(1)).is_err());
    assert_eq!(s.h.doc().sequences().len(), 1);
    s.h.undo().unwrap();
    assert_eq!(*s.h.doc(), before);
    // Another sequence going changes nothing here.
    s.run(delete(1));
    let set = s.loops().unwrap();
    assert_eq!((set.seq, set.with_song), (SeqId(0), true));
}

#[test]
fn the_sequence_shown_next_is_the_first_that_none_uses() {
    let mut s = Song::new();
    s.run(Command::Sequence(SequenceCmd::New { name: "C".into() }));
    // C plays B, so C is shown when A goes.
    let lane = s.h.doc().sequence(SeqId(2)).unwrap().lanes[0].id;
    s.run(Command::Reference(
        core_model::command::ReferenceCmd::Insert {
            seq: SeqId(2),
            lane,
            tick: Tick(0),
            target: SeqId(1),
            length: None,
            loop_count: LoopCount::Count(1),
            transpose: 0,
        },
    ));
    s.add(0, 0);
    s.run(Command::Sequence(SequenceCmd::Delete {
        seq: SeqId(0),
        delete_references: false,
    }));
    assert_eq!(s.loops().unwrap().seq, SeqId(2));
}

#[test]
fn media_in_loops_counts_in_referenced_media_anywhere() {
    let mut s = Song::new();
    s.add(0, 0);
    s.add(0, 0);
    s.show(1);
    s.clear([true, false]);
    let all = s.h.referenced_media_anywhere();
    assert_eq!(all.len(), 2);
    assert_eq!(all.get(&path(1)), Some(&Some("hash-1".to_string())));
    assert!(all.contains_key(&path(2)));
}

#[test]
fn an_empty_looper_leaves_the_slot_without_a_loop_set_until_something_is_set() {
    let mut s = Song::new();
    assert!(s.loops().is_none());
    // What it already is: nothing to keep.
    let depth = s.h.undo_depth();
    s.set(0, LoopChange::Level(0.0));
    assert!(s.loops().is_none());
    assert_eq!(s.h.undo_depth(), depth);
    let length = LoopChange::Length {
        unit: LoopUnit::Beats,
        count: 6,
    };
    s.set(1, length);
    assert_eq!(s.label(), "Change Looper");
    assert_eq!((s.row(1).unit, s.row(1).count), (LoopUnit::Beats, 6));
    s.run(Command::Looper(LooperCmd::SetOptions {
        slot: s.slot,
        take_turns: true,
        stop_at: LoopStopAt::Fade,
        with_song: false,
    }));
    assert_eq!(s.label(), "Change Looper");
    let set = s.loops().unwrap();
    assert!(set.take_turns && !set.with_song);
    assert_eq!(set.stop_at, LoopStopAt::Fade);
    s.h.undo().unwrap();
    assert!(!s.loops().unwrap().take_turns);
    s.h.undo().unwrap();
    assert!(s.loops().is_none());
    // The options are there for the first layer.
    s.h.redo().unwrap();
    s.h.redo().unwrap();
    s.add(0, 1);
    let set = s.loops().unwrap();
    assert_eq!((set.seq, set.stop_at), (SeqId(1), LoopStopAt::Fade));
}

#[test]
fn an_empty_loopers_sequence_may_go() {
    let mut s = Song::new();
    s.set(0, LoopChange::Level(-3.0));
    for seq in [0, 1] {
        s.run(Command::Sequence(SequenceCmd::Delete {
            seq: SeqId(seq),
            delete_references: false,
        }));
    }
    assert!(s.loops().unwrap().with_song);
}

#[test]
fn a_recorded_loops_length_is_fixed() {
    let mut s = Song::new();
    s.add(0, 0);
    let r = s.try_run(Command::Looper(LooperCmd::Set {
        slot: s.slot,
        loop_: 0,
        change: LoopChange::Length {
            unit: LoopUnit::Bars,
            count: 2,
        },
    }));
    assert!(r.is_err());
    s.clear([true, false]);
    s.set(
        0,
        LoopChange::Length {
            unit: LoopUnit::Bars,
            count: 2,
        },
    );
}

#[test]
fn loops_belong_to_the_first_loops_sequence() {
    let mut s = Song::new();
    s.add(0, 1);
    s.add(1, 0);
    assert_eq!(s.loops().unwrap().seq, SeqId(1));
    s.clear([true, false]);
    s.add(0, 0);
    assert_eq!(s.loops().unwrap().seq, SeqId(1));
    s.clear([true, true]);
    s.add(1, 0);
    assert_eq!(s.loops().unwrap().seq, SeqId(0));
}

#[test]
fn a_looper_command_on_another_plugin_is_refused() {
    let mut s = Song::new();
    let slot = s.insert(plugin("reverb"));
    let all = |slot| {
        [
            LooperCmd::AddLayer {
                slot,
                seq: SeqId(0),
                loop_: 0,
                media: NewMedia {
                    path: path(1),
                    sample_rate: 48_000,
                    channels: 2,
                    length_frames: 1,
                    content_hash: "h".into(),
                    name: "n".into(),
                },
                row: made(),
            },
            LooperCmd::ShowLayers {
                slot,
                loop_: 0,
                shown: 1,
            },
            LooperCmd::Clear {
                slot,
                loops: [true, true],
            },
            LooperCmd::Set {
                slot,
                loop_: 0,
                change: LoopChange::Half(true),
            },
            LooperCmd::SetOptions {
                slot,
                take_turns: true,
                stop_at: LoopStopAt::Now,
                with_song: true,
            },
        ]
    };
    let before = s.h.doc().clone();
    for c in all(slot) {
        let e = s.try_run(Command::Looper(c)).unwrap_err();
        assert!(matches!(e, ModelError::Invalid { .. }), "{e}");
    }
    for c in all(PluginInstanceId(99)) {
        let e = s.try_run(Command::Looper(c)).unwrap_err();
        let unknown = ModelError::UnknownId(AnyId::Plugin(PluginInstanceId(99)));
        assert_eq!(e, unknown);
    }
    assert_eq!(*s.h.doc(), before);
}

#[test]
fn bad_layers_and_values_are_refused() {
    let mut s = Song::new();
    s.add(0, 0);
    let before = s.h.doc().clone();
    type Change = fn(&mut u8, &mut SeqId, &mut NewMedia, &mut NewLoop);
    let bad: [(&str, Change); 14] = [
        ("loop", |l, _, _, _| *l = 2),
        ("sequence", |_, q, _, _| *q = SeqId(9)),
        ("path in the pool", |_, _, m, _| m.path = path(1)),
        ("path outside", |_, _, m, _| m.path = "../a.caf".into()),
        ("no frames", |_, _, m, _| m.length_frames = 0),
        ("channels", |_, _, m, _| m.channels = 3),
        ("hash", |_, _, m, _| m.content_hash.clear()),
        ("speed", |_, _, _, r| r.speed = 1.5),
        ("length", |_, _, _, r| r.frames_exact = f64::NAN),
        ("no length", |_, _, _, r| r.frames_exact = 0.0),
        ("rate", |_, _, _, r| r.rate = 0.0),
        ("tempo", |_, _, _, r| r.bpm = f64::INFINITY),
        ("offset", |_, _, _, r| r.offset_beats = f64::NAN),
        ("beats", |_, _, _, r| r.beats = Some(0)),
    ];
    for (what, change) in bad {
        // Loop 2 is empty, so every fact counts.
        let mut c = s.layer(1, 0);
        if let Command::Looper(LooperCmd::AddLayer {
            seq,
            loop_,
            media,
            row,
            ..
        }) = &mut c
        {
            change(loop_, seq, media, row);
        }
        assert!(s.try_run(c).is_err(), "{what}");
        assert_eq!(*s.h.doc(), before, "{what}");
    }
    for db in [f32::NAN, f32::NEG_INFINITY, 13.0] {
        let c = Command::Looper(LooperCmd::Set {
            slot: s.slot,
            loop_: 0,
            change: LoopChange::Level(db),
        });
        assert!(s.try_run(c).is_err(), "{db}");
    }
}

#[test]
fn a_loop_holds_at_most_128_layers() {
    let mut s = Song::new();
    for _ in 0..MAX_LAYERS {
        s.add(0, 0);
    }
    let c = s.layer(0, 0);
    assert!(s.try_run(c).is_err());
    // An undone one makes room.
    s.show(127);
    s.add(0, 0);
    assert_eq!(s.row(0).layers.len(), 128);
}

#[test]
fn where_loops_stand_is_kept_without_a_step() {
    let mut s = Song::new();
    let place = |on, offset_beats| LoopPlace { on, offset_beats };
    // Nothing recorded: nothing to keep.
    s.h.capture_loops(s.slot, [place(true, 1.0), place(true, 2.0)])
        .unwrap();
    assert!(s.loops().is_none());
    s.add(0, 0);
    s.add(0, 0);
    s.h.undo().unwrap();
    let (undo, redo) = (s.h.undo_depth(), s.h.redo_label().map(str::to_owned));
    s.h.capture_loops(s.slot, [place(false, 3.0), place(true, 2.0)])
        .unwrap();
    assert_eq!((s.row(0).on, s.row(0).offset_beats), (false, 3.0));
    // Loop 2 is empty: it is never on.
    assert_eq!(*s.row(1), LoopRow::default());
    assert_eq!(s.h.undo_depth(), undo);
    assert_eq!(s.h.redo_label().map(str::to_owned), redo);
    assert_eq!(validate(s.h.doc()), Vec::<String>::new());
    assert!(
        s.h.capture_loops(s.slot, [place(true, f64::NAN), place(true, 0.0)])
            .is_err()
    );
    s.h.begin("Drag").unwrap();
    assert!(
        s.h.capture_loops(s.slot, [place(true, 0.0), place(true, 0.0)])
            .is_err()
    );
}

/// Undo and Redo of something else leave a loop as it stands; of a Clear and
/// the like it is another version's.
#[test]
fn undo_and_redo_keep_where_a_loop_stands() {
    let mut s = Song::new();
    let place = |on, offset_beats| LoopPlace { on, offset_beats };
    let stands = |s: &Song, i: usize| (s.row(i).on, s.row(i).offset_beats);
    s.add(0, 0);
    s.add(1, 0);
    s.set(0, LoopChange::Level(-3.0));
    s.add(0, 0);
    for (one, two) in [
        (place(false, 3.0), place(true, 1.5)),
        (place(true, 0.5), place(false, 0.0)),
    ] {
        s.h.capture_loops(s.slot, [one, two]).unwrap();
        let want = [(one.on, one.offset_beats), (two.on, two.offset_beats)];
        for undoes in [true, true, false, false] {
            if undoes {
                s.h.undo().unwrap();
            } else {
                s.h.redo().unwrap();
            }
            assert_eq!([stands(&s, 0), stands(&s, 1)], want);
        }
        assert_eq!(s.row(0).layers.len(), 2);
    }
    // Cleared, there is nothing to keep: it comes back as it was.
    s.clear([true, false]);
    s.h.undo().unwrap();
    assert_eq!(stands(&s, 0), (true, 0.5));
    s.h.redo().unwrap();
    assert_eq!(stands(&s, 0), (false, 0.0));
    assert!(s.row(0).layers.is_empty());
    // A new loop is another than the one before.
    s.add(0, 0);
    s.h.capture_loops(s.slot, [place(false, 7.0), place(false, 0.0)])
        .unwrap();
    s.h.undo().unwrap();
    s.h.undo().unwrap();
    assert_eq!(stands(&s, 0), (true, 0.5));
    assert_eq!(validate(s.h.doc()), Vec::<String>::new());
}

#[test]
fn an_instruments_own_slot_has_no_loops() {
    let mut s = Song::new();
    let mut slot = PluginSlot::new(PluginInstanceId(0), plugin("looper"));
    let add = |slot: &PluginSlot| {
        Command::Routing(RoutingCmd::AddDestination {
            name: "I".into(),
            kind: DestKind::PluginInstrument { slot: slot.clone() },
            default_patch: None,
        })
    };
    s.run(add(&slot));
    let own =
        s.h.doc()
            .instruments()
            .values()
            .find_map(|d| match &d.kind {
                DestKind::PluginInstrument { slot } => Some(slot.id),
                DestKind::MidiEndpoint { .. } => None,
            });
    let set = Command::Looper(LooperCmd::Set {
        slot: own.unwrap(),
        loop_: 0,
        change: LoopChange::Half(true),
    });
    assert!(s.try_run(set).is_err());
    slot.looper = Some(Arc::new(LoopSet::new(SeqId(0))));
    assert!(s.try_run(add(&slot)).is_err());
}

/// Whether the history still lists files 1 to `n`.
fn all_kept(s: &Song, n: u32) {
    let held = s.h.referenced_media_anywhere();
    let lost: Vec<u32> = (1..=n).filter(|i| !held.contains_key(&path(*i))).collect();
    assert_eq!(lost, Vec::<u32>::new(), "files lost");
}

/// Two layers, one undone, an overdub that drops it, then a clear: three
/// files, none of them in the loop at the end.
fn overdub_then_clear(s: &mut Song) {
    s.add(0, 0);
    s.add(0, 0);
    s.show(1);
    s.add(0, 0);
    all_kept(s, 3);
    s.clear([true, false]);
}

/// The one step made is undone and redone, with every file kept.
fn one_step(s: &mut Song, before: &Document) {
    let after = s.h.doc().clone();
    all_kept(s, 3);
    s.h.undo().unwrap();
    assert_eq!(s.h.doc(), before);
    all_kept(s, 3);
    s.h.redo().unwrap();
    assert_eq!(*s.h.doc(), after);
    all_kept(s, 3);
}

#[test]
fn takes_dropped_in_a_recording_group_are_kept() {
    let mut s = Song::new();
    let before = s.h.doc().clone();
    s.h.begin_group().unwrap();
    overdub_then_clear(&mut s);
    // Inside it each step still undoes and redoes.
    s.h.undo().unwrap();
    assert_eq!(s.layers(0).len(), 2);
    s.h.redo().unwrap();
    s.h.end_group("Record").unwrap();
    assert_eq!(s.label(), "Record");
    one_step(&mut s, &before);
    // Remove Unused collects them, and its Undo brings them back.
    s.run(Command::Media(MediaCmd::Compact));
    assert!(s.h.doc().media().is_empty());
    all_kept(&s, 3);
}

#[test]
fn takes_dropped_in_a_transaction_are_kept() {
    let mut s = Song::new();
    let before = s.h.doc().clone();
    s.h.begin("Edit").unwrap();
    overdub_then_clear(&mut s);
    s.h.commit().unwrap();
    one_step(&mut s, &before);
}

#[test]
fn takes_dropped_in_a_transaction_in_a_group_are_kept() {
    let mut s = Song::new();
    let before = s.h.doc().clone();
    s.h.begin_group().unwrap();
    s.h.begin("Edit").unwrap();
    overdub_then_clear(&mut s);
    s.h.commit().unwrap();
    s.h.end_group("Record").unwrap();
    one_step(&mut s, &before);
}

#[test]
fn an_aborted_transaction_keeps_the_takes_from_before_it() {
    for group in [false, true] {
        let mut s = Song::new();
        if group {
            s.h.begin_group().unwrap();
        }
        s.add(0, 0);
        s.add(0, 0);
        s.show(1);
        let before = s.h.doc().clone();
        s.h.begin("Edit").unwrap();
        s.add(0, 0);
        s.clear([true, false]);
        s.h.abort().unwrap();
        assert_eq!(*s.h.doc(), before);
        all_kept(&s, 2);
        s.clear([true, false]);
        if group {
            s.h.end_group("Record").unwrap();
        }
        all_kept(&s, 2);
    }
}

#[test]
fn takes_dropped_in_a_co_producer_request_are_kept() {
    let mut s = Song::new();
    let before = s.h.doc().clone();
    s.h.begin_request("loops").unwrap();
    s.h.set_acting(true).unwrap();
    overdub_then_clear(&mut s);
    s.h.set_acting(false).unwrap();
    s.h.end_request().unwrap();
    one_step(&mut s, &before);
}

#[test]
fn the_first_step_of_a_request_keeps_the_takes_it_clears() {
    let mut s = Song::new();
    s.add(0, 0);
    s.h.begin_request("loops").unwrap();
    s.h.set_acting(true).unwrap();
    s.clear([true, false]);
    assert_eq!(s.h.doc().media().len(), 1);
}

#[test]
fn removing_a_looper_in_a_group_keeps_its_takes() {
    let mut s = Song::new();
    s.h.begin_group().unwrap();
    s.add(0, 0);
    let slot = s.slot;
    s.run(Command::Mixer(MixerCmd::RemoveInsert { slot }));
    s.h.end_group("Record").unwrap();
    all_kept(&s, 1);
}

#[test]
fn a_step_amended_into_another_keeps_its_takes() {
    let mut s = Song::new();
    s.add(0, 0);
    let step = s.h.present_serial();
    let clear = Command::Looper(LooperCmd::Clear {
        slot: s.slot,
        loops: [true, false],
    });
    let amended = s.h.amend(&clear, &ViewFilter::default(), step).unwrap();
    assert!(amended.is_some());
    all_kept(&s, 1);
}

#[test]
fn a_loop_file_is_relinked_to_at_most_two_channels() {
    let mut s = Song::new();
    let media = s.add(0, 0);
    let relink = |channels: u16| {
        Command::Media(MediaCmd::Relink {
            media,
            path: "Media/Loops/found.caf".into(),
            content_hash: None,
            length_frames: 96_000,
            channels,
            sample_rate: 48_000,
        })
    };
    assert!(matches!(
        s.try_run(relink(3)),
        Err(ModelError::OutOfRange {
            field: "relink.channels",
            ..
        })
    ));
    s.run(relink(1));
}

/// What Co-Producer's sheet says of each change to a looper.
#[test]
fn a_change_to_a_looper_is_put_in_words() {
    let mut s = Song::new();
    s.add(0, 0);
    s.add(0, 0);
    let slot = s.slot;
    let echo = Output::Bus(s.bus("Echo"));
    let set = |loop_, change| LooperCmd::Set {
        slot,
        loop_,
        change,
    };
    let show = |shown| LooperCmd::ShowLayers {
        slot,
        loop_: 0,
        shown,
    };
    let options = |take_turns, stop_at, with_song| LooperCmd::SetOptions {
        slot,
        take_turns,
        stop_at,
        with_song,
    };
    let beats = LoopChange::Length {
        unit: LoopUnit::Beats,
        count: 6,
    };
    let free = LoopChange::Length {
        unit: LoopUnit::Free,
        count: 0,
    };
    for (cmd, words) in [
        (show(1), "insert Looper Loop 1 layers 2 → 1"),
        (show(2), "insert Looper Loop 1 layers 1 → 2"),
        (
            set(1, beats),
            "insert Looper Loop 2 length Auto (bars) → 6 beats",
        ),
        (set(1, free), "insert Looper Loop 2 length 6 beats → Free"),
        (
            set(0, LoopChange::Level(-3.5)),
            "insert Looper Loop 1 level 0.0 dB → −3.5 dB",
        ),
        (
            set(0, LoopChange::Reverse(true)),
            "insert Looper Loop 1 plays backward",
        ),
        (
            set(0, LoopChange::Half(true)),
            "insert Looper Loop 1 plays at half speed",
        ),
        (
            set(0, LoopChange::Output(Some(echo))),
            "insert Looper Loop 1 output This channel → Echo",
        ),
        (
            set(0, LoopChange::Output(Some(Output::Master))),
            "insert Looper Loop 1 output Echo → Master",
        ),
        (
            options(true, LoopStopAt::Fade, false),
            "insert Looper Take Turns on, insert Looper Stop At Now → Fade, insert Looper With Song off",
        ),
        (
            LooperCmd::Clear {
                slot,
                loops: [true, false],
            },
            // Its two layers leave the song's media, each an item.
            "insert Looper Loop 1 cleared; removed; removed",
        ),
    ] {
        let before = s.h.doc().clone();
        s.run(Command::Looper(cmd));
        let items = core_model::diff::describe(&before, s.h.doc());
        let said: Vec<_> = items.iter().map(|i| i.change.as_str()).collect();
        assert_eq!(said.join("; "), words);
        assert_eq!(items[0].thing, "Strip Bus");
    }
    // A bus that is gone has its name from the song before.
    s.set(0, LoopChange::Output(Some(echo)));
    let before = s.h.doc().clone();
    let Output::Bus(strip) = echo else {
        panic!("a bus");
    };
    s.run(Command::Mixer(MixerCmd::RemoveBus { strip }));
    let items = core_model::diff::describe(&before, s.h.doc());
    let said: Vec<_> = (items.iter())
        .map(|i| (i.thing.as_str(), i.change.as_str()))
        .collect();
    assert!(
        said.contains(&(
            "Strip Bus",
            "insert Looper Loop 1 output Echo → This channel"
        )),
        "{said:?}"
    );
}

/// A new file on a new track, with `copies` at (tick, offset, length).
fn track(name: &str, copies: &[(i64, u64, u64)]) -> LoopTrack {
    let copy = |&(tick, source_offset, length): &(i64, u64, u64)| LoopCopy {
        tick: Tick(tick),
        source_offset,
        length,
    };
    LoopTrack {
        name: name.into(),
        media: NewMedia {
            path: format!("Media/{name}.caf"),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 1_000,
            content_hash: "abc".into(),
            name: name.into(),
        },
        copies: copies.iter().map(copy).collect(),
    }
}

/// To Track: tracks below the looper's own, each on a channel of its own that
/// is set as the looper's, in one step.
#[test]
fn to_track_is_one_step() {
    let mut s = Song::new();
    let seq = SeqId(0);
    for name in ["Mine", "Last"] {
        s.run(Command::Lane(LaneCmd::Add {
            seq,
            name: name.into(),
            index: None,
        }));
    }
    // No track plays through the bus: the new ones go to the end.
    let both = Command::Looper(LooperCmd::ToTrack {
        slot: s.slot,
        loop_: 0,
        seq,
        tracks: vec![
            track("Loop 1 layer 1", &[(0, 0, 1_000), (700, 3, 500)]),
            track("Loop 1 layer 2", &[(0, 0, 1_000)]),
        ],
    });
    let names = |s: &Song| -> Vec<String> {
        let lanes = &s.h.doc().sequence(seq).unwrap().lanes;
        lanes.iter().map(|l| l.name.clone()).collect()
    };
    let old = names(&s);
    let (strip, gain_db) = (s.strip, -3.5);
    s.run(Command::Mixer(MixerCmd::SetGain { strip, gain_db }));
    s.run(Command::Mixer(MixerCmd::SetPan { strip, pan: 0.25 }));
    let before = s.h.doc().clone();
    let r = s.run(both);
    assert_eq!(s.h.undo_label(), Some("Loop to Track"));
    let mut want = old.clone();
    want.extend(["Loop 1 layer 1".to_string(), "Loop 1 layer 2".to_string()]);
    assert_eq!(names(&s), want);
    let doc = s.h.doc();
    let lanes: Vec<_> = r
        .created
        .iter()
        .filter_map(|id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        })
        .collect();
    assert_eq!(lanes.len(), 2);
    let mut outs = Vec::new();
    for lane in &lanes {
        let l = doc.lane(seq, *lane).unwrap();
        assert!(!l.arm && l.input.is_none());
        outs.push(l.audio_out.unwrap());
        let at = core_model::marks::lane_strip(doc, *lane).unwrap();
        let new = doc.mixer().strip(at).unwrap();
        let own = doc.mixer().strip(strip).unwrap();
        assert_eq!((new.gain_db, new.pan), (-3.5, 0.25));
        assert_eq!(new.output, own.output);
        assert!(new.inserts.is_empty());
    }
    assert_ne!(outs[0], outs[1]);
    let mine = doc
        .media()
        .values()
        .filter(|m| m.name.starts_with("Loop 1 l"));
    assert_eq!(mine.count(), 2);
    let regions = doc
        .all_events()
        .filter(|(_, e)| matches!(e.body, core_model::event::EventBody::AudioRegion { .. }));
    assert_eq!(regions.count(), 3);
    s.h.undo().unwrap();
    assert_eq!(s.h.doc().media(), before.media());
    assert_eq!(s.h.doc().sequences(), before.sequences());
    assert_eq!(s.h.doc().mixer(), before.mixer());
    assert_eq!(s.h.doc().outputs(), before.outputs());

    // From a looper that is not there, or no looper, nothing is made.
    let other = s.insert(plugin("limiter"));
    let before = s.h.doc().clone();
    for slot in [PluginInstanceId(999), other] {
        let tracks = vec![track("Loop 2", &[(0, 0, 10)])];
        let cmd = Command::Looper(LooperCmd::ToTrack {
            slot,
            loop_: 1,
            seq,
            tracks,
        });
        assert!(s.try_run(cmd).is_err());
    }
    // A copy past the file's end is none.
    let tracks = vec![track("Loop 2", &[(0, 600, 500)])];
    let slot = s.slot;
    let cmd = Command::Looper(LooperCmd::ToTrack {
        slot,
        loop_: 1,
        seq,
        tracks,
    });
    assert!(s.try_run(cmd).is_err());
    assert_eq!(*s.h.doc(), before);
}

/// The track of a loop with an output of its own goes there, at 0 dB and
/// centred, as the loop did. The other loop's is set as the channel.
#[test]
fn to_track_of_a_routed_loop_takes_its_output() {
    let mut s = Song::new();
    let (strip, slot, seq) = (s.strip, s.slot, SeqId(0));
    let [drums, echo] = ["Drums", "Echo"].map(|name| Output::Bus(s.bus(name)));
    s.run(Command::Mixer(MixerCmd::SetOutput {
        strip,
        output: drums,
    }));
    let gain_db = -6.0;
    s.run(Command::Mixer(MixerCmd::SetGain { strip, gain_db }));
    s.run(Command::Mixer(MixerCmd::SetPan { strip, pan: -0.5 }));
    s.add(0, 0);
    s.add(1, 0);
    let mut put = |loop_: u8, output: Option<Output>| {
        s.set(0, LoopChange::Output(output));
        let tracks = vec![track("One", &[(0, 0, 10)]), track("Two", &[(0, 0, 10)])];
        let r = s.run(Command::Looper(LooperCmd::ToTrack {
            slot,
            loop_,
            seq,
            tracks,
        }));
        let doc = s.h.doc();
        let made: Vec<_> = (r.created.iter())
            .filter_map(|id| match id {
                AnyId::Lane(l) => core_model::marks::lane_strip(doc, *l),
                _ => None,
            })
            .map(|id| doc.mixer().strip(id).unwrap())
            .map(|s| (s.output, s.gain_db, s.pan))
            .collect();
        s.h.undo().unwrap();
        made
    };
    let as_channel = [(drums, -6.0, -0.5); 2];
    assert_eq!(put(0, Some(echo)), [(echo, 0.0, 0.0); 2]);
    assert_eq!(put(1, Some(echo)), as_channel);
    let master = Output::Master;
    assert_eq!(put(0, Some(master)), [(master, 0.0, 0.0); 2]);
    assert_eq!(put(0, None), as_channel);
}

#[test]
fn an_output_is_one_step_and_undo_restores_it() {
    let mut s = Song::new();
    let echo = Output::Bus(s.bus("Echo"));
    s.add(0, 0);
    let before = s.h.doc().clone();
    s.set(0, LoopChange::Output(Some(echo)));
    assert_eq!((s.row(0).output, s.row(1).output), (Some(echo), None));
    assert_eq!(s.label(), "Change Looper");
    s.h.undo().unwrap();
    assert_eq!(*s.h.doc(), before);
    s.h.redo().unwrap();
    assert_eq!(s.row(0).output, Some(echo));
    s.set(0, LoopChange::Output(None));
    assert_eq!(*s.h.doc(), before);
}

#[test]
fn clear_keeps_the_output() {
    let mut s = Song::new();
    let echo = Output::Bus(s.bus("Echo"));
    s.add(0, 0);
    s.add(1, 0);
    s.set(0, LoopChange::Output(Some(echo)));
    s.set(1, LoopChange::Output(Some(Output::Master)));
    s.clear([true, true]);
    assert!(s.loops().unwrap().is_empty());
    assert_eq!(s.row(0).output, Some(echo));
    assert_eq!(s.row(1).output, Some(Output::Master));
}

#[test]
fn an_output_that_closes_a_circle_is_refused() {
    let mut s = Song::new();
    let feeds = s.bus("Feeds");
    s.run(Command::Mixer(MixerCmd::SetOutput {
        strip: feeds,
        output: Output::Bus(s.strip),
    }));
    s.add(0, 0);
    let before = s.h.doc().clone();
    let set = |to| {
        Command::Looper(LooperCmd::Set {
            slot: s.slot,
            loop_: 0,
            change: LoopChange::Output(Some(to)),
        })
    };
    let (circle, itself) = (set(Output::Bus(feeds)), set(Output::Bus(s.strip)));
    let r = s.try_run(circle);
    assert!(matches!(r, Err(ModelError::RoutingCycle { .. })), "{r:?}");
    let r = s.try_run(itself);
    assert!(
        matches!(r, Err(ModelError::InvalidRoutingTarget { .. })),
        "{r:?}"
    );
    assert_eq!(*s.h.doc(), before);
}

#[test]
fn an_output_may_be_set_on_an_empty_loop_and_while_it_has_layers() {
    let mut s = Song::new();
    let echo = Output::Bus(s.bus("Echo"));
    // To where it goes already: still nothing to keep.
    s.set(0, LoopChange::Output(None));
    assert!(s.loops().is_none());
    s.set(0, LoopChange::Output(Some(echo)));
    assert_eq!(s.row(0).output, Some(echo));
    // Recording keeps it.
    s.add(0, 0);
    s.add(0, 0);
    assert_eq!(s.row(0).output, Some(echo));
    s.set(0, LoopChange::Output(Some(Output::Master)));
    assert_eq!(s.row(0).output, Some(Output::Master));
    assert_eq!(s.layers(0).len(), 2);
}

impl Song {
    /// Loop `i` stops, which is no step.
    fn stop(&mut self, i: usize) {
        let set = self.loops().unwrap();
        let mut at = set.loops.each_ref().map(|l| LoopPlace {
            on: l.on,
            offset_beats: l.offset_beats,
        });
        at[i].on = false;
        self.h.capture_loops(self.slot, at).unwrap();
    }

    /// What To Track makes, on two tracks, of a file of 1,000 frames at these
    /// places: the lengths, the song's end and what is said. Undone again.
    fn put(&mut self, ticks: &[i64]) -> (Vec<u64>, Tick, Vec<String>) {
        let copies: Vec<_> = ticks.iter().map(|t| (*t, 0, 1_000)).collect();
        let r = self.run(Command::Looper(LooperCmd::ToTrack {
            slot: self.slot,
            loop_: 0,
            seq: SeqId(0),
            tracks: vec![track("One", &copies), track("Two", &copies)],
        }));
        let doc = self.h.doc();
        let lengths = (r.created.iter()).filter_map(|id| match id {
            AnyId::Event(e) => match doc.event(*e).unwrap().0.body {
                EventBody::AudioRegion { length, .. } => Some(length),
                _ => None,
            },
            _ => None,
        });
        let (lengths, end) = (lengths.collect(), seq_length(doc, SeqId(0)).unwrap());
        self.h.undo().unwrap();
        (lengths, end, r.warnings)
    }
}

/// A looper that plays with the song plays to its end.
#[test]
fn to_track_keeps_the_end_that_loops_play_to() {
    let song = || {
        let mut s = Song::new();
        let seq = SeqId(0);
        let lane = s.h.doc().sequence(seq).unwrap().lanes[0].id;
        let note = EventBody::note(60, 100, Tick(4 * PPQ));
        let events = vec![EventSpec::new(Tick(0), note)];
        s.run(Command::Event(EventCmd::Insert { seq, lane, events }));
        s
    };
    let cut = |s: &mut Song, what: &str| {
        let end = seq_length(s.h.doc(), SeqId(0)).unwrap();
        let (lengths, now, said) = s.put(&[end.0 - PPQ / 100]);
        let is = now == end;
        assert_eq!(is, lengths[0] < 1_000, "{what}");
        let says =
            "One and Two end where the song ended, so that the rest of the song plays as before.";
        let want: &[&str] = if is { &[says] } else { &[] };
        assert_eq!(said, want, "{what}");
        is
    };
    let options = |s: &mut Song, take_turns, with_song| {
        let slot = s.slot;
        s.run(Command::Looper(LooperCmd::SetOptions {
            slot,
            take_turns,
            stop_at: LoopStopAt::LoopEnd,
            with_song,
        }));
    };
    let mut s = song();
    s.add(0, 0);
    s.add(1, 0);
    assert!(cut(&mut s, "both play"));
    s.stop(0);
    assert!(cut(&mut s, "Loop 2 plays"));
    options(&mut s, true, true);
    assert!(cut(&mut s, "it is its turn"));
    let (strip, slot) = (s.strip, s.slot);
    s.run(Command::Mixer(MixerCmd::SetMute { strip, mute: true }));
    assert!(cut(&mut s, "it can be unmuted"));
    options(&mut s, true, false);
    assert!(!cut(&mut s, "not with the song"));
    options(&mut s, true, true);
    s.run(Command::Mixer(MixerCmd::SetBypass { slot, bypass: true }));
    assert!(!cut(&mut s, "bypassed"));
    s.run(Command::Mixer(MixerCmd::SetBypass {
        slot,
        bypass: false,
    }));
    s.stop(1);
    assert!(!cut(&mut s, "none plays"));
    // Loops of another sequence do not play with this one.
    let mut s = song();
    s.add(0, 1);
    assert!(!cut(&mut s, "another sequence's"));
}

/// A copy near the song's end does not make a longer song of it when that
/// would change what plays to its end.
#[test]
fn to_track_keeps_the_end_that_another_sequence_follows() {
    let mut s = Song::new();
    let seq = SeqId(0);
    s.add(0, 0);
    let first = |s: &Song, seq| s.h.doc().sequence(seq).unwrap().lanes[0].id;
    let insert = |s: &mut Song, seq, body| {
        let (lane, events) = (first(s, seq), vec![EventSpec::new(Tick(0), body)]);
        s.run(Command::Event(EventCmd::Insert { seq, lane, events }));
    };
    insert(&mut s, seq, EventBody::note(60, 100, Tick(4 * PPQ)));
    let end = seq_length(s.h.doc(), seq).unwrap();
    // As the session does before it: this loop does not play on.
    s.stop(0);
    let put = |s: &mut Song, ticks: &[i64]| {
        let (lengths, now, said) = s.put(ticks);
        (lengths, now > end, said)
    };
    // A beat is 24,000 frames.
    let near = end.0 - PPQ / 100;
    let whole = |n| (vec![1_000; n], true, Vec::<String>::new());
    assert_eq!(put(&mut s, &[near]), whole(2), "nothing follows the end");

    insert(&mut s, SeqId(1), EventBody::reference(seq));
    let says =
        "One and Two end where the song ended, so that the rest of the song plays as before.";
    let cut = |lengths: &[u64]| (lengths.to_vec(), false, vec![says.to_string()]);
    let (lengths, longer, said) = put(&mut s, &[near]);
    assert!((239..=241).contains(&lengths[0]), "{lengths:?}");
    assert_eq!((lengths.clone(), longer, said), cut(&[lengths[0]; 2]));
    // Only the last one reaches it.
    let two = [1_000, lengths[0], 1_000, lengths[0]];
    assert_eq!(put(&mut s, &[0, near]), cut(&two));
    // Before it nothing changes, and who puts one after it wants it there.
    let inside = (vec![1_000; 2], false, Vec::new());
    assert_eq!(put(&mut s, &[0]), inside);
    for at in [end.0, end.0 + 4 * PPQ] {
        assert_eq!(put(&mut s, &[at]), whole(2), "{at}");
    }
    assert_eq!(put(&mut s, &[near, end.0]), whole(4));
}
