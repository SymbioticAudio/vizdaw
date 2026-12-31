//! Loading a sound into a running plug-in, with a way back: a refusal puts
//! every setting back, and a load is one undo step.

mod common;

use common::script::*;
use core_engine::engine::Engine;
use core_engine::offline::OfflineBackend;
use core_host::{OWN_CHANGE_LABEL, ParamEvent, PluginHost, Sound, SoundError};
use core_model::command::MixerCmd;
use core_model::history::History;
use core_model::ids::{PluginInstanceId, SeqId};
use core_model::mixer::ParamId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const PRESET: &str = "0=0.9;1=4;soft=0.1;";
const LABEL: &str = "Load Preset";

fn sound(state: &str) -> Sound {
    Sound {
        state: Arc::from(state.as_bytes()),
        params: BTreeMap::new(),
    }
}

fn load(
    host: &mut PluginHost,
    hist: &mut History,
    id: PluginInstanceId,
    s: &Sound,
) -> Result<bool, SoundError> {
    host.load_sound(hist, id, s, &BTreeSet::new(), LABEL)
}

/// The scripted plug-in playing, with Gain 0.3 in the song's overlay and
/// `soft` 0.7, which the song never stored.
fn playing() -> (
    History,
    SeqId,
    PluginInstanceId,
    PluginHost,
    Arc<Script>,
    Engine,
    OfflineBackend,
) {
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    set_gain(&mut hist, id, 0.3);
    host.sync(hist.doc());
    engine.load(hist.doc(), song).unwrap();
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(script.held(GAIN), 0.3);
    *script.soft.lock().unwrap() = Some(0.7);
    (hist, song, id, host, script, engine, be)
}

fn set_gain(hist: &mut History, id: PluginInstanceId, v: f64) {
    run(
        hist,
        MixerCmd::SetPluginParams {
            slot: id,
            params: vec![(GAIN, v)],
        },
    );
}

/// What the plug-in holds: Gain, Other and `soft`.
fn holds(s: &Script) -> (f64, f64, Option<f64>) {
    (s.held(GAIN), s.held(OTHER), *s.soft.lock().unwrap())
}

fn loads(s: &Script) -> Vec<String> {
    s.loads.lock().unwrap().clone()
}

/// The state bytes the song stores for `id`.
fn stored(hist: &History, id: PluginInstanceId) -> String {
    let blob = hist.doc().plugin_slot(id).unwrap().state.unwrap();
    String::from_utf8(hist.doc().state_blob(blob).unwrap().to_vec()).unwrap()
}

#[test]
fn a_refused_sound_puts_every_setting_back() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    script.refused_states.lock().unwrap().push(PRESET.into());
    let before = hist.doc().clone();
    let label = hist.undo_label().map(str::to_string);
    let depth = hist.undo_depth();
    let r = load(&mut host, &mut hist, id, &sound(PRESET));
    assert_eq!(r, Err(SoundError::Refused("not these settings".into())));
    assert_eq!(loads(&script).len(), 2, "the preset, then the old sound");
    assert_eq!(holds(&script), (0.3, 0.0, Some(0.7)));
    assert_eq!(hist.doc(), &before);
    assert_eq!(hist.undo_label().map(str::to_string), label);
    assert_eq!(hist.undo_depth(), depth);
    // Nothing lands later either.
    host.sync(hist.doc());
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(holds(&script), (0.3, 0.0, Some(0.7)));
    assert_eq!(loads(&script).len(), 2);
    drop(engine);
}

#[test]
fn a_refusal_keeps_the_redo_steps() {
    let (mut hist, _song, id, mut host, script, engine, _be) = playing();
    hist.undo().unwrap();
    host.sync(hist.doc());
    script.refused_states.lock().unwrap().push(PRESET.into());
    assert!(load(&mut host, &mut hist, id, &sound(PRESET)).is_err());
    assert!(hist.redo_label().is_some());
    drop(engine);
}

#[test]
fn a_refused_sound_keeps_a_value_still_on_its_way() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    set_gain(&mut hist, id, 0.5);
    host.sync(hist.doc());
    assert_eq!(script.held(GAIN), 0.3, "no block has carried it");
    script.refused_states.lock().unwrap().push(PRESET.into());
    assert!(load(&mut host, &mut hist, id, &sound(PRESET)).is_err());
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(holds(&script), (0.5, 0.0, Some(0.7)));
    drop(engine);
}

#[test]
fn undo_brings_back_a_sound_the_song_never_stored() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    let depth = hist.undo_depth();
    assert_eq!(
        load(&mut host, &mut hist, id, &sound(PRESET)),
        Ok(true),
        "one step"
    );
    assert_eq!(hist.undo_depth(), depth + 1);
    assert_eq!(hist.undo_label(), Some(LABEL));
    assert_eq!(stored(&hist, id), PRESET);
    assert!(gain_params(&hist, id).is_empty());
    let mut settle = |host: &mut PluginHost, hist: &History| {
        host.sync(hist.doc());
        for _ in 0..3 {
            tick(host, &mut engine, &mut be, hist, song);
        }
    };
    settle(&mut host, &hist);
    assert_eq!(holds(&script), (0.9, 4.0, Some(0.1)));
    assert_eq!(loads(&script).len(), 1, "the sync loads nothing");
    hist.undo().unwrap();
    settle(&mut host, &hist);
    assert_eq!(holds(&script), (0.3, 0.0, Some(0.7)));
    hist.redo().unwrap();
    settle(&mut host, &hist);
    assert_eq!(holds(&script), (0.9, 4.0, Some(0.1)));
    let all = loads(&script);
    assert_eq!(all.len(), 3, "each load once: {all:?}");
    assert_eq!((all[0].as_str(), all[2].as_str()), (PRESET, PRESET));
    drop(engine);
}

#[test]
fn a_sounds_own_values_go_over_its_state() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    let mut s = sound(PRESET);
    s.params = BTreeMap::from([(GAIN, 0.6), (OTHER, f64::NAN), (ParamId(77), 1.0)]);
    assert_eq!(load(&mut host, &mut hist, id, &s), Ok(true));
    assert_eq!(gain_params(&hist, id), vec![(GAIN, 0.6)]);
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(holds(&script), (0.6, 4.0, Some(0.1)));
    drop(engine);
}

/// The engine may be stopped: what was on its way to the old sound does not
/// land on the new one, nor a preset's value on the sound an undo restores.
#[test]
fn values_still_on_their_way_do_not_land_on_another_sound() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    set_gain(&mut hist, id, 0.5);
    host.sync(hist.doc());
    assert_eq!(load(&mut host, &mut hist, id, &sound(PRESET)), Ok(true));
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(holds(&script), (0.9, 4.0, Some(0.1)));
    let mut s = sound("0=2;1=2;soft=2;");
    s.params.insert(OTHER, 7.0);
    assert_eq!(load(&mut host, &mut hist, id, &s), Ok(true));
    hist.undo().unwrap();
    host.sync(hist.doc());
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(holds(&script), (0.9, 4.0, Some(0.1)));
    drop(engine);
}

#[test]
fn without_settings_to_go_back_to_nothing_is_loaded() {
    let (mut hist, _song, id, mut host, script, engine, _be) = playing();
    let before = hist.doc().clone();
    let depth = hist.undo_depth();
    for empty in [false, true] {
        script.save_fails.store(!empty, Ordering::Relaxed);
        script.empty_state.store(empty, Ordering::Relaxed);
        let r = load(&mut host, &mut hist, id, &sound(PRESET));
        assert!(matches!(r, Err(SoundError::NoSettings(_))), "{r:?}");
        let r = host.read_sound(hist.doc(), id, &BTreeSet::new());
        assert!(matches!(r, Err(SoundError::NoSettings(_))), "{r:?}");
    }
    assert!(loads(&script).is_empty());
    assert_eq!(holds(&script), (0.3, 0.0, Some(0.7)));
    assert_eq!(hist.doc(), &before);
    assert_eq!(hist.undo_depth(), depth);
    drop(engine);
}

/// Ticks until a fresh instance runs, 2 s at most.
fn until_fresh(
    host: &mut PluginHost,
    engine: &mut Engine,
    be: &mut OfflineBackend,
    hist: &History,
    song: SeqId,
    id: PluginInstanceId,
) {
    let start = Instant::now();
    loop {
        let r = tick(host, engine, be, hist, song);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert!(r.rejected_state.is_empty(), "{:?}", r.rejected_state);
        if r.loaded.contains(&id) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2), "never loaded");
        std::thread::sleep(Duration::from_millis(2));
    }
    // The engine gives the old one's processor back.
    while host.retiring() > 0 {
        tick(host, engine, be, hist, song);
        assert!(start.elapsed() < Duration::from_secs(2), "never dropped");
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..3 {
        tick(host, engine, be, hist, song);
    }
}

#[test]
fn when_the_old_sound_is_refused_too_the_plugin_restarts_with_it() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    let depth = hist.undo_depth();
    let label = hist.undo_label().map(str::to_string);
    script.refuse_until.store(1, Ordering::Relaxed);
    let r = load(&mut host, &mut hist, id, &sound(PRESET));
    assert_eq!(r, Err(SoundError::Restarted("not these settings".into())));
    assert!(host.instance(id).is_none(), "taken down");
    until_fresh(&mut host, &mut engine, &mut be, &hist, song, id);
    assert_eq!(script.made.load(Ordering::Relaxed), 2);
    assert_eq!(holds(&script), (0.3, 0.0, Some(0.7)));
    assert_eq!(hist.undo_depth(), depth);
    assert_eq!(hist.undo_label().map(str::to_string), label);
    drop(engine);
}

/// The same while the song holds settings the plug-in refused: they stay in
/// the song, and the fresh instance still plays the old sound.
#[test]
fn a_restart_keeps_song_settings_the_plugin_refused() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    let saved = "0=5;1=5;";
    script.refused_states.lock().unwrap().push(saved.into());
    hist.capture_state(id, saved.as_bytes()).unwrap();
    host.sync(hist.doc());
    assert_eq!(host.idle().rejected_state.len(), 1, "the song's");
    let held = holds(&script);
    let before = hist.doc().clone();
    script.refuse_until.store(1, Ordering::Relaxed);
    let r = load(&mut host, &mut hist, id, &sound(PRESET));
    assert!(matches!(r, Err(SoundError::Restarted(_))), "{r:?}");
    assert_eq!(hist.doc(), &before);
    until_fresh(&mut host, &mut engine, &mut be, &hist, song, id);
    assert_eq!(holds(&script), held);
    host.capture(&mut hist, id).unwrap();
    assert_eq!(stored(&hist, id), saved);
    drop(engine);
}

#[test]
fn a_step_the_song_refuses_leaves_both_as_they_were() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    let before = hist.doc().clone();
    let depth = hist.undo_depth();
    let mut s = sound("");
    s.params.insert(OTHER, 8.0);
    let r = load(&mut host, &mut hist, id, &s);
    assert!(matches!(r, Err(SoundError::Document(_))), "{r:?}");
    assert_eq!(hist.doc(), &before);
    assert_eq!(hist.undo_depth(), depth);
    assert!(!hist.in_transaction());
    host.sync(hist.doc());
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(holds(&script), (0.3, 0.0, Some(0.7)));
    drop(engine);
}

#[test]
fn an_automated_parameter_takes_the_presets_resting_value() {
    let (mut hist, _song, id, mut host, script) = with_fake_automated(&[GAIN], &[(GAIN, 0.4)]);
    // Where the lane has it now.
    script.held.lock().unwrap().insert(GAIN, 0.9);
    let before = hist.doc().clone();
    let now = host.read_sound(hist.doc(), id, &BTreeSet::new()).unwrap();
    assert_eq!(now.params.get(&GAIN), Some(&0.4), "its resting value");
    assert_eq!(hist.doc(), &before);
    let r = load(&mut host, &mut hist, id, &sound("0=0.2;1=3;"));
    assert_eq!(r, Ok(true));
    assert_eq!(gain_params(&hist, id), vec![(GAIN, 0.2)]);
    assert_eq!(hist.doc().sequences(), before.sequences(), "the lane");
    // Undo has the old resting value, not where the lane was.
    hist.undo().unwrap();
    assert_eq!(gain_params(&hist, id), vec![(GAIN, 0.4)]);
    // A parameter a pass writes now is kept the same way.
    let riding = BTreeSet::from([OTHER]);
    let now = host.read_sound(hist.doc(), id, &riding).unwrap();
    assert!(now.params.contains_key(&OTHER));
}

#[test]
fn a_change_of_its_own_still_waiting_is_its_own_step_first() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    let depth = hist.undo_depth();
    own(&script, GAIN, 0.8);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(host.pending_own_changes(), vec![id]);
    // A refusal makes no step: the change goes on waiting.
    script.refused_states.lock().unwrap().push(PRESET.into());
    assert!(load(&mut host, &mut hist, id, &sound(PRESET)).is_err());
    assert_eq!(hist.undo_depth(), depth);
    assert_eq!(host.pending_own_changes(), vec![id]);
    script.refused_states.lock().unwrap().clear();
    assert_eq!(load(&mut host, &mut hist, id, &sound(PRESET)), Ok(true));
    assert_eq!(hist.undo_depth(), depth + 2);
    assert!(host.pending_own_changes().is_empty());
    assert_eq!(hist.undo_label(), Some(LABEL));
    hist.undo().unwrap();
    assert_eq!(hist.undo_label(), Some(OWN_CHANGE_LABEL));
    host.sync(hist.doc());
    assert_eq!(holds(&script), (0.8, 0.0, Some(0.7)));
    hist.undo().unwrap();
    host.sync(hist.doc());
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    assert_eq!(script.held(GAIN), 0.3);
    drop(engine);
}

#[test]
fn an_open_edit_is_busy() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    hist.begin("Drag").unwrap();
    let r = load(&mut host, &mut hist, id, &sound(PRESET));
    assert_eq!(r, Err(SoundError::Busy));
    hist.abort().unwrap();
    // A knob held in the plug-in's own window.
    script.emit(&[ParamEvent::Begin(GAIN), ParamEvent::Value(GAIN, 0.5)]);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    let r = load(&mut host, &mut hist, id, &sound(PRESET));
    assert_eq!(r, Err(SoundError::Busy));
    assert!(loads(&script).is_empty());
    drop(engine);
}

#[test]
fn a_slot_that_is_loading_or_missing_is_not_running() {
    let (mut hist, _song, id, _host, _script) = with_fake();
    let mut fresh = host(4096);
    fresh.add_format(Box::new(FakeFormat(Arc::new(Script::default()))));
    fresh.sync(hist.doc());
    for slot in [id, PluginInstanceId(4242)] {
        let r = load(&mut fresh, &mut hist, slot, &sound(PRESET));
        assert_eq!(r, Err(SoundError::NotRunning));
        let r = fresh.read_sound(hist.doc(), slot, &BTreeSet::new());
        assert_eq!(r, Err(SoundError::NotRunning));
    }
}

#[test]
fn the_sound_it_plays_makes_no_step() {
    let (mut hist, _song, id, mut host, script, engine, _be) = playing();
    let now = host.read_sound(hist.doc(), id, &BTreeSet::new()).unwrap();
    let before = hist.doc().clone();
    let depth = hist.undo_depth();
    assert_eq!(load(&mut host, &mut hist, id, &now), Ok(false));
    assert_eq!(hist.undo_depth(), depth);
    assert_eq!(hist.doc(), &before);
    assert!(loads(&script).is_empty());
    drop(engine);
}

#[test]
fn a_slot_whose_song_settings_were_refused_loads_a_preset() {
    let (mut hist, _song, id, mut host, script) = with_fake();
    let saved = "0=5;1=5;";
    script.refused_states.lock().unwrap().push(saved.into());
    hist.capture_state(id, saved.as_bytes()).unwrap();
    host.sync(hist.doc());
    assert_eq!(load(&mut host, &mut hist, id, &sound(PRESET)), Ok(true));
    assert_eq!(stored(&hist, id), PRESET);
    host.capture(&mut hist, id).unwrap();
    assert_eq!(stored(&hist, id), PRESET, "a save has the preset");
    hist.undo().unwrap();
    assert_eq!(stored(&hist, id), saved);
    host.sync(hist.doc());
    assert_eq!(holds(&script), (0.9, 4.0, Some(0.1)), "refused again");
    host.capture(&mut hist, id).unwrap();
    assert_eq!(stored(&hist, id), saved, "and still in the song");
}

/// Co-Producer's steps join into one: the user's own change would go with
/// it.
#[test]
fn an_own_change_still_waiting_is_busy_while_co_producer_acts() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    own(&script, GAIN, 0.8);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    let depth = hist.undo_depth();
    hist.begin_request("Ask").unwrap();
    hist.set_acting(true).unwrap();
    let r = load(&mut host, &mut hist, id, &sound(PRESET));
    assert_eq!(r, Err(SoundError::Busy));
    assert_eq!(hist.undo_depth(), depth);
    assert!(loads(&script).is_empty());
    // Adopted as the user's step first, it loads.
    hist.set_acting(false).unwrap();
    host.adopt_own_change(&mut hist, id, &BTreeSet::new(), true)
        .unwrap();
    hist.set_acting(true).unwrap();
    assert_eq!(load(&mut host, &mut hist, id, &sound(PRESET)), Ok(true));
    hist.set_acting(false).unwrap();
    hist.end_request().unwrap();
    hist.undo().unwrap();
    assert_eq!(hist.undo_label(), Some(OWN_CHANGE_LABEL));
    drop(engine);
}

/// An own change found by a restart, over settings of the song the plug-in
/// refused: it is the user's, so it is a step, as when it is adopted.
#[test]
fn an_own_change_over_refused_song_settings_is_a_step_too() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    let saved = "0=5;1=5;";
    script.refused_states.lock().unwrap().push(saved.into());
    hist.capture_state(id, saved.as_bytes()).unwrap();
    host.sync(hist.doc());
    // It has not said so when it restarts.
    script.held.lock().unwrap().insert(GAIN, 0.8);
    script.restart.store(true, Ordering::Relaxed);
    let start = Instant::now();
    while host.pending_own_changes().is_empty() {
        host.service(&mut engine, hist.doc(), song).unwrap();
        peak(&mut be, 256);
        assert!(start.elapsed() < Duration::from_secs(2), "never found");
    }
    let depth = hist.undo_depth();
    assert_eq!(load(&mut host, &mut hist, id, &sound(PRESET)), Ok(true));
    assert_eq!(hist.undo_depth(), depth + 2);
    hist.undo().unwrap();
    assert_eq!(hist.undo_label(), Some(OWN_CHANGE_LABEL));
    host.sync(hist.doc());
    assert_eq!(script.held(GAIN), 0.8);
    drop(engine);
}

/// No instance takes the old sound: the fresh one gets at least its
/// parameter values, and it is reported.
#[test]
fn when_every_instance_refuses_the_old_parameter_values_are_set() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    script.held.lock().unwrap().insert(OTHER, 2.0);
    script.refuse_until.store(usize::MAX, Ordering::Relaxed);
    script.refuse_whole.store(true, Ordering::Relaxed);
    let r = load(&mut host, &mut hist, id, &sound(PRESET));
    assert!(matches!(r, Err(SoundError::Restarted(_))), "{r:?}");
    let (mut told, mut loaded) = (Vec::new(), Vec::new());
    let start = Instant::now();
    while loaded.is_empty() {
        let r = tick(&mut host, &mut engine, &mut be, &hist, song);
        told.extend(r.rejected_state);
        loaded.extend(r.loaded);
        assert!(start.elapsed() < Duration::from_secs(2), "never loaded");
    }
    for _ in 0..5 {
        told.extend(tick(&mut host, &mut engine, &mut be, &hist, song).rejected_state);
    }
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!((script.held(GAIN), script.held(OTHER)), (0.3, 2.0));
    assert_eq!(script.made.load(Ordering::Relaxed), 2, "one restart");
    drop(engine);
}

/// A sound to save goes into the song too, without a step; not while a
/// control is held, or has a value that is no step yet.
#[test]
fn a_stored_sound_is_in_the_song_without_a_step() {
    let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
    let depth = hist.undo_depth();
    let store =
        |host: &mut PluginHost, hist: &mut History| host.store_sound(hist, id, &BTreeSet::new());
    host.set_param(id, GAIN, 0.5);
    assert_eq!(store(&mut host, &mut hist), Err(SoundError::Busy));
    set_gain(&mut hist, id, 0.5);
    host.sync(hist.doc());
    script.emit(&[ParamEvent::Begin(OTHER)]);
    tick(&mut host, &mut engine, &mut be, &hist, song);
    assert_eq!(store(&mut host, &mut hist), Err(SoundError::Busy));
    script.emit(&[ParamEvent::End(OTHER)]);
    for _ in 0..3 {
        tick(&mut host, &mut engine, &mut be, &hist, song);
    }
    let sound = store(&mut host, &mut hist).unwrap();
    assert_eq!(stored(&hist, id).as_bytes(), &sound.state[..]);
    assert!(stored(&hist, id).contains("soft=0.7"));
    assert_eq!(hist.undo_depth(), depth + 1, "only the control's step");
    host.sync(hist.doc());
    assert!(loads(&script).is_empty(), "it has it already");
    drop(engine);
}

/// In a recording that has a step, a setting the plug-in only reported as
/// changed goes also into the version Undo of the recording goes back to:
/// when it is stored, when another sound is loaded over it, and when that
/// takes a restart. Gain, a step of the recording, has its old value there.
#[test]
fn the_old_sound_goes_into_the_version_before_a_recording() {
    for case in ["store", "load", "restart"] {
        let (mut hist, song, id, mut host, script, mut engine, mut be) = playing();
        hist.begin_group().unwrap();
        set_gain(&mut hist, id, 0.6);
        host.sync(hist.doc());
        script.dirty.store(true, Ordering::Relaxed);
        for _ in 0..3 {
            tick(&mut host, &mut engine, &mut be, &hist, song);
        }
        let depth = hist.undo_depth();
        match case {
            "store" => {
                host.store_sound(&mut hist, id, &BTreeSet::new()).unwrap();
            }
            "load" => {
                assert_eq!(load(&mut host, &mut hist, id, &sound(PRESET)), Ok(true));
            }
            _ => {
                script.refuse_until.store(1, Ordering::Relaxed);
                let r = load(&mut host, &mut hist, id, &sound(PRESET));
                assert!(matches!(r, Err(SoundError::Restarted(_))), "{r:?}");
                until_fresh(&mut host, &mut engine, &mut be, &hist, song, id);
            }
        }
        let steps = usize::from(case == "load");
        assert_eq!(hist.undo_depth(), depth + steps, "{case}");
        hist.end_group("Record").unwrap();
        host.sync(hist.doc());
        hist.undo().unwrap();
        host.sync(hist.doc());
        for _ in 0..3 {
            tick(&mut host, &mut engine, &mut be, &hist, song);
        }
        assert!(stored(&hist, id).contains("soft=0.7"), "{case}");
        assert_eq!(holds(&script), (0.3, 0.0, Some(0.7)), "{case}");
        drop(engine);
    }
}
