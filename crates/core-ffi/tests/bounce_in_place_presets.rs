//! Bounce in Place and the user's own presets: a preset that is loaded or
//! saved while a track is being bounced, and the sound of a preset in the
//! file.
//!
//! One test at a time: the engine host is process-wide.

mod common;
#[path = "common/in_place.rs"]
mod in_place;

use core_engine::fixtures::Q;
use core_host::builtin::builtin_ref;
use core_model::automation::AutomationTarget;
use core_model::event::{EventBody, LoopCount};
use core_model::ids::{LaneId, PluginInstanceId, StepRowId};
use core_model::mixer::{ParamId, PluginFormat, PluginRef};
use core_model::pattern::{Step, StepPattern, StepRow, StepSize};
use core_model::time::Tick;
use in_place::*;
use std::sync::{Arc, MutexGuard};
use test_plugins::{Vst3Edit, Vst3Mode, Vst3Probe};
use vizdaw_ffi::automation::{AutomationModeRow, GesturePhaseRow};
use vizdaw_ffi::pattern::PatternEdit;
use vizdaw_ffi::recovery::set_support_dir;
use vizdaw_ffi::{
    AutomationTargetRow, EditCommand, JobRow, JobStateRow, PresetFrom, PresetWork, Session,
    VizError,
};

const CHANGED: &str = "Pad changed while it was being bounced, so nothing was added.";

/// The support folder of one test, which the presets are in.
struct World {
    _support: tempfile::TempDir,
    _one: MutexGuard<'static, ()>,
}

fn world() -> World {
    let one = serial();
    vizdaw_ffi::catalog::add_test_vst3_bundle(&test_plugins::vst3_bundle()).unwrap();
    probe().set_mode(Vst3Mode::Normal);
    probe().hold_editor(false);
    let support = tempfile::tempdir().unwrap();
    set_support_dir(support.path().to_string_lossy().into_owned()).unwrap();
    World {
        _support: support,
        _one: one,
    }
}

fn probe() -> Vst3Probe {
    Vst3Probe::open(&test_plugins::vst3_bundle())
}

fn vst3() -> PluginRef {
    PluginRef {
        format: PluginFormat::Vst3,
        ..plugin(test_plugins::VST3_GAIN_ID, "Test Gain")
    }
}

fn finish(s: &Session, work: Result<PresetWork, VizError>) {
    s.preset_finish(work.unwrap().run()).unwrap();
}

fn save(s: &Session, slot: PluginInstanceId, name: &str) {
    finish(s, s.preset_save(slot.0, name.into(), None));
}

fn ask(s: &Session, slot: PluginInstanceId, name: &str) -> PresetWork {
    s.preset_load(slot.0, name.into(), Some(PresetFrom::Yours), None)
        .unwrap()
}

fn load(s: &Session, slot: PluginInstanceId, name: &str) {
    finish(s, Ok(ask(s, slot, name)));
}

/// "Pad" through a gain whose knob the song moves: full up, then three
/// quarters in beats 2 to 4 and a quarter from beat 6 on. So the plug-in gives other bytes in each
/// part.
fn ridden() -> (Disk, LaneId, PluginInstanceId) {
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let auto = s.b.lane(seq, "Auto", None).unwrap();
    let target = AutomationTarget::PluginParam(gain, ParamId(GAIN));
    for (beat, value) in [(0, 1.0), (1, 0.75), (4, 0.75), (5, 0.25), (8, 0.25)] {
        s.b.event(seq, auto, beat * Q, EventBody::automation(target, value))
            .unwrap();
    }
    (s.saved(&[]), pad, gain)
}

/// "Pad" through `p`.
fn through(p: PluginRef) -> (Disk, LaneId, PluginInstanceId) {
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    let slot = s.b.insert(strip, p).unwrap();
    (s.saved(&[]), pad, slot)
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

/// Plays the song from its start until `eighths` of it are heard.
fn play_to(d: &Disk, eighths: i64) {
    let s = &d.x.s;
    s.locate(0).unwrap();
    d.x.until("the start", || s.transport().unwrap().tick == 0);
    s.play(d.x.seq.0).unwrap();
    d.x.until("the song", || s.transport().unwrap().tick > Q * eighths / 2);
}

/// Saving a preset puts the plug-in's sound in the song, as Save does, in
/// bytes that may be others. Nobody changed the sound: the bounce lands.
#[test]
fn a_preset_saved_during_a_render_lands() {
    let _w = world();
    let (d, pad, gain) = ridden();
    let state = || d.x.s.debug_slot_state(gain.0).unwrap();
    let before = state();
    let row = meanwhile(&d, pad, |s| {
        play_to(&d, 3);
        save(s, gain, "Half");
        s.stop().unwrap();
    });
    assert_ne!(state(), before, "new bytes");
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// A load of what the plug-in plays already changes nothing and is no step,
/// but it puts the plug-in's sound in the song too.
#[test]
fn a_load_of_what_plays_during_a_render_lands() {
    let _w = world();
    let (d, pad, gain) = ridden();
    let s = &d.x.s;
    play_to(&d, 3);
    save(s, gain, "Half");
    s.stop().unwrap();
    play_to(&d, 11);
    let state = || s.debug_slot_state(gain.0).unwrap();
    let mut before = None;
    let row = meanwhile(&d, pad, |s| {
        before = Some(state());
        s.stop().unwrap();
        play_to(&d, 3);
        load(s, gain, "Half");
        assert_eq!(s.snapshot().unwrap().undo_label, None, "no step");
        s.stop().unwrap();
    });
    assert_ne!(Some(state()), before, "new bytes");
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// A patch picked in the plug-in's window while the bounce renders, which the
/// plug-in only reports. Loading the preset that is this patch, or saving
/// one, puts it in the song without a step. It is another sound all the same.
#[test]
fn a_patch_that_a_preset_puts_in_the_song_makes_it_stale() {
    for loads in [true, false] {
        let _w = world();
        let (d, pad, slot) = through(vst3());
        let s = &d.x.s;
        let pick = |memo| {
            probe().pick_memo(memo);
            probe().edit(Vst3Edit::Dirty(true));
            for _ in 0..3 {
                s.idle().unwrap();
            }
        };
        pick(77);
        save(s, slot, "Bass");
        pick(5);
        s.save().unwrap();
        let (lanes, files) = (d.lanes_now(), d.on_disk());
        probe().hold_editor(true);
        let row = meanwhile(&d, pad, |s| {
            // The copy that renders is made, and asked what it has.
            for _ in 0..3 {
                s.idle().unwrap();
            }
            pick(77);
            if loads {
                load(s, slot, "Bass");
            } else {
                save(s, slot, "Again");
            }
            assert_eq!(s.snapshot().unwrap().undo_label, None, "no step");
            probe().hold_editor(false);
        });
        assert_eq!(row.state, JobStateRow::Failed, "{loads}: {row:?}");
        assert_eq!(row.message.as_deref(), Some(CHANGED), "{loads}");
        assert_eq!((d.lanes_now(), d.on_disk()), (lanes, files), "{loads}");
        done(d.x);
    }
}

/// Another sound from a preset, while it renders and when its file is ready
/// but not in the song yet.
#[test]
fn a_load_during_a_bounce_makes_it_stale() {
    let _w = world();
    for ready in [false, true] {
        let mut s = Song::played();
        let (seq, pad, strip) = (s.seq, s.pad, s.strip);
        let gain = s.gain(strip, 1.0);
        let d = s.saved(&[]);
        let s = &d.x.s;
        let name = if ready { "Ready" } else { "Renders" };
        save(s, gain, name);
        s.debug_set_slot_param(gain.0, GAIN, 0.5).unwrap();
        s.save().unwrap();
        let (lanes, files) = (d.lanes_now(), d.on_disk());
        let row = if ready {
            // Its own fader, held while the song plays, keeps it from landing.
            s.set_automation_mode(vec![strip.0], AutomationModeRow::Touch)
                .unwrap();
            s.play(seq.0).unwrap();
            let fader = AutomationTargetRow::StripFader { strip: strip.0 };
            s.gesture(fader, GesturePhaseRow::Touch { value: Some(0.2) })
                .unwrap();
            let job = d.start(&[pad]).unwrap();
            d.x.until("the file", || s.debug_jobs_settled());
            s.idle().unwrap();
            assert_eq!(s.job(job).unwrap().state, JobStateRow::Running);
            load(s, gain, name);
            s.gesture(fader, GesturePhaseRow::Release).unwrap();
            s.stop().unwrap();
            d.wait(job)
        } else {
            meanwhile(&d, pad, |s| load(s, gain, name))
        };
        assert_eq!(row.state, JobStateRow::Failed, "{ready}: {row:?}");
        assert_eq!(row.message.as_deref(), Some(CHANGED), "{ready}");
        // The ride is the song's own track.
        let mut now = d.lanes_now();
        now.retain(|(name, _)| name != "Synth Fader");
        assert_eq!((now, d.on_disk()), (lanes, files), "{ready}");
        // The load stays.
        let now = s.debug_plugin_param(gain.0, GAIN).unwrap();
        assert!((now - 1.0).abs() < 1e-3, "{ready}: {now}");
        done(d.x);
    }
}

/// A load that is taken back leaves the sound that was bounced, though the
/// bytes the load put in the song for it are others.
#[test]
fn a_load_taken_back_during_a_render_lands() {
    let _w = world();
    let (d, pad, gain) = ridden();
    let s = &d.x.s;
    play_to(&d, 3);
    save(s, gain, "Half");
    s.stop().unwrap();
    play_to(&d, 11);
    let state = || s.debug_slot_state(gain.0).unwrap();
    let mut before = None;
    let row = meanwhile(&d, pad, |s| {
        before = Some(state());
        s.stop().unwrap();
        play_to(&d, 0);
        load(s, gain, "Half");
        let label = s.snapshot().unwrap().undo_label;
        assert_eq!(label.as_deref(), Some("Load Preset"));
        s.undo().unwrap();
        s.stop().unwrap();
    });
    assert_ne!(Some(state()), before, "new bytes");
    assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    done(d.x);
}

/// The files were read when the bounce lands, but the plug-in has the preset
/// only afterwards: both are in the song, each with a step.
#[test]
fn a_bounce_that_lands_before_the_load_ends_stays() {
    let _w = world();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    let gain = s.gain(strip, 1.0);
    let d = s.saved(&[]);
    let s = &d.x.s;
    save(s, gain, "Whole");
    s.debug_set_slot_param(gain.0, GAIN, 0.5).unwrap();
    let tracks = d.lanes_now().len();
    let work = ask(s, gain, "Whole");
    let job = d.start(&[pad]).unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Done);
    finish(s, Ok(work));
    assert_eq!(d.lanes_now().len(), tracks + 1);
    s.undo().unwrap();
    assert_eq!(d.lanes_now().len(), tracks + 1, "the load goes first");
    s.undo().unwrap();
    assert_eq!(d.lanes_now().len(), tracks);
    done(d.x);
}

/// The render has a plug-in of its own, which gets the preset's settings: the
/// state, and the values that are beside it.
#[test]
fn the_file_has_the_presets_sound() {
    let _w = world();
    let builtin = builtin_ref("utility").expect("Utility");
    let units = [
        (plugin("vizdaw.test.gain", "Test Gain"), GAIN, 0.25, 1.5),
        (
            vst3(),
            u64::from(test_plugins::VST3_PARAM_GAIN),
            -24.0,
            -6.0,
        ),
        (builtin, 1, -20.0, -3.0),
    ];
    for (p, param, soft, loud) in units {
        let what = format!("{:?}", p.format);
        let (d, pad, slot) = through(p);
        let s = &d.x.s;
        let peak = || {
            let job = d.start(&[pad]).unwrap();
            let peak = d.made(job)[0].peak();
            s.undo().unwrap();
            peak
        };
        s.debug_set_slot_param(slot.0, param, soft).unwrap();
        let want = peak();
        save(s, slot, &format!("Soft {what}"));
        s.debug_set_slot_param(slot.0, param, loud).unwrap();
        let other = peak();
        assert!(other > want * 2.0, "{what}: {other}, {want}");
        load(s, slot, &format!("Soft {what}"));
        let got = peak();
        assert!((got / want - 1.0).abs() < 0.01, "{what}: {got}, {want}");
        done(d.x);
    }
}

impl Disk {
    /// The tracks, and whether each is muted.
    fn lanes_now(&self) -> Vec<(String, bool)> {
        let doc = core_model::file::from_json(&self.x.s.debug_document_json()).unwrap();
        let lanes = &doc.sequence(self.x.seq).unwrap().lanes;
        lanes.iter().map(|l| (l.name.clone(), l.mute)).collect()
    }
}

/// A pattern under the same rule: a preset saved or loaded for what plays is
/// no change, and a step changed beside it is.
#[test]
fn a_step_changed_beside_a_preset_makes_it_stale() {
    for (loads, step) in [(false, false), (false, true), (true, false), (true, true)] {
        let _w = world();
        let mut s = Song::played();
        let (seq, pad, strip) = (s.seq, s.pad, s.strip);
        let gain = s.gain(strip, 1.0);
        let row = StepRow {
            id: StepRowId(1),
            name: "Kick".into(),
            note: 60,
            dest: None,
            mute: false,
            size: StepSize::Sixteenth,
            hit_len: 50,
            steps: vec![
                Step {
                    velocity: 40_000,
                    repeats: 1,
                };
                2
            ],
        };
        let body = EventBody::MidiRegion {
            length: Tick(4 * Q),
            name: Some("Beat".into()),
            loop_count: LoopCount::Count(2),
            fill_cap: None,
            pattern: Some(Arc::new(StepPattern {
                phase: Tick(0),
                swing: 50,
                rows: vec![row],
            })),
        };
        let beat = s.b.event(seq, pad, 16 * Q, body).unwrap();
        let d = s.saved(&[]);
        save(&d.x.s, gain, "Whole");
        let tracks = d.lanes_now().len();
        let row = meanwhile(&d, pad, |s| {
            if loads {
                load(s, gain, "Whole");
            } else {
                save(s, gain, "Again");
            }
            if step {
                let edit = PatternEdit::SetSwing {
                    region: beat.0,
                    swing: 70,
                };
                s.edit(EditCommand::Pattern { edit }, None).unwrap();
            }
        });
        let what = format!("loads {loads}, step {step}: {row:?}");
        if step {
            assert_eq!(row.state, JobStateRow::Failed, "{what}");
            assert_eq!(row.message.as_deref(), Some(CHANGED), "{what}");
        } else {
            assert_eq!(row.state, JobStateRow::Done, "{what}");
        }
        let added = usize::from(!step);
        assert_eq!(d.lanes_now().len(), tracks + added, "{what}");
        done(d.x);
    }
}
