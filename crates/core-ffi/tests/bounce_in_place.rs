//! Bounce in Place through a session: the files that the job makes, and what
//! happens to the song meanwhile. What the check says is tested in
//! `bounce_in_place_check.rs`.
//!
//! One test at a time: the engine host is process-wide.

mod common;
#[path = "common/in_place.rs"]
mod in_place;

use core_engine::fixtures::Q;
use core_engine::offline::FakeInput;
use core_media::caf::CafReader;
use core_model::automation::AutomationTarget;
use core_model::command::{Command, LaneCmd, MixerCmd, RegionCmd, SequenceCmd, SettingsCmd};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, Fade, LoopCount};
use core_model::format::{AudioFormat, BitDepth};
use core_model::ids::{DestId, EventId, LaneId, PluginInstanceId, SeqId, StepRowId, StripId};
use core_model::lane::{InputChannels, LaneInput};
use core_model::mixer::{ParamId, StripKind};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::sequence::LoopRange;
use core_model::time::Tick;
use in_place::*;
use std::path::Path;
use std::sync::Arc;
use vizdaw_ffi::automation::{AutomationModeRow, GesturePhaseRow};
use vizdaw_ffi::host::set_fake_input;
use vizdaw_ffi::pattern::PatternEdit;
use vizdaw_ffi::recovery::set_autosave_interval_ms;
use vizdaw_ffi::{
    AutomationTargetRow, BitDepthRow, BounceRequestRow, ContainerRow, EditCommand, EventEdit,
    EventKindRow, EventRow, ImportTargetRow, JobRow, JobStateRow, LaneEdit, ProjectFormatRow,
    RecordSpecRow, Session, VizError,
};

#[test]
fn the_file_is_float_and_does_not_clip() {
    let _g = serial();
    let mut s = Song::played();
    s.run(Command::Settings(SettingsCmd::SetFormat {
        format: AudioFormat {
            sample_rate: RATE,
            depth: BitDepth::Int16,
        },
        swaps: Vec::new(),
    }));
    let (pad, strip) = (s.pad, s.strip);
    // The synth plays at a quarter of full scale.
    for _ in 0..3 {
        s.gain(strip, 2.0);
    }
    // The fader is after what is taken.
    s.run(Command::Mixer(MixerCmd::SetGain {
        strip,
        gain_db: -6.0,
    }));
    let d = s.saved(&[]);
    let files = d.made(d.start(&[pad]).unwrap());
    let [f] = files.as_slice() else {
        panic!("{} files", files.len());
    };
    assert_eq!(f.depth, BitDepth::Float32);
    assert!((1.95..=2.0).contains(&f.peak()), "{}", f.peak());
    assert_eq!((f.part, f.from, f.tail_cut), (0, strip, false));
    assert_eq!(f.name, "Media/Pad (bounced).caf");
    done(d.x);
}

#[test]
fn the_file_starts_at_the_first_region() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 64);
    s.region(pad, 64, 2);
    let first = s.b.lane(seq, "First", None).unwrap();
    s.audio(first, "vox 2", 0);
    let mut soft = vec![0.5; 48_000];
    soft[..100].fill(0.0);
    let d = s.saved(&[("vox", &soft), ("vox 2", &soft)]);
    let files = d.made(d.start(&[pad, vox, first]).unwrap());
    assert_eq!(files.len(), 3);
    let (pad, vox, first) = (&files[0], &files[1], &files[2]);
    // With silence before the sound it is the region's own start.
    assert_eq!((vox.part, vox.tick), (1, 64 * Q));
    assert_eq!(vox.heard(), (100, 47_999));
    assert_eq!(vox.frames(), 48_000 + EDGE);
    // This one is loud at once: it begins earlier, by the ramp and less than
    // a tick more.
    assert!(pad.tick < 64 * Q);
    let (from, _) = pad.heard();
    assert!((EDGE..=EDGE + 2).contains(&from), "{from}");
    // The song has no room before its first frame.
    assert_eq!((first.tick, first.heard().0), (0, 100));
    done(d.x);
}

/// The new region's ramp comes before a sound that is not loud yet, too.
#[test]
fn a_sound_that_begins_softly_is_not_ramped() {
    let _g = serial();
    let mut s = Song::played();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 4);
    let mut audio = [0.5; 48_000];
    // Below −96 dBFS.
    audio[..60].fill(1e-5);
    let d = s.saved(&[("vox", &audio)]);
    let file = d.made(d.start(&[vox]).unwrap()).remove(0);
    let begins = file.tick as f64 * BEAT as f64 / Q as f64;
    let sound = file.left.iter().position(|x| *x != 0.0).unwrap();
    assert!(file.heard().0 > sound as u64 + 30, "it is soft at first");
    assert!(sound as u64 >= EDGE, "after {sound} frames");
    assert!(begins <= (4 * BEAT - EDGE) as f64 + 1.0, "at {begins}");
    done(d.x);
}

/// The file is where it was in the song, the pickup included.
#[test]
fn a_pickup_is_in_the_file() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    s.run(Command::Sequence(
        core_model::command::SequenceCmd::SetStartOffset {
            seq,
            offset: Tick(2 * Q),
        },
    ));
    s.notes(pad, vec![note(-1, 1)]);
    let d = s.saved(&[]);
    let files = d.made(d.start(&[pad]).unwrap());
    assert!(files[0].tick < -Q && files[0].tick > -Q - Q / 100);
    assert!(files[0].heard().0 >= EDGE);
    done(d.x);
}

/// "Pad" with a click of one frame at its start, near a full one, into an echo
/// that repeats it every `time` half seconds. With `later`, the song goes on
/// for long after it.
fn click(time: f64, later: bool) -> (Disk, LaneId) {
    let mut s = Song::new();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    // A tick is one frame, and so is the click.
    s.b.tempo(seq, &[(0, 160, false)]).unwrap();
    let click = EventSpec::new(Tick(0), EventBody::note(60, 100, Tick(1)));
    s.notes(pad, vec![click]);
    s.gain(strip, 2.0);
    s.gain(strip, 2.0);
    let echo = plugin("vizdaw.test.echo", "Test Echo");
    let slot = s.b.insert(strip, echo).unwrap();
    let params = vec![(ParamId(GAIN), time)];
    s.run(Command::Mixer(MixerCmd::SetPluginParams { slot, params }));
    if later {
        let vox = s.b.lane(seq, "Vox", None).unwrap();
        s.audio(vox, "vox", 200);
    }
    (s.saved(&[("vox", &[0.5; 48_000])]), pad)
}

#[test]
fn a_tail_is_kept_whole() {
    let _g = serial();
    let (d, pad) = click(1.0, false);
    let whole = d.made(d.start(&[pad]).unwrap()).remove(0);
    assert_eq!((whole.tick, whole.heard()), (0, (0, 15 * BEAT)));
    // With room for the region's ramp after the last repeat.
    assert_eq!((whole.frames(), whole.tail_cut), (360_001 + EDGE, false));
    for (k, x) in whole.left.iter().step_by(BEAT as usize).enumerate() {
        assert_eq!(*x, whole.left[0] / (1u32 << k) as f32, "repeat {k}");
    }
    tail_limit(5_000);
    let cut = d.made(d.start(&[pad]).unwrap()).remove(0);
    assert_eq!((cut.frames(), cut.tail_cut), (240_001, true));
    // The limit falls in the silence after the last repeat.
    tail_limit(7_600);
    let near = d.made(d.start(&[pad]).unwrap()).remove(0);
    assert_eq!((near.heard().1, near.tail_cut), (15 * BEAT, false));
    done(d.x);
}

/// Repeats a second apart: silence between them is not the end, also when
/// the song has ended.
#[test]
fn a_slow_echo_is_kept_whole() {
    let _g = serial();
    for later in [false, true] {
        let (d, pad) = click(2.0, later);
        tail_limit(20_000);
        let whole = d.made(d.start(&[pad]).unwrap()).remove(0);
        assert_eq!(whole.heard(), (0, 30 * BEAT), "later: {later}");
        assert_eq!((whole.frames(), whole.tail_cut), (720_001 + EDGE, false));
        // The next repeat is almost a second after the limit.
        tail_limit(5_010);
        let cut = d.made(d.start(&[pad]).unwrap()).remove(0);
        assert_eq!(cut.heard(), (0, 10 * BEAT), "later: {later}");
        assert!(cut.tail_cut, "later: {later}");
        done(d.x);
    }
}

/// An output that no note goes to gets no file.
#[test]
fn a_silent_channel_makes_no_file() {
    let _g = serial();
    let mut s = Song::played();
    let (dest, pad, strip) = (s.synth, s.pad, s.strip);
    s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 1,
        name: "Synth 2".into(),
    }));
    let d = s.saved(&[]);
    let files = d.made(d.start(&[pad]).unwrap());
    let from: Vec<_> = files.iter().map(|f| (f.from, f.name.as_str())).collect();
    assert_eq!(from, [(strip, "Media/Pad (bounced).caf")]);
    done(d.x);
}

/// Two tracks on one instrument take two renders. Each has plug-ins of its
/// own: what automation did in the first is not in the second.
#[test]
fn every_render_begins_afresh() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, synth, strip) = (s.seq, s.pad, s.synth, s.strip);
    let lead = s.b.lane(seq, "Lead", Some(synth)).unwrap();
    s.notes(lead, vec![note(0, 1)]);
    let gain = s.gain(strip, 1.0);
    s.b.insert(strip, plugin("vizdaw.test.echo", "Test Echo"))
        .unwrap();
    let auto = s.b.lane(seq, "Auto", None).unwrap();
    let target = AutomationTarget::PluginParam(gain, ParamId(GAIN));
    for (beat, value) in [(0, 1.0), (2, 0.25)] {
        s.b.event(seq, auto, beat * Q, EventBody::automation(target, value))
            .unwrap();
    }
    let d = s.saved(&[]);
    let files = d.made(d.start(&[pad, lead]).unwrap());
    let names: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        ["Media/Pad (bounced).caf", "Media/Lead (bounced).caf"]
    );
    assert!(files[0].peak() > 0.2);
    assert!(files[0].left == files[1].left, "the same notes");
    assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
    done(d.x);
}

/// The answer to the question is asked for.
#[test]
fn what_is_missing_needs_a_yes() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    s.b.insert(strip, plugin("no.such.reverb", "Reverb X"))
        .unwrap();
    let d = s.saved(&[]);
    let Err(VizError::Model { message }) = d.start(&[pad]) else {
        panic!("it started");
    };
    assert_eq!(message, "Reverb X is missing. Bounce Pad without it?");
    let job = d.ask(&[pad], &[], true).unwrap();
    assert_eq!(d.made(job).len(), 1);
    let problems = d.x.s.job(job).unwrap().problems;
    assert_eq!(
        problems,
        ["Reverb X could not load for the bounce and was bypassed"]
    );
    // A refusal has no way round it.
    let r = d.ask(&[], &[], true);
    assert!(matches!(r, Err(VizError::Model { .. })), "{r:?}");
    done(d.x);
}

/// A file that the song has and the render cannot read: a bounce without it
/// is not what the song plays.
#[test]
fn what_cannot_be_read_fails_the_bounce() {
    let _g = serial();
    let mut s = Song::played();
    let pad = s.pad;
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "here", 0);
    s.audio(vox, "away", 8);
    let d = s.saved(&[("here", &[0.5; 48_000]), ("away", &[0.5; 48_000])]);
    std::fs::remove_file(d.pkg.join("Media/away.caf")).unwrap();
    let before = d.on_disk();
    let row = d.wait(d.start(&[pad, vox]).unwrap());
    assert_eq!(row.state, JobStateRow::Failed, "{row:?}");
    let why = "away could not be read, so nothing was added.";
    assert_eq!(row.message.as_deref(), Some(why));
    assert!(
        row.problems.iter().any(|p| p.starts_with("away: ")),
        "{row:?}"
    );
    assert_eq!(d.on_disk(), before);
    // What the pad is not heard through does not matter.
    assert_eq!(d.made(d.start(&[pad]).unwrap()).len(), 1);
    done(d.x);
}

/// Nor is one without a plug-in that works in the song and did not load for
/// the render.
#[test]
fn a_plugin_that_does_not_load_fails_the_bounce() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    s.gain(strip, 1.0);
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    // The song has its plug-ins; the next to ask for one gets none.
    let bundle = core_host::catalog::Source::clap_bundle(&test_plugins::bundle());
    vizdaw_ffi::catalog::with(|c| c.record(&bundle, Vec::new()));
    let before = d.on_disk();
    let row = d.wait(d.start(&[vox, pad]).unwrap());
    assert_eq!(row.state, JobStateRow::Failed, "{row:?}");
    let why = "Test Synth 4-Out and Test Gain could not load for the bounce, so nothing was \
               added. To bounce without them, bypass them first.";
    assert_eq!(row.message.as_deref(), Some(why));
    assert_eq!(d.on_disk(), before);
    assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
    assert_eq!(d.made(d.start(&[vox]).unwrap()).len(), 1);
    done(d.x);
}

/// Nor one that the engine had to bypass while it rendered.
#[test]
fn a_plugin_that_goes_wrong_fails_the_bounce() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    s.b.insert(strip, plugin("vizdaw.test.nan", "Test NaN"))
        .unwrap();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let before = d.on_disk();
    let row = d.wait(d.start(&[vox, pad]).unwrap());
    assert_eq!(row.state, JobStateRow::Failed, "{row:?}");
    let why = "Test NaN stopped working during the bounce, so nothing was added. \
               To bounce without it, bypass it first.";
    assert_eq!(row.message.as_deref(), Some(why));
    assert_eq!(d.on_disk(), before);
    assert_eq!(d.made(d.start(&[vox]).unwrap()).len(), 1);
    done(d.x);
}

#[test]
fn cancel_leaves_no_file() {
    let _g = serial();
    let (d, pad, vox) = two();
    let before = (d.on_disk(), d.x.s.debug_document_json());
    // In the render, in the first import and in the second.
    for at in [0.4, 0.82, 0.95] {
        d.x.s.debug_bounce_cancel_at(Some(at)).unwrap();
        let job = d.start(&[pad, vox]).unwrap();
        assert_eq!(d.wait(job).state, JobStateRow::Cancelled, "{at}");
        let after = (d.on_disk(), d.x.s.debug_document_json());
        assert_eq!(after, before, "{at}");
    }
    assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
    done(d.x);
}

#[test]
fn a_failed_write_leaves_no_file() {
    let _g = serial();
    let (d, pad, vox) = two();
    let before = (d.on_disk(), d.x.s.debug_document_json());
    for at in [0, 1] {
        d.x.s.debug_bounce_fail_import(Some(at)).unwrap();
        let row = d.wait(d.start(&[pad, vox]).unwrap());
        assert_eq!(row.state, JobStateRow::Failed, "{at}");
        let name = ["Pad (bounced)", "Vox (bounced)"][at as usize];
        assert!(row.message.unwrap().starts_with(name), "{at}");
        let after = (d.on_disk(), d.x.s.debug_document_json());
        assert_eq!(after, before, "{at}");
    }
    done(d.x);
}

/// A name that a file or the song's history has is not taken.
#[test]
fn a_file_is_never_replaced() {
    let _g = serial();
    let (d, pad, _) = two();
    let there = d.pkg.join("Media/Pad (bounced).caf");
    std::fs::write(&there, b"mine").unwrap();
    let files = d.made(d.start(&[pad]).unwrap());
    assert_ne!(files[0].name, "Media/Pad (bounced).caf");
    assert_eq!(std::fs::read(&there).unwrap(), b"mine");
    done(d.x);
}

#[test]
fn a_second_bounce_is_refused() {
    let _g = serial();
    let (d, pad, vox) = two();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[pad]).unwrap();
    d.busy(d.start(&[vox]));
    refusal(d.x.tracks(&[vox]), "A bounce is running.");
    // To files too, though it changes nothing in the song.
    d.busy(d.x.s.bounce(mix(d.x.seq, d.dir.path())));
    d.x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.made(job).len(), 1);
    assert_eq!(d.on_disk().len(), 2, "{:?}", d.on_disk());
    done(d.x);
}

#[test]
fn while_a_file_bounce_runs() {
    let _g = serial();
    let (d, pad, _) = two();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.x.s.bounce(mix(d.x.seq, d.dir.path())).unwrap();
    d.busy(d.start(&[pad]));
    d.x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Done);
    assert!(d.dir.path().join("mix.wav").exists());
    done(d.x);
}

/// What reads the song's files or changes them all waits.
#[test]
fn exports_and_conversions_wait() {
    let _g = serial();
    let (d, pad, _) = two();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[pad]).unwrap();
    let path = d.dir.path().join("Q.dawproject");
    d.busy(
        d.x.s
            .export_dawproject(vizdaw_ffi::dawproject::DawprojectExportRequestRow {
                seq: d.x.seq.0,
                path: path.display().to_string(),
                replace: false,
                region_gain: vizdaw_ffi::dawproject::RegionGainRow::Apply,
                blocks: vizdaw_ffi::blocks::BlockRule::FixedBars { bars: 4 },
            }),
    );
    d.busy(d.x.s.set_project_format(ProjectFormatRow {
        sample_rate: 44_100,
        depth: BitDepthRow::Int24,
    }));
    d.x.s.cancel_job(job).unwrap();
    d.x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Cancelled);
    done(d.x);
}

/// A minute of audio on "Long", with a plug-in.
fn long() -> (Disk, LaneId, PluginInstanceId) {
    let mut s = Song::new();
    let lane = s.b.lane(s.seq, "Long", None).unwrap();
    let frames = 60 * RATE as usize;
    let m = s.b.media("Media/long.caf", frames as u64, 2).unwrap();
    let none = Fade::default();
    s.b.region(s.seq, lane, 0, m, 0, frames as u64, 0.0, none, none)
        .unwrap();
    let path = s.b.doc().lane(s.seq, lane).unwrap().audio_out.unwrap();
    let strip = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
    let slot = s.gain(strip, 1.0);
    (s.saved(&[("long", &vec![0.5; frames])]), lane, slot)
}

impl Disk {
    /// Waits until the job renders.
    fn renders(&self, job: u64) {
        self.x.until("the render", || {
            self.x.s.job(job).unwrap().progress > 0.0
                || self.x.s.job(job).unwrap().state != JobStateRow::Running
        });
    }
}

#[test]
fn closing_during_a_render_removes_its_files() {
    let _g = serial();
    let (d, lane, _) = long();
    let before = d.on_disk();
    let job = d.start(&[lane]).unwrap();
    d.renders(job);
    d.x.s.close().unwrap();
    assert_eq!(d.on_disk(), before);
    assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
}

/// Finished, and not landed yet.
#[test]
fn closing_before_it_lands_removes_its_files() {
    let _g = serial();
    let (d, pad, vox) = two();
    let before = d.on_disk();
    d.start(&[pad, vox]).unwrap();
    // Nothing lands in an open edit.
    d.x.s.begin_edit("Fader".into()).unwrap();
    d.x.until("the files", || d.x.s.debug_jobs_settled());
    assert_eq!(d.on_disk().len(), before.len() + 2);
    drop(d.x);
    assert_eq!(on_disk(&d.pkg), before);
}

#[test]
fn dropping_the_session_too() {
    let _g = serial();
    for with_plugin in [true, false] {
        let (d, lane, slot) = long();
        if !with_plugin {
            d.x.s.remove_insert(slot.0).unwrap();
        }
        let before = d.on_disk();
        let job = d.start(&[lane]).unwrap();
        d.renders(job);
        let Disk { x, pkg, dir } = d;
        drop(x);
        assert_eq!(on_disk(&pkg), before);
        assert_eq!(vizdaw_ffi::plugins::bounce_hosts(), 0);
        drop(dir);
    }
}

/// Also one that is finished and did not land yet: nothing in the song names
/// it.
#[test]
fn save_during_a_render_keeps_the_new_file() {
    let _g = serial();
    let mut s = Song::new();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[vox]).unwrap();
    d.x.s.save().unwrap();
    d.x.s.debug_hold_jobs(false).unwrap();
    d.settled();
    d.x.s.save().unwrap();
    assert!(d.x.s.debug_in_place_made(job).is_empty(), "it landed");
    assert_eq!(d.made(job).len(), 1);
    // The song names it from here on.
    d.x.s.save().unwrap();
    assert_eq!(d.files(job).len(), 1);
    done(d.x);
}

#[test]
fn save_as_during_a_render_is_refused() {
    let _g = serial();
    let (d, pad, _) = two();
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[pad]).unwrap();
    let to = d.dir.path().join("Q.vizdaw");
    let Err(VizError::Busy { message }) = d.x.s.save_as(to.display().to_string()) else {
        panic!("it was saved");
    };
    assert_eq!(message, "Wait for the bounce to finish, then save.");
    assert!(!to.exists());
    d.x.s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.made(job).len(), 1);
    done(d.x);
}

#[test]
fn playback_keeps_running_during_a_render() {
    let _g = serial();
    let (d, lane, _) = long();
    d.x.s.play(d.x.seq.0).unwrap();
    d.x.until("the song", || d.x.s.transport().unwrap().tick > 0);
    let job = d.start(&[lane]).unwrap();
    d.renders(job);
    let from = d.x.s.transport().unwrap().tick;
    // It lands later: a region that is new where the song plays is read
    // from the disk first.
    d.x.s.begin_edit("Fader".into()).unwrap();
    d.x.until("the files", || d.x.s.debug_jobs_settled());
    let t = d.x.s.transport().unwrap();
    assert!(t.playing && t.tick > from, "{t:?}");
    assert_eq!(t.faults, Vec::<String>::new());
    d.x.s.end_edit().unwrap();
    assert_eq!(d.made(job).len(), 1);
    assert!(d.x.s.transport().unwrap().playing);
    d.x.s.stop().unwrap();
    done(d.x);
}

/// A file that is ready while the song records waits for the take.
#[test]
fn it_does_not_land_in_a_recording() {
    let _g = serial();
    set_fake_input(Some(FakeInput::Signals));
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let lane = s.b.lane(seq, "In", None).unwrap();
    let input = Some(LaneInput::Audio {
        channels: InputChannels::Mono(0),
        return_of: None,
    });
    s.run(Command::Lane(LaneCmd::SetInput { seq, lane, input }));
    s.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane,
        mute: None,
        solo: None,
        arm: Some(true),
    }));
    let d = s.saved(&[]);
    let job = d.start(&[pad]).unwrap();
    let spec = RecordSpecRow {
        replace: true,
        punch: None,
        looped: false,
        count_in_bars: 0,
        pre_roll_bars: 0,
        passes_as_takes: true,
    };
    d.x.s.record(seq.0, spec).unwrap();
    d.busy(d.start(&[pad]));
    d.x.until("the file", || d.x.s.debug_jobs_settled());
    d.x.until("a take", || d.x.s.record_state().unwrap().frames > 4_800);
    assert_eq!(d.x.s.job(job).unwrap().state, JobStateRow::Running);
    d.x.s.stop().unwrap();
    assert_eq!(d.made(job).len(), 1);
    // After the take, in a step of its own.
    let media = d.x.s.media().unwrap().len();
    assert_eq!(media, 2);
    assert_eq!(d.undo_label().as_deref(), Some("Bounce in Place"));
    d.x.s.undo().unwrap();
    assert_eq!(d.x.s.media().unwrap().len(), 1, "the take stays");
    done(d.x);
}

// What happens to the song meanwhile.

const CHANGED: &str = "Pad changed while it was being bounced, so nothing was added.";

/// "Pad" through a gain whose knob the song moves.
fn ridden() -> (Disk, LaneId, PluginInstanceId) {
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let auto = s.b.lane(seq, "Auto", None).unwrap();
    let target = AutomationTarget::PluginParam(gain, ParamId(GAIN));
    for (beat, value) in [(0, 1.0), (1, 0.5), (2, 0.25)] {
        s.b.event(seq, auto, beat * Q, EventBody::automation(target, value))
            .unwrap();
    }
    (s.saved(&[]), pad, gain)
}

/// Starts a bounce, does `meanwhile`, and lets it end.
#[track_caller]
fn meanwhile(d: &Disk, lane: LaneId, meanwhile: impl FnOnce(&Session)) -> JobRow {
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[lane]).unwrap();
    meanwhile(&d.x.s);
    d.x.s.debug_hold_jobs(false).unwrap();
    d.wait(job)
}

/// The song moves a knob, so that Save has new bytes for the plug-in. The
/// user changed nothing.
#[test]
fn a_save_that_stores_a_plugins_state_lands() {
    let _g = serial();
    let (d, pad, gain) = ridden();
    let mut states = Vec::new();
    let row = meanwhile(&d, pad, |s| {
        states.push(s.debug_slot_state(gain.0).unwrap());
        s.play(d.x.seq.0).unwrap();
        for eighth in [3, 5] {
            let there = Q * eighth / 2;
            d.x.until("the song", || s.transport().unwrap().tick > there);
            s.save().unwrap();
            states.push(s.debug_slot_state(gain.0).unwrap());
        }
        s.stop().unwrap();
    });
    assert!(
        states[0] != states[1] && states[1] != states[2],
        "new bytes"
    );
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// An autosave stores them too, and a knob that the user moved before it
/// still counts.
#[test]
fn an_autosave_during_a_render() {
    let _g = serial();
    for moved in [false, true] {
        let (d, pad, gain) = ridden();
        let mut wait = Vec::new();
        let row = meanwhile(&d, pad, |s| {
            wait.push(s.debug_slot_state(gain.0).unwrap());
            s.play(d.x.seq.0).unwrap();
            d.x.until("the song", || s.transport().unwrap().tick > 3 * Q / 2);
            // Something to save.
            s.set_gain(d.x.s.mixer().unwrap().strips[0].id, -3.0)
                .unwrap();
            if moved {
                s.set_param(gain.0, LATENCY, 64.0).unwrap();
            }
            set_autosave_interval_ms(10);
            d.x.until("the autosave", || {
                s.debug_slot_state(gain.0).unwrap() != wait[0]
            });
            set_autosave_interval_ms(120_000);
            s.stop().unwrap();
        });
        let want = if moved {
            JobStateRow::Failed
        } else {
            JobStateRow::Done
        };
        assert_eq!(row.state, want, "{moved}: {row:?}");
        done(d.x);
    }
}

/// Steps that change nothing in the render, and one that is taken back.
#[test]
fn other_edits_do_not_matter() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let d = s.saved(&[]);
    let row = meanwhile(&d, pad, |s| {
        s.set_gain(strip.0, -6.0).unwrap();
        s.debug_set_slot_param(gain.0, GAIN, 0.5).unwrap();
        s.undo().unwrap();
        s.save().unwrap();
    });
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// A knob that the user moves, whether it is a step yet, saved, or neither.
#[test]
fn a_knob_that_is_moved_makes_it_stale() {
    let _g = serial();
    type Move = fn(&Session, u64);
    let moves: [(&str, Move); 4] = [
        ("a step", |s, g| {
            s.debug_set_slot_param(g, GAIN, 0.5).unwrap();
        }),
        ("a step, saved", |s, g| {
            s.debug_set_slot_param(g, GAIN, 0.5).unwrap();
            s.save().unwrap();
        }),
        ("no step", |s, g| s.set_param(g, GAIN, 0.5).unwrap()),
        ("no step, saved", |s, g| {
            s.set_param(g, GAIN, 0.5).unwrap();
            s.save().unwrap();
        }),
    ];
    for (what, turn) in moves {
        let mut s = Song::played();
        let (pad, strip) = (s.pad, s.strip);
        let gain = s.gain(strip, 1.0);
        let d = s.saved(&[]);
        let before = d.on_disk();
        let row = meanwhile(&d, pad, |s| turn(s, gain.0));
        assert_eq!(row.state, JobStateRow::Failed, "{what}: {row:?}");
        assert_eq!(row.message.as_deref(), Some(CHANGED), "{what}");
        assert_eq!(d.on_disk(), before, "{what}");
        done(d.x);
    }
}

/// A hand on the knob while the song plays writes automation, which is not in
/// the song before the hand lets go or the song stops.
#[test]
fn a_knob_that_is_being_written_makes_it_stale() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    s.audio(vox, "vox", 200);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let before = d.on_disk();
    let s = &d.x.s;
    s.set_automation_mode(vec![strip.0], AutomationModeRow::Touch)
        .unwrap();
    let knob = AutomationTargetRow::PluginParam {
        slot: gain.0,
        param: GAIN,
    };
    for (lane, want) in [(pad, JobStateRow::Failed), (vox, JobStateRow::Done)] {
        s.debug_hold_jobs(true).unwrap();
        let job = d.start(&[lane]).unwrap();
        s.play(seq.0).unwrap();
        d.x.until("the song", || s.transport().unwrap().tick > Q / 2);
        s.gesture(knob, GesturePhaseRow::Touch { value: None })
            .unwrap();
        s.gesture(knob, GesturePhaseRow::Value { value: 0.2 })
            .unwrap();
        d.x.until("the plug-in", || {
            (s.debug_plugin_param(gain.0, GAIN).unwrap() - 0.4).abs() < 1e-6
        });
        s.debug_hold_jobs(false).unwrap();
        let row = d.wait(job);
        assert_eq!(row.state, want, "{row:?}");
        if lane == pad {
            assert_eq!(row.message.as_deref(), Some(CHANGED));
            assert_eq!(d.on_disk(), before);
        }
        s.gesture(knob, GesturePhaseRow::Release).unwrap();
        s.stop().unwrap();
    }
    done(d.x);
}

/// The same for a fader held on a channel that the pad listens to. Another
/// channel's changes nothing.
#[test]
fn a_keys_fader_that_is_being_written_makes_it_stale() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let instrument = plugin("vizdaw.test.synth4", "Test Synth 4-Out");
    let (dest, _) = s.b.plugin_dest("Kick", instrument).unwrap();
    let lane = s.b.lane(seq, "Kick", Some(dest)).unwrap();
    s.notes(lane, vec![note(0, 1)]);
    let kick = s.b.strip_of(StripKind::Instrument(dest)).unwrap();
    s.key(strip, kick, plugin("vizdaw.test.ducker", "Test Ducker"));
    let lane = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(lane, "vox", 0);
    let path = s.b.doc().lane(seq, lane).unwrap().audio_out.unwrap();
    let vox = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let s = &d.x.s;
    s.set_automation_mode(vec![kick.0, vox.0], AutomationModeRow::Touch)
        .unwrap();
    for (held, want) in [(kick, JobStateRow::Failed), (vox, JobStateRow::Done)] {
        let fader = AutomationTargetRow::StripFader { strip: held.0 };
        let row = meanwhile(&d, pad, |s| {
            s.play(seq.0).unwrap();
            d.x.until("the song", || s.transport().unwrap().tick > Q / 2);
            s.gesture(fader, GesturePhaseRow::Touch { value: None })
                .unwrap();
            s.gesture(fader, GesturePhaseRow::Value { value: 0.2 })
                .unwrap();
        });
        assert_eq!(row.state, want, "{row:?}");
        if held == kick {
            let why = "Kick, which Pad listens to, changed while Pad was being bounced, \
                       so nothing was added.";
            assert_eq!(row.message.as_deref(), Some(why));
        }
        s.gesture(fader, GesturePhaseRow::Release).unwrap();
        s.stop().unwrap();
    }
    done(d.x);
}

const WAITS: &str = "Stop the song to add the bounce. It waits for the automation that is \
                     being written on Pad.";

/// "Pad" with a fader that its channel's mode writes, in a song that plays on
/// for a while.
struct Fading {
    d: Disk,
    pad: LaneId,
    strip: u64,
    fader: AutomationTargetRow,
}

impl Fading {
    fn new(mode: AutomationModeRow) -> Fading {
        let mut s = Song::played();
        let (pad, strip) = (s.pad, s.strip.0);
        let vox = s.b.lane(s.seq, "Vox", None).unwrap();
        s.audio(vox, "vox", 200);
        let (seq, range) = (
            s.seq,
            Some(LoopRange {
                start: Tick(0),
                end: Tick(8 * Q),
            }),
        );
        s.run(Command::Sequence(SequenceCmd::SetLoopRange { seq, range }));
        let d = s.saved(&[("vox", &[0.5; 48_000])]);
        d.x.s.set_automation_mode(vec![strip], mode).unwrap();
        let fader = AutomationTargetRow::StripFader { strip };
        Fading {
            d,
            pad,
            strip,
            fader,
        }
    }

    fn play(&self) {
        let s = &self.d.x.s;
        s.play(self.d.x.seq.0).unwrap();
        self.d
            .x
            .until("the song", || s.transport().unwrap().tick > Q / 2);
    }

    /// A hand moves the fader and stays on it.
    fn hold(&self) {
        let s = &self.d.x.s;
        for phase in [
            GesturePhaseRow::Touch { value: None },
            GesturePhaseRow::Value { value: 0.2 },
        ] {
            s.gesture(self.fader, phase).unwrap();
        }
    }

    fn release(&self) {
        let s = &self.d.x.s;
        s.gesture(self.fader, GesturePhaseRow::Release).unwrap();
    }

    /// Bounces the pad, and sees that it is ready and waits.
    #[track_caller]
    fn waits(&self) -> u64 {
        let job = self.d.start(&[self.pad]).unwrap();
        self.d
            .x
            .until("the file", || self.d.x.s.debug_jobs_settled());
        self.still_waits(job);
        job
    }

    #[track_caller]
    fn still_waits(&self, job: u64) {
        self.still_waits_with(job, WAITS);
    }

    #[track_caller]
    fn still_waits_with(&self, job: u64, why: &str) {
        for _ in 0..5 {
            self.d.x.s.idle().unwrap();
        }
        let row = self.d.x.s.job(job).unwrap();
        assert_eq!(row.state, JobStateRow::Running, "{row:?}");
        assert_eq!(row.message.as_deref(), Some(why));
        // Stop puts the moves so far on a track of their own.
        let lanes = self.d.lanes();
        let added = lanes.iter().any(|(name, _)| name.contains("(bounced)"));
        assert!(!added, "{lanes:?}");
        let files = self.d.on_disk();
        assert_eq!(files.len(), 2, "{files:?}");
    }

    /// It is done, and the new track's fader goes where the old one's goes.
    #[track_caller]
    fn landed(&self, job: u64) -> Vec<f64> {
        let row = self.d.wait(job);
        assert_eq!((row.state, row.message), (JobStateRow::Done, None));
        let (_, new) = self.d.report(job);
        let doc = self.d.doc();
        let moves = |strip| {
            let lanes = &doc.sequence(self.d.x.seq).unwrap().lanes;
            let events = lanes
                .iter()
                .flat_map(|l| l.active().unwrap().events.values());
            let mut on: Vec<(i64, f64)> = events
                .filter_map(|e| match e.body {
                    EventBody::Automation { target, value, .. }
                        if target == AutomationTarget::StripFader(strip)
                            // Write mode adds a point before the song's
                            // first tick, which is never played.
                            && e.tick >= Tick(0) =>
                    {
                        Some((e.tick.0, value))
                    }
                    _ => None,
                })
                .collect();
            on.sort_by(|a, b| a.partial_cmp(b).unwrap());
            on
        };
        let new = moves(strip_of(&doc, new[0]).id);
        assert_eq!(new, moves(StripId(self.strip)));
        assert!(!new.is_empty());
        new.into_iter().map(|(_, value)| value).collect()
    }
}

/// The fader of the bounced channel is not in the file but copied, so the
/// landing waits until its moves are in the song.
#[test]
fn it_waits_for_the_sources_own_fader() {
    let _g = serial();
    let x = Fading::new(AutomationModeRow::Touch);
    x.play();
    x.hold();
    let job = x.waits();
    x.release();
    x.still_waits(job);
    x.d.x.s.save().unwrap();
    x.still_waits(job);
    x.d.x.s.stop().unwrap();
    let to = x.landed(job);
    assert!(to.iter().any(|v| (v - 0.2).abs() < 1e-6), "{to:?}");
    assert_eq!(x.d.undo_label().as_deref(), Some("Bounce in Place"));
    x.d.x.s.undo().unwrap();
    assert_eq!(x.d.undo_label().as_deref(), Some("Write Automation"));
    done(x.d.x);
}

/// Write mode writes the fader where it stands, with no hand on it.
#[test]
fn it_waits_for_write_mode_until_the_song_stops() {
    let _g = serial();
    let x = Fading::new(AutomationModeRow::Write);
    x.play();
    let job = x.waits();
    x.d.x.s.stop().unwrap();
    x.landed(job);
    // It holds nothing while the song stands.
    assert_eq!(
        x.d.wait(x.d.start(&[x.pad]).unwrap()).state,
        JobStateRow::Done
    );
    done(x.d.x);
}

/// A loop's pass is in the song soon after it ends.
#[test]
fn a_loop_ends_the_wait() {
    let _g = serial();
    let x = Fading::new(AutomationModeRow::Touch);
    x.d.x.s.set_loop(true).unwrap();
    x.play();
    x.hold();
    let job = x.waits();
    x.release();
    let to = x.landed(job);
    assert!(to.iter().any(|v| (v - 0.2).abs() < 1e-6), "{to:?}");
    assert!(x.d.x.s.transport().unwrap().playing);
    x.d.x.s.stop().unwrap();
    done(x.d.x);
}

/// A fader that is moved and writes nothing is an edit like another.
#[test]
fn it_does_not_wait_for_a_fader_that_is_not_written() {
    let _g = serial();
    let x = Fading::new(AutomationModeRow::Read);
    x.play();
    x.hold();
    x.release();
    let row = x.d.wait(x.d.start(&[x.pad]).unwrap());
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    assert!(x.d.x.s.transport().unwrap().playing);
    x.d.x.s.stop().unwrap();
    done(x.d.x);
}

/// The song stands, so stopping it is no help.
#[test]
fn a_hand_still_on_the_fader_after_stop_is_told_to_let_go() {
    let _g = serial();
    let x = Fading::new(AutomationModeRow::Touch);
    x.play();
    x.hold();
    let job = x.waits();
    x.d.x.s.stop().unwrap();
    x.d.x
        .until("the stop", || !x.d.x.s.transport().unwrap().playing);
    x.still_waits_with(
        job,
        "Let go of the control to add the bounce. It waits for the automation that is being \
         written on Pad.",
    );
    let to = x.d.dir.path().join("Q.vizdaw").display().to_string();
    x.d.save_as_waits(
        &to,
        "A bounce waits to be added. Let go of the control, then save.",
    );
    x.release();
    x.landed(job);
    x.d.x.s.save_as(to).unwrap();
    done(x.d.x);
}

/// Waiting does not help: the song plays on.
#[test]
fn save_as_while_it_waits_says_to_stop_the_song() {
    let _g = serial();
    let x = Fading::new(AutomationModeRow::Touch);
    x.play();
    x.hold();
    let job = x.waits();
    let to = x.d.dir.path().join("Q.vizdaw").display().to_string();
    let why = "A bounce waits to be added. Stop the song, then save.";
    x.d.save_as_waits(&to, why);
    x.release();
    x.d.save_as_waits(&to, why);
    x.d.x.s.stop().unwrap();
    x.landed(job);
    x.d.x.s.save_as(to).unwrap();
    done(x.d.x);
}

#[test]
fn cancelled_or_closed_while_it_waits() {
    let _g = serial();
    let x = Fading::new(AutomationModeRow::Touch);
    let before = x.d.on_disk();
    x.play();
    x.hold();
    let job = x.waits();
    x.d.x.s.cancel_job(job).unwrap();
    let row = x.d.wait(job);
    assert_eq!((row.state, row.message), (JobStateRow::Cancelled, None));
    assert_eq!((x.d.on_disk(), x.d.lanes().len()), (before.clone(), 2));
    x.waits();
    x.d.x.s.close().unwrap();
    assert_eq!(x.d.on_disk(), before);
}

/// What a plug-in says after the last `idle` counts, wherever the bounce lands
/// from.
#[test]
fn a_change_just_before_it_lands_is_seen() {
    let _g = serial();
    type Land = fn(&Session, u64);
    let ways: [(&str, Land); 3] = [
        ("job", |s, job| drop(s.job(job).unwrap())),
        ("report", |s, job| {
            assert_eq!(s.bounce_in_place_report(job), None);
        }),
        ("end_edit", |s, _| drop(s.end_edit().unwrap())),
    ];
    for (what, land) in ways {
        let mut s = Song::played();
        let (seq, pad, strip) = (s.seq, s.pad, s.strip);
        let gain = s.gain(strip, 1.0);
        let auto = s.b.lane(seq, "Auto", None).unwrap();
        let target = AutomationTarget::PluginParam(gain, ParamId(GAIN));
        for beat in 0..200 {
            let value = if beat % 2 == 0 { 0.5 } else { 0.25 };
            s.b.event(seq, auto, beat * Q, EventBody::automation(target, value))
                .unwrap();
        }
        let d = s.saved(&[]);
        let s = &d.x.s;
        let switch = u64::from(test_plugins::PARAM_REPORTS_GAIN);
        s.set_param(gain.0, switch, 1.0).unwrap();
        s.set_automation_mode(vec![strip.0], AutomationModeRow::Touch)
            .unwrap();
        s.idle().unwrap();
        s.save().unwrap();
        s.play(seq.0).unwrap();
        d.x.until("the song", || s.transport().unwrap().tick > Q / 2);
        // Its own fader keeps it from landing.
        let fader = AutomationTargetRow::StripFader { strip: strip.0 };
        s.gesture(fader, GesturePhaseRow::Touch { value: Some(0.2) })
            .unwrap();
        let job = d.start(&[pad]).unwrap();
        d.x.until("the file", || s.debug_jobs_settled());
        s.idle().unwrap();
        assert_eq!(s.job(job).unwrap().state, JobStateRow::Running);
        // From here on the user may turn its knobs, and no `idle` runs.
        s.set_window_open(gain.0, true).unwrap();
        let there = s.transport().unwrap().tick + 2 * Q;
        let until = std::time::Instant::now() + common::wait_limit();
        while s.transport().unwrap().tick < there {
            assert!(std::time::Instant::now() < until, "the song plays");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        s.gesture(fader, GesturePhaseRow::Release).unwrap();
        s.stop().unwrap();
        land(s, job);
        let row = s.job(job).unwrap();
        assert_eq!(row.state, JobStateRow::Failed, "{what}: {row:?}");
        assert_eq!(row.message.as_deref(), Some(CHANGED), "{what}");
        done(d.x);
    }
}

/// The song ends inside the pad's tail, and later after an edit elsewhere.
#[test]
fn the_songs_end_that_moves_is_said() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let bass = plugin("vizdaw.test.synth4", "Test Synth 4-Out");
    let (bass, _) = s.b.plugin_dest("Bass", bass).unwrap();
    let bass = s.b.lane(seq, "Bass", Some(bass)).unwrap();
    s.notes(bass, vec![note(0, 1)]);
    let d = s.saved(&[]);
    let (lanes, files) = (d.lanes(), d.on_disk());
    let row = meanwhile(&d, pad, |s| {
        let mut row = EventRow::blank(0, 4 * Q, EventKindRow::Note);
        (row.pitch, row.velocity, row.duration) = (48, 0x8000, Q);
        let (seq, lane, events) = (seq.0, bass.0, vec![row]);
        event(s, EventEdit::Insert { seq, lane, events });
    });
    let why = "The song's end moved while Pad was being bounced, so nothing was added. Try again.";
    nothing_added(&d, &row, why, &lanes, &files);
    done(d.x);
}

/// So does an edit of the part.
#[test]
fn a_changed_part_makes_it_stale() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let take = s.b.doc().lane(seq, pad).unwrap().active().unwrap();
    let note = take
        .events
        .values()
        .find(|e| matches!(e.body, EventBody::Note { .. }));
    let note = note.unwrap().id.0;
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let before = d.on_disk();
    let higher = |s: &Session, pitch: u8| {
        let edit = vizdaw_ffi::edit::EventEdit::SetPitch {
            events: vec![note],
            pitch,
        };
        s.edit(vizdaw_ffi::edit::EditCommand::Event { edit }, None)
            .unwrap();
    };
    let row = meanwhile(&d, pad, |s| higher(s, 61));
    assert_eq!(row.message.as_deref(), Some(CHANGED));
    assert_eq!(d.on_disk(), before);
    // Another track's edit does not.
    let row = meanwhile(&d, vox, |s| higher(s, 62));
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// A file that comes back or goes missing meanwhile is heard, or is not.
#[test]
fn what_comes_back_or_goes_missing_makes_it_stale() {
    let _g = serial();
    let mut s = Song::played();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "here", 0);
    s.audio(vox, "away", 8);
    let d = s.saved(&[("here", &[0.5; 48_000]), ("away", &[0.5; 48_000])]);
    let (file, aside) = (d.pkg.join("Media/away.caf"), d.dir.path().join("away.caf"));
    let changed = "Vox changed while it was being bounced, so nothing was added.";
    for back in [false, true] {
        let (from, to) = if back {
            (&aside, &file)
        } else {
            (&file, &aside)
        };
        let s = &d.x.s;
        let job = d.ask(&[vox], &[], back).unwrap();
        d.settled();
        std::fs::rename(from, to).unwrap();
        assert!(s.recheck_media().unwrap());
        let row = d.wait(job);
        assert_eq!(row.message.as_deref(), Some(changed), "back: {back}");
    }
    assert_eq!(d.on_disk().len(), 2, "{:?}", d.on_disk());
    done(d.x);
}

// What it adds to the song.

impl Disk {
    fn doc(&self) -> Document {
        core_model::file::from_json(&self.x.s.debug_document_json()).unwrap()
    }

    /// The tracks, with whether each is muted.
    fn lanes(&self) -> Vec<(String, bool)> {
        let doc = self.doc();
        let lanes = &doc.sequence(self.x.seq).unwrap().lanes;
        lanes.iter().map(|l| (l.name.clone(), l.mute)).collect()
    }

    /// Save As to `to` is refused, and nothing is written.
    #[track_caller]
    fn save_as_waits(&self, to: &str, why: &str) {
        let Err(VizError::Busy { message }) = self.x.s.save_as(to.into()) else {
            panic!("it was saved");
        };
        assert_eq!(message, why);
        assert!(!Path::new(to).exists());
    }

    fn undo_label(&self) -> Option<String> {
        self.x.s.snapshot().unwrap().undo_label
    }

    /// Bounces, and answers what the user is told and the new tracks.
    #[track_caller]
    fn land(&self, lanes: &[LaneId], regions: &[EventId]) -> (Vec<String>, Vec<LaneId>) {
        let job = self.ask(lanes, regions, false).unwrap();
        let row = self.wait(job);
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
        self.report(job)
    }

    #[track_caller]
    fn report(&self, job: u64) -> (Vec<String>, Vec<LaneId>) {
        let r = self.x.s.bounce_in_place_report(job).expect("a report");
        (r.sentences, r.new_lanes.into_iter().map(LaneId).collect())
    }

    /// What the song sounds like, both sides in turn.
    #[track_caller]
    fn sound(&self) -> Vec<f32> {
        let path = self.dir.path().join("sound.caf");
        let job = self.x.s.bounce(BounceRequestRow {
            container: ContainerRow::Caf,
            depth: BitDepthRow::Float32,
            path: Some(path.display().to_string()),
            replace: true,
            ..mix(self.x.seq, self.dir.path())
        });
        let row = self.wait(job.unwrap());
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
        assert_eq!(row.problems, Vec::<String>::new());
        samples(&path)
    }
}

fn samples(path: &Path) -> Vec<f32> {
    let r = CafReader::open(path).unwrap();
    let mut both = vec![0.0; r.info().frames as usize * 2];
    r.read(0, &mut both, &mut Vec::new()).unwrap();
    both
}

/// The same frames, and silence where one is longer.
#[track_caller]
fn same_sound(a: &[f32], b: &[f32]) {
    assert!(a.iter().any(|x| x.abs() > 0.1), "it sounds");
    let at = |s: &[f32], i: usize| s.get(i).copied().unwrap_or(0.0);
    let differs = (0..a.len().max(b.len())).find(|i| (at(a, *i) - at(b, *i)).abs() > 1e-6);
    if let Some(i) = differs {
        panic!("frame {}: {} and {}", i / 2, at(a, i), at(b, i));
    }
}

fn first_note(d: &Document, seq: SeqId, lane: LaneId) -> (EventId, u8) {
    let take = d.lane(seq, lane).unwrap().active().unwrap();
    let mut notes = take.events.values().filter_map(|e| match e.body {
        EventBody::Note { pitch, .. } => Some((e.id, pitch)),
        _ => None,
    });
    notes.next().unwrap()
}

fn event(s: &Session, edit: EventEdit) {
    s.edit(EditCommand::Event { edit }, None).unwrap();
}

fn pitch(s: &Session, note: EventId, pitch: u8) {
    let events = vec![note.0];
    event(s, EventEdit::SetPitch { events, pitch });
}

fn strip_of(d: &Document, lane: LaneId) -> &core_model::mixer::Strip {
    let strip = core_model::marks::lane_strip(d, lane).unwrap();
    d.mixer().strip(strip).unwrap()
}

#[test]
fn a_bounce_lands_as_one_step() {
    let _g = serial();
    let (d, pad, vox) = two();
    d.x.s
        .set_gain(d.x.s.mixer().unwrap().strips[0].id, -3.0)
        .unwrap();
    let before = (d.doc(), d.undo_label());
    let (said, new) = d.land(&[pad, vox], &[]);
    let lanes = [
        ("Pad", true),
        ("Pad (bounced)", false),
        ("Vox", true),
        ("Vox (bounced)", false),
    ];
    assert_eq!(d.lanes(), lanes.map(|(n, m)| (n.to_string(), m)));
    let doc = d.doc();
    let ids: Vec<LaneId> = doc
        .sequence(d.x.seq)
        .unwrap()
        .lanes
        .iter()
        .map(|l| l.id)
        .collect();
    assert_eq!(new, [ids[1], ids[3]]);
    assert_eq!(
        said,
        [
            "Bounced Pad to “Pad (bounced)”. Bounced Vox to “Vox (bounced)”. \
          Pad and Vox are muted. Undo brings them back."
        ]
    );
    assert_eq!(d.undo_label().as_deref(), Some("Bounce in Place"));
    d.x.s.undo().unwrap();
    assert_eq!((d.doc(), d.undo_label()), before);
    d.x.s.redo().unwrap();
    assert_eq!(d.doc(), doc);
    done(d.x);
}

/// Frame for frame, where a file begins before its region too.
#[test]
fn it_plays_where_it_played() {
    let _g = serial();
    // Before bar 1.
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    s.run(Command::Sequence(
        core_model::command::SequenceCmd::SetStartOffset {
            seq,
            offset: Tick(2 * Q),
        },
    ));
    s.b.tempo(seq, &[(0, 97, false)]).unwrap();
    // An export begins at bar 1: it has the second note only.
    s.notes(pad, vec![note(-1, 1), note(1, 1)]);
    let d = s.saved(&[]);
    let before = d.sound();
    d.land(&[pad], &[]);
    same_sound(&before, &d.sound());
    done(d.x);
    // Some of the regions.
    let mut s = Song::new();
    let pad = s.pad;
    let ids = [3, 7, 12].map(|beat| s.region(pad, beat, 2));
    let d = s.saved(&[]);
    let before = d.sound();
    let (said, new) = d.land(&[], &ids[1..]);
    same_sound(&before, &d.sound());
    assert_eq!(
        said,
        ["Bounced 2 regions of Pad to “Pad (bounced)”. They are muted. Undo brings them back."]
    );
    let doc = d.doc();
    let take = doc.lane(d.x.seq, new[0]).unwrap().active().unwrap();
    let region = take.events.values().next().unwrap();
    assert!(region.tick < Tick(7 * Q), "it begins earlier");
    assert!(!doc.lane(d.x.seq, pad).unwrap().mute);
    assert_eq!(
        ids.map(|id| doc.event(id).unwrap().0.mute),
        [false, true, true]
    );
    let (said, _) = d.land(&[], &ids[..1]);
    assert_eq!(
        said,
        ["Bounced 1 region of Pad to “Pad (bounced 2)”. It is muted. Undo brings it back."]
    );
    same_sound(&before, &d.sound());
    done(d.x);
}

/// Nothing was added, and `why`.
#[track_caller]
fn nothing_added(d: &Disk, row: &JobRow, why: &str, lanes: &[(String, bool)], files: &[String]) {
    assert_eq!(row.state, JobStateRow::Failed, "{row:?}");
    assert_eq!(row.message.as_deref(), Some(why));
    assert_eq!(d.x.s.bounce_in_place_report(row.id), None);
    assert_eq!(d.lanes(), lanes);
    assert_eq!(d.on_disk(), files);
}

#[test]
fn an_edit_of_the_source_meanwhile_adds_nothing() {
    let _g = serial();
    let (d, pad, _) = two();
    let (note, _) = first_note(&d.doc(), d.x.seq, pad);
    let (lanes, files) = (d.lanes(), d.on_disk());
    let row = meanwhile(&d, pad, |s| pitch(s, note, 61));
    nothing_added(&d, &row, CHANGED, &lanes, &files);
    assert_eq!(first_note(&d.doc(), d.x.seq, pad), (note, 61));
    // Nor when the source is gone.
    let remove = LaneEdit::Remove {
        seq: d.x.seq.0,
        lane: pad.0,
    };
    let row = meanwhile(&d, pad, |s| {
        s.edit(EditCommand::Lane { edit: remove }, None).unwrap();
    });
    nothing_added(&d, &row, CHANGED, &lanes[1..], &files);
    done(d.x);
}

#[test]
fn a_region_deleted_meanwhile_adds_nothing() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let ids = [3, 7].map(|beat| s.region(pad, beat, 2));
    let d = s.saved(&[]);
    let (lanes, files) = (d.lanes(), d.on_disk());
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.ask(&[], &ids, false).unwrap();
    let events = vec![ids[0].0];
    event(&d.x.s, EventEdit::Delete { events });
    d.x.s.debug_hold_jobs(false).unwrap();
    nothing_added(&d, &d.wait(job), CHANGED, &lanes, &files);
    assert!(!d.doc().event(ids[1]).unwrap().0.mute);
    done(d.x);
}

#[test]
fn undo_meanwhile_adds_nothing() {
    let _g = serial();
    let (d, pad, _) = two();
    let (note, was) = first_note(&d.doc(), d.x.seq, pad);
    let (lanes, files) = (d.lanes(), d.on_disk());
    pitch(&d.x.s, note, 61);
    let row = meanwhile(&d, pad, |s| {
        s.undo().unwrap();
    });
    nothing_added(&d, &row, CHANGED, &lanes, &files);
    assert_eq!(first_note(&d.doc(), d.x.seq, pad), (note, was));
    // It can still be redone.
    d.x.s.redo().unwrap();
    assert_eq!(first_note(&d.doc(), d.x.seq, pad), (note, 61));
    done(d.x);
}

#[test]
fn a_knob_moved_in_the_plug_ins_window_adds_nothing() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let d = s.saved(&[]);
    let (lanes, files) = (d.lanes(), d.on_disk());
    let row = meanwhile(&d, pad, |s| s.debug_owe_gesture(gain.0, GAIN, 0.5));
    nothing_added(&d, &row, CHANGED, &lanes, &files);
    d.x.s.idle().unwrap();
    let doc = d.doc();
    let slot = doc.plugin_slot(gain).unwrap();
    assert_eq!(slot.params.get(&ParamId(GAIN)), Some(&0.5));
    done(d.x);
}

#[test]
fn an_edit_elsewhere_meanwhile_is_kept() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let bass =
        s.b.plugin_dest("Bass", plugin("vizdaw.test.synth4", "Test Synth 4-Out"));
    let bass = s.b.lane(seq, "Bass", Some(bass.unwrap().0)).unwrap();
    // The song ends long after the pad's tail, before the edit and after.
    s.notes(bass, vec![note(64, 1)]);
    let d = s.saved(&[]);
    let row = meanwhile(&d, pad, |s| {
        let mut row = EventRow::blank(0, 4 * Q, EventKindRow::Note);
        (row.pitch, row.velocity, row.duration) = (48, 0x8000, Q);
        let (seq, lane, events) = (seq.0, bass.0, vec![row]);
        event(s, EventEdit::Insert { seq, lane, events });
        s.set_gain(strip.0, -3.0).unwrap();
    });
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    let doc = d.doc();
    assert_eq!(first_note(&doc, seq, bass).1, 48);
    let (_, new) = d.report(row.id);
    assert_eq!(strip_of(&doc, new[0]).gain_db, -3.0);
    assert_eq!(strip_of(&doc, pad).gain_db, -3.0);
    // The bounce is the newest step, by itself.
    d.x.s.undo().unwrap();
    assert_eq!(first_note(&d.doc(), seq, bass).1, 48);
    assert_eq!(strip_of(&d.doc(), pad).gain_db, -3.0);
    assert_eq!(d.lanes().len(), 2);
    done(d.x);
}

#[test]
fn it_waits_for_an_open_edit() {
    let _g = serial();
    let (d, pad, _) = two();
    let strip = d.x.s.mixer().unwrap().strips[0].id;
    let job = d.start(&[pad]).unwrap();
    d.x.s.begin_edit("Fader".into()).unwrap();
    d.x.until("the file", || d.x.s.debug_jobs_settled());
    d.x.s.set_gain(strip, -3.0).unwrap();
    d.x.s.idle().unwrap();
    assert_eq!(d.x.s.job(job).unwrap().state, JobStateRow::Running);
    assert_eq!(d.x.s.bounce_in_place_report(job), None);
    assert_eq!(d.lanes().len(), 2);
    d.x.s.end_edit().unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Done);
    assert_eq!(d.lanes().len(), 3);
    assert_eq!(d.undo_label().as_deref(), Some("Bounce in Place"));
    d.x.s.undo().unwrap();
    assert_eq!(d.undo_label().as_deref(), Some("Fader"));
    done(d.x);
}

#[test]
fn a_silent_track_adds_nothing_and_is_not_muted() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let ids = [3, 7].map(|beat| s.region(pad, beat, 2));
    s.gain(strip, 0.0);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let before = (d.lanes(), d.on_disk(), d.undo_label());
    let row = d.wait(d.start(&[pad]).unwrap());
    let why = "Pad made no sound, so nothing was added.";
    nothing_added(&d, &row, why, &before.0, &before.1);
    let row = d.wait(d.ask(&[], &ids, false).unwrap());
    let why = "The chosen regions of Pad made no sound, so nothing was added.";
    nothing_added(&d, &row, why, &before.0, &before.1);
    assert_eq!(d.undo_label(), before.2);
    // Beside one that sounds.
    let (said, _) = d.land(&[pad, vox], &[]);
    assert_eq!(
        said,
        [
            "Bounced Vox to “Vox (bounced)”. Vox is muted. Undo brings it back.",
            "Pad made no sound, so nothing was added for it."
        ]
    );
    let lanes = [("Pad", false), ("Vox", true), ("Vox (bounced)", false)];
    assert_eq!(d.lanes(), lanes.map(|(n, m)| (n.to_string(), m)));
    done(d.x);
}

#[test]
fn a_silent_output_gets_no_track() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad, dest) = (s.seq, s.pad, s.synth);
    for index in 1..4 {
        let name = format!("Synth {}", index + 1);
        s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
            dest,
            index,
            name,
        }));
    }
    let on = |channel| EventSpec {
        group_channel: Some((0, channel)),
        ..note(1, 1)
    };
    s.notes(pad, vec![on(0), on(2)]);
    let d = s.saved(&[]);
    let before = d.sound();
    let (said, new) = d.land(&[pad], &[]);
    let lanes = [
        ("Pad", true),
        ("Synth (bounced)", false),
        ("Synth 3 (bounced)", false),
    ];
    assert_eq!(d.lanes(), lanes.map(|(n, m)| (n.to_string(), m)));
    assert_eq!(new.len(), 2);
    assert_eq!(
        said,
        ["Bounced Pad to “Synth (bounced)” and “Synth 3 (bounced)”. \
          Pad is muted. Undo brings it back."]
    );
    assert_eq!(d.doc().sequence(seq).unwrap().lanes.len(), 3);
    same_sound(&before, &d.sound());
    done(d.x);
}

#[test]
fn the_new_channel_has_no_eq() {
    let _g = serial();
    vizdaw_ffi::set_new_channel_eq(true);
    let (d, pad, _) = two();
    let seq = d.x.seq;
    let (_, new) = d.land(&[pad], &[]);
    let doc = d.doc();
    assert!(strip_of(&doc, new[0]).eq.is_none());
    d.x.s
        .new_track(seq.0, vizdaw_ffi::TrackKindRow::Audio, None)
        .unwrap();
    let after = d.doc();
    let old: Vec<LaneId> = doc
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .map(|l| l.id)
        .collect();
    let mut lanes = after.sequence(seq).unwrap().lanes.iter();
    let next = lanes.find(|l| !old.contains(&l.id)).unwrap().id;
    assert!(strip_of(&after, next).eq.is_some());
    done(d.x);
}

/// Also what the command has to say, and what was already muted.
#[test]
fn what_else_the_user_is_told() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let a = s.region(pad, 1, 1);
    s.gain(strip, 2.0);
    s.b.insert(strip, plugin("vizdaw.test.echo", "Test Echo"))
        .unwrap();
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let path = s.b.doc().lane(seq, vox).unwrap().audio_out.unwrap();
    let path = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
    s.key(path, strip, plugin("vizdaw.test.ducker", "Test Ducker"));
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    tail_limit(1_000);
    let (said, _) = d.land(&[], &[a]);
    assert_eq!(
        said,
        [
            "Bounced 1 region of Pad to “Pad (bounced)”. It is muted. Undo brings it back.",
            "Audio 1: Test Ducker still listens to Synth. Check its sidechain.",
            "The tail was cut at the limit in Settings.",
        ]
    );
    d.x.s.undo().unwrap();
    d.x.s.set_lane_mute(seq.0, vox.0, true).unwrap();
    let (said, _) = d.land(&[vox], &[]);
    assert_eq!(
        said,
        [
            "Bounced Vox to “Vox (bounced)”. Vox is muted. Undo brings it back.",
            "Vox was muted already, so “Vox (bounced)” is muted too.",
        ]
    );
    assert_eq!(d.lanes()[2], ("Vox (bounced)".into(), true));
    done(d.x);
}

/// The copy has the file, and sounds the same.
#[test]
fn save_as_takes_the_file_along() {
    let _g = serial();
    // Not at the song's first frame, where a new region's edge ramps.
    let mut s = Song::new();
    let pad = s.pad;
    s.notes(pad, vec![note(1, 1)]);
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 1);
    let d = s.saved(&[("vox", &[0.5; 48_000])]);
    let before = d.sound();
    d.land(&[pad, vox], &[]);
    let pkg = d.dir.path().join("Q.vizdaw");
    d.x.s.save_as(pkg.display().to_string()).unwrap();
    let Disk { x, dir, pkg: old } = d;
    let seq = x.seq;
    done(x);
    std::fs::rename(old, dir.path().join("away")).unwrap();
    let s = Session::open(pkg.display().to_string()).unwrap();
    let x = Open { s, seq };
    x.loaded();
    let media = x.s.media().unwrap();
    assert_eq!(media.len(), 3);
    assert!(media.iter().all(|m| m.offline.is_none()), "{media:?}");
    let d = Disk { x, pkg, dir };
    same_sound(&before, &d.sound());
    done(d.x);
}

/// In a song of any depth: the file keeps its own.
#[test]
fn the_media_pool_calls_it_bounced() {
    let _g = serial();
    for depth in [BitDepth::Int16, BitDepth::Int24, BitDepth::Float32] {
        let mut s = Song::new();
        let pad = s.pad;
        s.notes(pad, vec![note(1, 1)]);
        let format = AudioFormat {
            sample_rate: RATE,
            depth,
        };
        if s.b.doc().settings().format != format {
            let swaps = Vec::new();
            s.run(Command::Settings(SettingsCmd::SetFormat { format, swaps }));
        }
        let d = s.saved(&[]);
        let before = d.sound();
        let row = d.wait(d.start(&[pad]).unwrap());
        let media = d.x.s.media().unwrap();
        let [m] = media.as_slice() else {
            panic!("{media:?}");
        };
        assert_eq!(row.created, [m.id]);
        assert_eq!(m.origin, vizdaw_ffi::MediaOriginRow::Bounced);
        assert_eq!((m.name.as_str(), m.uses), ("Pad (bounced)", 1));
        assert_eq!(m.offline, None, "{depth:?}");
        same_sound(&before, &d.sound());
        done(d.x);
    }
}

/// Some plug-ins say that their settings changed whenever automation moves
/// them. With their window open that cannot be told from a change made there.
#[test]
fn a_plug_in_that_reports_automation() {
    let _g = serial();
    let switch = u64::from(test_plugins::PARAM_REPORTS_GAIN);
    type Before = fn(&Disk, u64);
    let cases: [(&str, Before, bool); 3] = [
        ("closed", |_, _| {}, true),
        (
            "open",
            |d, gain| d.x.s.set_window_open(gain, true).unwrap(),
            false,
        ),
        (
            "open for a while",
            |d, gain| {
                d.x.s.set_window_open(gain, true).unwrap();
                d.x.s.set_window_open(gain, false).unwrap();
            },
            false,
        ),
    ];
    for (what, window, lands) in cases {
        let (d, pad, gain) = ridden();
        d.x.s.set_param(gain.0, switch, 1.0).unwrap();
        d.x.s.idle().unwrap();
        d.x.s.save().unwrap();
        assert!(!d.x.s.snapshot().unwrap().dirty);
        let row = meanwhile(&d, pad, |s| {
            window(&d, gain.0);
            s.play(d.x.seq.0).unwrap();
            d.x.until("the reports", || {
                s.transport().unwrap().tick > 3 * Q / 2 && s.snapshot().unwrap().dirty
            });
            s.stop().unwrap();
        });
        if lands {
            assert_eq!(row.state, JobStateRow::Done, "{what}: {row:?}");
        } else {
            assert_eq!(row.message.as_deref(), Some(CHANGED), "{what}");
        }
        done(d.x);
    }
}

// Locked and hidden tracks, and an import that is at work.

fn flag(d: &Disk, edit: LaneEdit) {
    d.x.s.edit(EditCommand::Lane { edit }, None).unwrap();
}

fn lock(d: &Disk, lane: LaneId) {
    let (seq, lanes) = (d.x.seq.0, vec![lane.0]);
    let locked = true;
    flag(d, LaneEdit::SetLocked { seq, lanes, locked });
}

fn hide(d: &Disk, lane: LaneId) {
    let (seq, lanes) = (d.x.seq.0, vec![lane.0]);
    let hidden = true;
    flag(d, LaneEdit::SetHidden { seq, lanes, hidden });
}

#[test]
fn regions_of_a_locked_track_start_nothing() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let region = s.region(pad, 3, 2);
    let d = s.saved(&[]);
    lock(&d, pad);
    let Err(VizError::Model { message }) = d.ask(&[], &[region], true) else {
        panic!("it started");
    };
    assert_eq!(message, "Pad is locked. Nothing was changed.");
    done(d.x);
}

/// A whole track lands, as a mute is free. Regions add nothing, and their
/// file goes.
#[test]
fn a_track_locked_during_the_render() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let region = s.region(pad, 3, 2);
    let d = s.saved(&[]);
    let (lanes, files) = (d.lanes(), d.on_disk());
    d.x.s.debug_hold_jobs(true).unwrap();
    let job = d.ask(&[], &[region], false).unwrap();
    lock(&d, pad);
    d.x.s.debug_hold_jobs(false).unwrap();
    let why = "Pad is locked. Nothing was changed.";
    nothing_added(&d, &d.wait(job), why, &lanes, &files);
    assert!(!d.doc().event(region).unwrap().0.mute);
    d.x.s.undo().unwrap();
    let before = d.doc();
    let row = meanwhile(&d, pad, |_| lock(&d, pad));
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    let doc = d.doc();
    let (_, new) = d.report(row.id);
    let [old, new] = [pad, new[0]].map(|l| doc.lane(d.x.seq, l).unwrap());
    assert!(old.mute && old.locked && !new.mute && !new.locked);
    assert_eq!(old.takes, before.lane(d.x.seq, pad).unwrap().takes);
    done(d.x);
}

/// Hiding a track changes nothing that is heard: not a source's, nor a key's.
#[test]
fn a_hidden_key_is_still_heard() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let instrument = plugin("vizdaw.test.synth4", "Test Synth 4-Out");
    let (dest, _) = s.b.plugin_dest("Kick", instrument).unwrap();
    let key = s.b.lane(seq, "Kick", Some(dest)).unwrap();
    s.notes(key, vec![note(0, 1)]);
    let kick = s.b.strip_of(StripKind::Instrument(dest)).unwrap();
    s.key(strip, kick, plugin("vizdaw.test.ducker", "Test Ducker"));
    let d = s.saved(&[]);
    let file = || d.made(d.start(&[pad]).unwrap()).remove(0).left;
    let shown = file();
    d.x.s.undo().unwrap();
    hide(&d, key);
    hide(&d, pad);
    assert!(file() == shown, "the same duck");
    d.x.s.undo().unwrap();
    let (mute, solo, arm) = (Some(true), None, None);
    let (seq, lane) = (seq.0, key.0);
    flag(
        &d,
        LaneEdit::SetFlags {
            seq,
            lane,
            mute,
            solo,
            arm,
        },
    );
    assert!(file() != shown, "the key is what ducks it");
    done(d.x);
}

/// The new track shows, also when its source hides while it is made.
#[test]
fn a_track_hidden_during_the_render() {
    let _g = serial();
    let (d, pad, _) = two();
    let row = meanwhile(&d, pad, |_| hide(&d, pad));
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    let (_, new) = d.report(row.id);
    let hidden = |l| d.doc().lane(d.x.seq, l).unwrap().hidden;
    assert!(hidden(pad) && !hidden(new[0]));
    done(d.x);
}

/// An audio import may put its region on the source.
#[test]
fn an_audio_import_is_waited_for() {
    let _g = serial();
    let (d, pad, vox) = two();
    let s = &d.x.s;
    s.debug_hold_jobs(true).unwrap();
    let target = ImportTargetRow {
        seq: d.x.seq.0,
        lane: Some(vox.0),
        tick: 8 * Q,
    };
    let from = d.pkg.join("Media/vox.caf").display().to_string();
    let import = s.import_audio(vec![from], Some(target)).unwrap();
    let why = "Wait for the import to finish.";
    refusal(d.x.tracks(&[vox]), why);
    for lane in [vox, pad] {
        let Err(VizError::Busy { message }) = d.start(&[lane]) else {
            panic!("it started");
        };
        assert_eq!(message, why);
    }
    s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.wait(import).state, JobStateRow::Done);
    assert_eq!(d.made(d.start(&[vox]).unwrap()).len(), 1);
    done(d.x);
}

#[test]
fn automation_of_a_sequence_that_uses_the_song_is_said() {
    let _g = serial();
    let s = Song::played().used_with_a_fader();
    let pad = s.pad;
    let d = s.saved(&[]);
    let (said, _) = d.land(&[pad], &[]);
    let bounced = "Bounced Pad to “Pad (bounced)”. Pad is muted. Undo brings it back.";
    assert_eq!(said, [bounced, OWN_FADER]);
    done(d.x);
}

/// A pattern region `beats` long at `beat`: 3 steps of a sixteenth against
/// 4, swung, a roll among them, and a row muted.
fn pattern(
    s: &mut Song,
    beat: i64,
    beats: i64,
    loops: LoopCount,
    other: Option<DestId>,
) -> EventId {
    let step = |velocity, repeats| Step { velocity, repeats };
    let row = |id, note, steps| StepRow {
        id: StepRowId(id),
        name: format!("Row {id}"),
        note,
        dest: None,
        mute: false,
        size: StepSize::Sixteenth,
        hit_len: 60,
        steps,
    };
    let mut muted = row(3, 72, vec![step(60_000, 1)]);
    muted.mute = true;
    let mut second = row(
        2,
        67,
        vec![step(30_000, 3), step(0, 1), step(0, 1), step(50_000, 1)],
    );
    second.dest = other;
    let steps = StepPattern {
        phase: Tick(0),
        swing: 62,
        rows: vec![
            row(1, 60, vec![step(40_000, 1), step(0, 1), step(0, 1)]),
            second,
            muted,
        ],
    };
    let body = EventBody::MidiRegion {
        length: Tick(beats * Q),
        name: Some("Beat".into()),
        loop_count: loops,
        fill_cap: None,
        pattern: Some(Arc::new(steps)),
    };
    let (seq, pad) = (s.seq, s.pad);
    s.b.event(seq, pad, beat * Q, body).unwrap()
}

/// A track of patterns, looped and muted ones too, sounds the same, and so
/// do chosen ones of them.
#[test]
fn patterns_sound_the_same() {
    let _g = serial();
    let song = || {
        let mut s = Song::new();
        let once = pattern(&mut s, 1, 3, LoopCount::Count(1), None);
        let twice = pattern(&mut s, 4, 2, LoopCount::Count(2), None);
        let muted = pattern(&mut s, 9, 3, LoopCount::Count(1), None);
        s.mute(muted);
        let fills = pattern(&mut s, 12, 2, LoopCount::Fill, None);
        let pad = s.pad;
        let region = s.region(pad, 17, 2);
        (s, [once, twice, muted, fills, region])
    };
    let (s, ids) = song();
    let pad = s.pad;
    let d = s.saved(&[]);
    let before = d.sound();
    let (_, new) = d.land(&[pad], &[]);
    assert_eq!(new.len(), 1);
    assert!(d.doc().lane(d.x.seq, pad).unwrap().mute);
    same_sound(&before, &d.sound());
    // The patterns are as they were.
    let doc = d.doc();
    let mutes = ids.map(|id| doc.event(id).unwrap().0.mute);
    assert_eq!(mutes, [false, false, true, false, false]);
    done(d.x);

    let (s, ids) = song();
    let pad = s.pad;
    let d = s.saved(&[]);
    let before = d.sound();
    for (chosen, now) in [
        (vec![ids[1]], [false, true, true, false, false]),
        (vec![ids[0], ids[3]], [true, true, true, true, false]),
    ] {
        let (_, new) = d.land(&[], &chosen);
        assert_eq!(new.len(), 1, "{chosen:?}");
        let doc = d.doc();
        assert!(!doc.lane(d.x.seq, pad).unwrap().mute);
        assert_eq!(ids.map(|id| doc.event(id).unwrap().0.mute), now);
        same_sound(&before, &d.sound());
    }
    // A muted one is heard when it is what is bounced.
    let job = d.ask(&[], &[ids[2]], false);
    assert!(job.is_err(), "a muted region plays nothing: {job:?}");
    done(d.x);
}

/// Trimmed regions, one of notes and one a pattern, bounced by track and by
/// region: the sound is the same, what the trims hide is not in it, and a
/// locked track beside them stays as it is.
#[test]
fn trimmed_regions_sound_the_same() {
    let _g = serial();
    for by_region in [false, true] {
        let mut s = Song::new();
        let (seq, pad) = (s.seq, s.pad);
        let beat = pattern(&mut s, 6, 5, LoopCount::Count(1), None);
        // Of its own, as the same key on one instrument is one voice.
        let instrument = in_place::plugin("vizdaw.test.synth4", "Test Synth 4-Out");
        let (other, _) = s.b.plugin_dest("Other", instrument).unwrap();
        let free = s.b.lane(seq, "Free", Some(other)).unwrap();
        let trim = |region, start: i64, length: i64| {
            Command::Region(RegionCmd::Trim {
                region,
                start: Tick(start * Q),
                length: Tick(length * Q),
            })
        };
        // Alike on the locked track: the end cuts a note and hides one.
        let [region, _] = [pad, free].map(|lane| {
            let id = s.region(lane, 1, 4);
            s.notes(lane, vec![note(2, 3), note(4, 1)]);
            s.run(trim(id, 1, 2));
            id
        });
        s.run(trim(beat, 7, 2));
        s.run(Command::Lane(LaneCmd::SetLocked {
            seq,
            lanes: vec![free],
            locked: true,
        }));
        let d = s.saved(&[]);
        let was = d.doc();
        let before = d.sound();
        let (lanes, regions) = if by_region {
            (vec![], vec![region, beat])
        } else {
            (vec![pad], vec![])
        };
        d.land(&lanes, &regions);
        same_sound(&before, &d.sound());
        let now = d.doc();
        assert_eq!(now.lane(seq, free).unwrap(), was.lane(seq, free).unwrap());
        let stored = |doc: &Document| doc.lane(seq, pad).unwrap().active().unwrap().events.len();
        assert_eq!(stored(&now), stored(&was), "what is hidden is still there");
        done(d.x);
    }
}

/// Rows on an instrument of their own are on a track of their own.
#[test]
fn a_patterns_rows_on_two_instruments() {
    let _g = serial();
    let mut s = Song::new();
    let instrument = in_place::plugin("vizdaw.test.synth4", "Test Synth 4-Out");
    let (other, _) = s.b.plugin_dest("Other", instrument).unwrap();
    let one = pattern(&mut s, 1, 4, LoopCount::Count(2), Some(other));
    let pad = s.pad;
    for (lanes, regions) in [(vec![pad], vec![]), (vec![], vec![one])] {
        let copy = Song {
            b: core_engine::fixtures::Builder::from_doc(s.b.doc().clone()),
            ..s
        };
        let d = copy.saved(&[]);
        let before = d.sound();
        let (_, new) = d.land(&lanes, &regions);
        assert_eq!(new.len(), 2);
        same_sound(&before, &d.sound());
        done(d.x);
    }
}

/// Steps changed during the render, or a pattern made into notes, make the
/// bounce stale.
#[test]
fn a_pattern_changed_meanwhile_adds_nothing() {
    let _g = serial();
    let mut s = Song::new();
    let beat = pattern(&mut s, 0, 4, LoopCount::Count(1), None);
    let pad = s.pad;
    let d = s.saved(&[]);
    let job = d.ask(&[], &[beat], false).unwrap();
    d.x.s
        .edit(
            EditCommand::Pattern {
                edit: PatternEdit::SetSwing {
                    region: beat.0,
                    swing: 70,
                },
            },
            None,
        )
        .unwrap();
    let row = d.wait(job);
    assert_ne!(row.state, JobStateRow::Done, "{row:?}");
    assert_eq!(d.lanes(), [("Pad".to_string(), false)]);
    assert!(!d.doc().event(beat).unwrap().0.mute);
    lock(&d, pad);
    let refused = d.ask(&[], &[beat], false);
    assert!(
        matches!(&refused, Err(e) if e.to_string().contains("Pad is locked. Nothing was changed.")),
        "{refused:?}"
    );
    done(d.x);
}

/// A chosen pattern whose hits go through an arpeggiator sounds the same.
#[test]
fn a_chosen_pattern_under_an_arpeggiator() {
    let _g = serial();
    for loops in [LoopCount::Count(1), LoopCount::Count(2)] {
        let mut s = Song::new();
        let pad = s.pad;
        let one = pattern(&mut s, 1, 3, loops, None);
        pattern(&mut s, 8, 3, LoopCount::Count(1), None);
        s.effect(pad, false);
        let d = s.saved(&[]);
        let before = d.sound();
        let (_, new) = d.land(&[], &[one]);
        assert_eq!(new.len(), 1);
        assert!(d.doc().event(one).unwrap().0.mute);
        same_sound(&before, &d.sound());
        done(d.x);
    }
}
