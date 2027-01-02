//! MIDI learn in the core (plan 5f-1 Task 8; spec §4.8, §8.2; Rulings 7,
//! 8, 11, 18).

mod common;

use std::sync::{Mutex, MutexGuard};
use vizdaw_ffi::surfaces::{
    LearnModeRow as Mode, cancel_learn, command_maps, debug_advance, debug_input_at, debug_reset,
    learn_command, learn_state, remove_command_map,
};
use vizdaw_ffi::{AutomationTargetRow as Target, Session};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::reset_host();
    vizdaw_ffi::host::debug_fake_device(None);
    debug_reset();
    g
}

fn synth_fader(s: &Session) -> Target {
    let id = s
        .mixer()
        .unwrap()
        .strips
        .iter()
        .find(|x| x.name == "Built-in Synth")
        .unwrap()
        .id;
    Target::StripFader { strip: id }
}

#[test]
fn a_learnt_cc_rides_its_target_and_is_one_undo_step() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let t = synth_fader(&s);
    s.learn_target(t).unwrap();
    assert!(learn_state().waiting.is_some());
    assert!(
        s.inject_midi("Knobs".into(), vec![0xB0, 7, 100]).unwrap(),
        "learn took it"
    );
    debug_advance(301);
    s.idle().unwrap();
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("MIDI Learn")
    );
    let maps = s.learn_maps().unwrap();
    assert_eq!(maps.len(), 1);
    assert_eq!(maps[0].text, "Knobs · CC 7 ch 1");
    assert!(
        maps[0].pickup && maps[0].picks_up,
        "pick-up is on for a new absolute map (Ruling 18)"
    );
    assert!(learn_state().waiting.is_none());
    s.inject_midi("Knobs".into(), vec![0xB0, 7, 0]).unwrap();
    s.idle().unwrap();
    assert!(
        s.automation_state().unwrap().touched.is_empty(),
        "far from the fader's value: it waits to pick up"
    );
    s.set_learn_pickup(maps[0].source.clone(), false).unwrap();
    assert!(!s.learn_maps().unwrap()[0].pickup);
    s.inject_midi("Knobs".into(), vec![0xB0, 7, 0]).unwrap();
    s.idle().unwrap();
    assert!(s.automation_state().unwrap().touched.contains(&t));
    debug_advance(501);
    s.idle().unwrap();
    assert!(
        s.automation_state().unwrap().touched.is_empty(),
        "released 500 ms after"
    );
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Set Fader")
    );
    s.set_learn_mode(maps[0].source.clone(), Mode::RelativeBinOffset)
        .unwrap();
    assert_eq!(s.learn_maps().unwrap()[0].mode, Mode::RelativeBinOffset);
    assert!(
        !s.learn_maps().unwrap()[0].picks_up,
        "relative maps do not pick up"
    );
    s.unlearn_target(t).unwrap();
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Remove MIDI Learn")
    );
    assert!(s.learn_maps().unwrap().is_empty());
    assert!(
        s.remove_learn(maps[0].source.clone()).is_err(),
        "nothing left to remove"
    );
    assert!(s.unlearn_target(t).is_err());
}

#[test]
fn a_command_map_is_learnt_into_the_app_preferences() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    for pad in [36, 37] {
        learn_command("transport.play_stop".into()).unwrap();
        s.inject_midi("Pads".into(), vec![0x99, pad, 100]).unwrap();
        debug_advance(301);
        s.idle().unwrap();
    }
    assert_eq!(command_maps().len(), 2);
    assert_eq!(command_maps()[0].command, "transport.play_stop");
    s.inject_midi("Pads".into(), vec![0x99, 36, 100]).unwrap();
    s.idle().unwrap();
    use vizdaw_ffi::surfaces::SurfaceEventRow as E;
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![E::Command {
            id: "transport.play_stop".into(),
            programmatic: true,
            host_time_ns: None
        }]
    );
    remove_command_map("transport.play_stop".into()).unwrap();
    assert!(command_maps().is_empty(), "every map for the command");
}

/// Pre-flight I10: the map lands in the project that asked, not the
/// focused one.
#[test]
fn a_learn_lands_in_the_session_that_asked() {
    let _g = serial();
    let a = Session::new_demo().unwrap();
    let b = Session::new_demo().unwrap();
    a.focus_surfaces().unwrap();
    a.learn_target(synth_fader(&a)).unwrap();
    b.focus_surfaces().unwrap();
    b.inject_midi("Knobs".into(), vec![0xB0, 7, 100]).unwrap();
    debug_advance(301);
    b.idle().unwrap();
    a.idle().unwrap();
    assert_eq!(
        a.learn_maps().unwrap().len(),
        1,
        "in the project that asked"
    );
    assert!(b.learn_maps().unwrap().is_empty(), "not in the focused one");
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + common::wait_limit();
    while !ok() {
        assert!(
            std::time::Instant::now() < until,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn song(s: &Session) -> u64 {
    s.snapshot()
        .unwrap()
        .sequences
        .iter()
        .find(|r| r.name == "Song")
        .unwrap()
        .id
}

/// Knobs CC 7 learned to the synth's fader, pick-up off (the jump).
fn learned_fader(s: &Session) -> Target {
    let t = synth_fader(s);
    s.learn_target(t).unwrap();
    s.inject_midi("Knobs".into(), vec![0xB0, 7, 64]).unwrap();
    debug_advance(301);
    s.idle().unwrap();
    let source = s.learn_maps().unwrap()[0].source.clone();
    s.set_learn_pickup(source, false).unwrap();
    t
}

/// The owner's rule (2026-11-02), first half: the learned control drives
/// its target as a gesture (holder Learn), so the strip's mode writes it.
#[test]
fn a_learned_cc_writes_its_targets_automation_in_touch() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let t = learned_fader(&s);
    let Target::StripFader { strip } = t else {
        unreachable!()
    };
    let seq = song(&s);
    s.set_automation_mode(
        vec![strip],
        vizdaw_ffi::automation::AutomationModeRow::Touch,
    )
    .unwrap();
    s.play(seq).unwrap();
    wait_until("beat 1", || s.transport().unwrap().tick > 15_360);
    for v in [20u8, 40, 60] {
        std::thread::sleep(std::time::Duration::from_millis(12));
        assert!(
            s.inject_midi("Knobs".into(), vec![0xB0, 7, v]).unwrap(),
            "the map takes it"
        );
        s.idle().unwrap();
    }
    assert!(
        s.automation_state().unwrap().touched.contains(&t),
        "held by Learn"
    );
    debug_advance(501);
    s.idle().unwrap();
    assert!(
        s.automation_state().unwrap().touched.is_empty(),
        "released 500 ms after its last value"
    );
    // The hook's 500 ms passed at once: let the engine play past the ride,
    // as it would have in those 500 ms, before Stop ends the pass (a stamp
    // after the pass's end is not written).
    let after = s.transport().unwrap().tick + 15_360 / 4;
    wait_until("the ride to be played", || {
        s.transport().unwrap().tick > after
    });
    s.stop().unwrap();
    wait_until("the stop", || !s.transport().unwrap().playing);
    s.idle().unwrap();
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Write Automation")
    );
    let lane = s
        .lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.name == "Built-in Synth Fader")
        .expect("the fader's lane")
        .id;
    let written: Vec<f64> = s
        .lane_events(seq, lane)
        .unwrap()
        .events
        .iter()
        .filter_map(|e| e.automation.map(|a| a.value))
        .collect();
    assert!(
        written.iter().any(|v| (v - 60.0 / 127.0).abs() < 1e-9),
        "the learned ride is the lane's: {written:?}"
    );
}

/// The owner's rule (2026-11-02), second half: the learned CC itself is
/// never recorded or played thru; an unlearned note from the same port is.
#[test]
fn a_learned_cc_is_neither_recorded_nor_played_thru() {
    use vizdaw_ffi::host::{debug_midi_from_source, drain_offline_log};
    use vizdaw_ffi::{EditCommand, EventKindRow, LaneEdit, LaneInputRow};
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let seq = song(&s);
    let chords = s
        .lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.name == "Chords")
        .unwrap()
        .id;
    let edit = |e: LaneEdit| s.edit(EditCommand::Lane { edit: e }, None).unwrap();
    edit(LaneEdit::SetInput {
        seq,
        lane: chords,
        input: Some(LaneInputRow::Midi {
            port: None,
            channel: None,
        }),
    });
    edit(LaneEdit::SetFlags {
        seq,
        lane: chords,
        mute: None,
        solo: None,
        arm: Some(true),
    });
    let _ = learned_fader(&s);
    let kinds = |s: &Session| {
        let ev = s.lane_events(seq, chords).unwrap().events;
        (
            ev.iter().filter(|e| e.kind == EventKindRow::Cc).count(),
            ev.iter().filter(|e| e.kind == EventKindRow::Note).count(),
        )
    };
    let (ccs, notes) = kinds(&s);
    s.record(
        seq,
        vizdaw_ffi::record::RecordSpecRow {
            replace: false,
            punch: None,
            looped: false,
            count_in_bars: 0,
            pre_roll_bars: 0,
            passes_as_takes: false,
        },
    )
    .unwrap();
    wait_until("beat 1", || s.transport().unwrap().tick > 15_360);
    drain_offline_log();
    for v in [20u8, 40, 60] {
        assert!(
            s.inject_midi("Knobs".into(), vec![0xB0, 7, v]).unwrap(),
            "the map takes it"
        );
        debug_midi_from_source("Knobs", 0, &[0xB0, 7, v + 1]);
        s.idle().unwrap();
    }
    assert!(s.inject_midi("Knobs".into(), vec![0x90, 62, 100]).unwrap());
    let mut log = Vec::new();
    wait_until("the unlearned note's thru", || {
        log.extend(drain_offline_log());
        log.iter()
            .any(|(_, b): &(u64, Vec<u8>)| b == &vec![0x90, 62, 100])
    });
    assert!(s.inject_midi("Knobs".into(), vec![0x80, 62, 0]).unwrap());
    wait_until("a beat on", || s.transport().unwrap().tick > 2 * 15_360);
    s.stop().unwrap();
    wait_until("the stop", || !s.transport().unwrap().playing);
    // The take waits for the ride's static edit, which the Learn hold
    // ends 500 ms (IDLE_RELEASE) after the last CC on the surfaces clock
    // (final re-review, concern 1: a test race, not a loss).
    debug_advance(500);
    s.idle().unwrap();
    log.extend(drain_offline_log());
    // The demo's Chords lane has its own CC 7 = 100 at bar 1, which the
    // engine chases when the ride (a static edit on this Read strip)
    // recompiles the schedule: only the values played on the knob count.
    let played = [20u8, 21, 40, 41, 60, 61];
    assert!(
        !log.iter()
            .any(|(_, b)| b.first().is_some_and(|x| x & 0xF0 == 0xB0)
                && b.get(1) == Some(&7)
                && b.get(2).is_some_and(|v| played.contains(v))),
        "no CC 7 thru: {log:?}"
    );
    let (ccs_after, notes_after) = kinds(&s);
    assert_eq!(ccs_after, ccs, "the learned CC is not in the take");
    assert_eq!(notes_after, notes + 1, "the unlearned note is");
}

/// Fold check I5: Undo changes `Settings.learn` without the learn API; the
/// map stops driving its target and taking its messages.
#[test]
fn an_undone_learn_stops_driving_and_taking() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let t = synth_fader(&s);
    s.learn_target(t).unwrap();
    s.inject_midi("Knobs".into(), vec![0xB0, 7, 100]).unwrap();
    debug_advance(301);
    s.idle().unwrap();
    s.undo().unwrap();
    assert!(s.learn_maps().unwrap().is_empty());
    s.idle().unwrap();
    assert!(
        !s.inject_midi("Knobs".into(), vec![0xB0, 7, 0]).unwrap(),
        "no map takes it (and no engine yet)"
    );
    s.idle().unwrap();
    assert!(s.automation_state().unwrap().touched.is_empty());
}

#[test]
fn hostile_learn_calls_are_refused() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    assert!(
        s.learn_target(Target::StripFader { strip: 987_654 })
            .is_err()
    );
    let dest = s.destinations().unwrap()[0].id;
    assert!(
        s.learn_target(Target::VelocityScale { dest }).is_err(),
        "an existing destination: only the rule refuses it"
    );
    assert!(
        learn_command("no.such_command".into()).is_err(),
        "registry IDs only"
    );
    assert!(learn_command(String::new()).is_err());
    for id in ["automation.gesture", "surface.add"] {
        assert!(
            learn_command(id.into()).is_err(),
            "{id}: only commands a key can run"
        );
    }
    // Task 9 review M2: the surface commands take no required parameter,
    // but a pad that runs one without arguments does nothing.
    for id in ["surface.learn", "surface.unlearn"] {
        let e = learn_command(id.into()).unwrap_err();
        assert!(
            e.to_string().contains("cannot be learned"),
            "{id}: the channel's, not a pad's: {e}"
        );
    }
    assert!(remove_command_map("transport.play_stop".into()).is_err());
    let bad = vizdaw_ffi::surfaces::LearnSourceRow {
        port: "x".into(),
        kind: vizdaw_ffi::surfaces::LearnKindRow::Cc7,
        channel: 99,
        number: 7,
    };
    assert!(s.set_learn_mode(bad.clone(), Mode::Absolute).is_err());
    assert!(s.set_learn_pickup(bad.clone(), true).is_err());
    assert!(s.remove_learn(bad).is_err());
    cancel_learn();
    assert!(learn_state().waiting.is_none());
    let _ = common::wait_limit();
}

/// Final review T8 m6: a focus move during a learned ride owes the ride's
/// idle hold to the old project, released at its last value's time, not
/// when the old project next idles: Touch writes no extra hold.
#[test]
fn an_idle_hold_owed_by_a_focus_move_ends_at_its_last_value() {
    let _g = serial();
    // A live-like device: gestures carry its host clock, so a stamp can
    // lie in the past.
    vizdaw_ffi::host::debug_fake_device(Some((256, 0)));
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let t = learned_fader(&s);
    let Target::StripFader { strip } = t else {
        unreachable!()
    };
    let seq = song(&s);
    s.set_automation_mode(
        vec![strip],
        vizdaw_ffi::automation::AutomationModeRow::Touch,
    )
    .unwrap();
    s.play(seq).unwrap();
    wait_until("beat 1", || s.transport().unwrap().tick > 15_360);
    for v in [20u8, 40, 60] {
        std::thread::sleep(std::time::Duration::from_millis(12));
        assert!(s.inject_midi("Knobs".into(), vec![0xB0, 7, v]).unwrap());
        s.idle().unwrap();
    }
    let last = s.transport().unwrap().tick;
    assert!(s.automation_state().unwrap().touched.contains(&t));
    // Played on for a beat (500 ms at the demo's 120) before the focus
    // moves: the clock hook does not move, so no idle release fires.
    wait_until("a beat on", || s.transport().unwrap().tick > last + 15_360);
    let other = Session::new_demo().unwrap();
    other.focus_surfaces().unwrap();
    s.idle().unwrap();
    assert!(
        s.automation_state().unwrap().touched.is_empty(),
        "owed and released"
    );
    s.stop().unwrap();
    wait_until("the stop", || !s.transport().unwrap().playing);
    s.idle().unwrap();
    let lane = s
        .lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.name == "Built-in Synth Fader")
        .expect("the fader's lane")
        .id;
    let held: Vec<i64> = s
        .lane_events(seq, lane)
        .unwrap()
        .events
        .iter()
        .filter(|e| {
            e.automation
                .is_some_and(|a| (a.value - 60.0 / 127.0).abs() < 1e-9)
        })
        .map(|e| e.tick)
        .collect();
    let end = held.iter().max().copied().unwrap_or(i64::MAX);
    assert!(
        end < last + 15_360 / 2,
        "the hold ends at the last value ({last}), not a beat later: {held:?}"
    );
}

/// Final review T8 m7: `midi.inject` answers whether something took the
/// bytes: a note to a port only a CC is learned on, in a project that does
/// not hold the engine, ran nowhere.
#[test]
fn an_injection_nothing_takes_answers_false() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let _ = learned_fader(&s);
    assert!(
        s.inject_midi("Knobs".into(), vec![0xB0, 7, 30]).unwrap(),
        "the map takes its CC"
    );
    assert!(
        !s.inject_midi("Knobs".into(), vec![0x90, 60, 100]).unwrap(),
        "nothing takes the note"
    );
}

/// Final review T8 m8: a waiting learn leaves note-offs to the lanes, so a
/// note played thru while it waits does not hang (plan 5g-1: the offs end
/// notes the lane started).
#[test]
fn a_waiting_learn_lets_note_offs_through() {
    use vizdaw_ffi::host::{debug_midi_from_source, drain_offline_log};
    use vizdaw_ffi::{EditCommand, LaneEdit, LaneInputRow};
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let seq = song(&s);
    let chords = s
        .lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.name == "Chords")
        .unwrap()
        .id;
    let edit = |e: LaneEdit| s.edit(EditCommand::Lane { edit: e }, None).unwrap();
    edit(LaneEdit::SetInput {
        seq,
        lane: chords,
        input: Some(LaneInputRow::Midi {
            port: None,
            channel: None,
        }),
    });
    edit(LaneEdit::SetFlags {
        seq,
        lane: chords,
        mute: None,
        solo: None,
        arm: Some(true),
    });
    s.play(seq).unwrap();
    wait_until("the engine", || s.transport().unwrap().playing);
    s.stop().unwrap();
    // Ruling 6: a lane's output stage drops an off for a note it never
    // started, so the lane starts both notes before the learn waits.
    drain_offline_log();
    debug_midi_from_source("Keys", 0, &[0x90, 60, 100]);
    debug_midi_from_source("Keys", 0, &[0x90, 62, 100]);
    let mut ons = Vec::new();
    wait_until("the note-ons' thru", || {
        ons.extend(drain_offline_log());
        [60u8, 62].iter().all(|p| {
            ons.iter().any(|(_, b): &(u64, Vec<u8>)| {
                b.first().map(|s| s & 0xF0) == Some(0x90) && b.get(1) == Some(p)
            })
        })
    });
    s.learn_target(synth_fader(&s)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    drain_offline_log();
    debug_midi_from_source("Keys", 0, &[0x80, 60, 0]);
    debug_midi_from_source("Keys", 0, &[0x90, 62, 0]);
    let mut log = Vec::new();
    wait_until("the note-offs' thru", || {
        log.extend(drain_offline_log());
        // `90 3e 00` plays thru as a note-off (Ruling 4).
        let off = |p: u8| {
            log.iter().any(|(_, b): &(u64, Vec<u8>)| {
                b.first().map(|s| s & 0xF0) == Some(0x80) && b.get(1) == Some(&p)
            })
        };
        off(60) && off(62)
    });
}

/// Controller ruling F-1 (owner rule, final re-review concern 2): a CC
/// project B learned stays out of B's lanes while another project is
/// focused. B holds the engine (it records), A has the focus: B's CC 7 is
/// neither recorded into B's take nor played thru, and B's fader is not
/// driven (only the focused project's maps drive); a CC B did not learn
/// still records.
#[test]
fn a_cc_learned_in_an_unfocused_project_stays_out_of_its_lanes() {
    use vizdaw_ffi::host::{debug_midi_from_source, drain_offline_log};
    use vizdaw_ffi::{EditCommand, EventKindRow, LaneEdit, LaneInputRow};
    let _g = serial();
    let b = Session::new_demo().unwrap();
    b.focus_surfaces().unwrap();
    let seq = song(&b);
    let chords = b
        .lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.name == "Chords")
        .unwrap()
        .id;
    let edit = |e: LaneEdit| b.edit(EditCommand::Lane { edit: e }, None).unwrap();
    edit(LaneEdit::SetInput {
        seq,
        lane: chords,
        input: Some(LaneInputRow::Midi {
            port: None,
            channel: None,
        }),
    });
    edit(LaneEdit::SetFlags {
        seq,
        lane: chords,
        mute: None,
        solo: None,
        arm: Some(true),
    });
    let t = learned_fader(&b);
    let ccs = |s: &Session| {
        s.lane_events(seq, chords)
            .unwrap()
            .events
            .iter()
            .filter(|e| e.kind == EventKindRow::Cc)
            .count()
    };
    let before = ccs(&b);
    let a = Session::new_demo().unwrap();
    a.focus_surfaces().unwrap();
    b.record(
        seq,
        vizdaw_ffi::record::RecordSpecRow {
            replace: false,
            punch: None,
            looped: false,
            count_in_bars: 0,
            pre_roll_bars: 0,
            passes_as_takes: false,
        },
    )
    .unwrap();
    wait_until("beat 1", || b.transport().unwrap().tick > 15_360);
    drain_offline_log();
    for v in [20u8, 40, 60] {
        debug_midi_from_source("Knobs", 0, &[0xB0, 7, v]);
        a.idle().unwrap();
        b.idle().unwrap();
    }
    debug_midi_from_source("Knobs", 0, &[0xB0, 8, 50]);
    let mut log = Vec::new();
    wait_until("the unlearned CC's thru", || {
        log.extend(drain_offline_log());
        log.iter()
            .any(|(_, m): &(u64, Vec<u8>)| m == &vec![0xB0, 8, 50])
    });
    assert!(
        !b.automation_state().unwrap().touched.contains(&t),
        "B's fader is not driven while A is focused"
    );
    let after = b.transport().unwrap().tick + 15_360 / 4;
    wait_until("a quarter beat on", || b.transport().unwrap().tick > after);
    b.stop().unwrap();
    wait_until("the stop", || !b.transport().unwrap().playing);
    wait_until("the take", || {
        b.idle().unwrap();
        ccs(&b) > before
    });
    log.extend(drain_offline_log());
    assert!(
        !log.iter()
            .any(|(_, m)| m.first().is_some_and(|x| x & 0xF0 == 0xB0)
                && m.get(1) == Some(&7)
                && m.get(2).is_some_and(|v| [20u8, 40, 60].contains(v))),
        "no CC 7 thru: {log:?}"
    );
    assert_eq!(ccs(&b), before + 1, "only the unlearned CC is in the take");
}

/// Final re-review (concern 2, injection): `midi.inject` decides from its
/// window's own document. B learned CC 7, A is focused and learned
/// nothing: the CC injected into B focuses B and drives B's fader.
#[test]
fn midi_injected_for_an_unfocused_projects_map_drives_it() {
    let _g = serial();
    let b = Session::new_demo().unwrap();
    b.focus_surfaces().unwrap();
    let t = learned_fader(&b);
    let a = Session::new_demo().unwrap();
    a.focus_surfaces().unwrap();
    a.idle().unwrap();
    assert!(
        b.inject_midi("Knobs".into(), vec![0xB0, 7, 30]).unwrap(),
        "B's map takes it"
    );
    b.idle().unwrap();
    assert!(b.automation_state().unwrap().touched.contains(&t));
}

/// Chords listening to every MIDI input through Chord (+4, +7) and a
/// free-running 1/16 Up arpeggiator, armed, the engine running stopped.
/// A held note-on that reached the chain would step at once (arp.rs
/// `next_free_running`): its pitch, +4 and +7 would go out thru.
fn chords_with_an_arpeggiator(s: &Session) {
    use vizdaw_ffi::input_fx::{ArpModeRow, FeelRow, InputFxKindRow, InputFxRow};
    use vizdaw_ffi::{EditCommand, LaneEdit, LaneInputRow};
    let seq = song(s);
    let chords = s
        .lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.name == "Chords")
        .unwrap()
        .id;
    let edit = |e: LaneEdit| s.edit(EditCommand::Lane { edit: e }, None).unwrap();
    edit(LaneEdit::SetInput {
        seq,
        lane: chords,
        input: Some(LaneInputRow::Midi {
            port: None,
            channel: None,
        }),
    });
    let row = |kind| InputFxRow {
        kind,
        bypass: false,
    };
    let arp = InputFxKindRow::Arpeggiator {
        mode: ArpModeRow::Up,
        division: 16,
        feel: FeelRow::Straight,
        octaves: 1,
        gate: 50,
        velocity: None,
        latch: false,
    };
    edit(LaneEdit::SetInputFx {
        seq,
        lane: chords,
        chain: vec![
            row(InputFxKindRow::Chord {
                intervals: vec![4, 7],
            }),
            row(arp),
        ],
    });
    edit(LaneEdit::SetFlags {
        seq,
        lane: chords,
        mute: None,
        solo: None,
        arm: Some(true),
    });
    s.play(seq).unwrap();
    wait_until("the engine", || s.transport().unwrap().playing);
    s.stop().unwrap();
    wait_until("the stop", || !s.transport().unwrap().playing);
}

/// After a held note-on 60 that something took: a later note-on 62 (no
/// learn, no map) steps the arpeggio, which proves the chain runs; by
/// then a held 60 would have stepped too. Nothing of 60, 64 or 67 went
/// out, and nothing was recorded (the transport is stopped, the lane
/// armed: a note that reached the lane would only be heard).
fn assert_60_never_reached_the_chain() {
    use vizdaw_ffi::host::{debug_midi_from_source, drain_offline_log};
    // Two 1/16 steps at the demo's tempo: a held 60 steps at once.
    std::thread::sleep(std::time::Duration::from_millis(250));
    let mut log = drain_offline_log();
    debug_midi_from_source("Keys", 0, &[0x90, 62, 100]);
    let is_note = |b: &Vec<u8>| b.first().is_some_and(|x| matches!(x & 0xF0, 0x80 | 0x90));
    wait_until("the free-running arpeggio's step on 62", || {
        log.extend(drain_offline_log());
        log.iter()
            .any(|(_, b): &(u64, Vec<u8>)| is_note(b) && b.get(1) == Some(&62))
    });
    assert!(
        !log.iter()
            .any(|(_, b)| is_note(b) && b.get(1).is_some_and(|p| [60, 64, 67].contains(p))),
        "the taken note-on reached the chain: {log:?}"
    );
}

/// Plan 5g-1 Ruling 2 (the owner's rule), a waiting learn: the note-on it
/// takes, sent alone and held, never reaches the input chain, from the
/// CoreMIDI source path or from injection.
#[test]
fn a_note_on_a_waiting_learn_takes_never_reaches_an_input_chain() {
    use vizdaw_ffi::host::{debug_midi_from_source, drain_offline_log};
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    chords_with_an_arpeggiator(&s);
    s.learn_target(synth_fader(&s)).unwrap();
    s.idle().unwrap();
    assert!(learn_state().waiting.is_some());
    drain_offline_log();
    debug_midi_from_source("Keys", 0, &[0x90, 60, 100]);
    assert!(
        s.inject_midi("Keys".into(), vec![0x90, 60, 100]).unwrap(),
        "the learn takes the injected note-on"
    );
    debug_advance(301);
    s.idle().unwrap();
    assert!(learn_state().waiting.is_none(), "the learn finished");
    let maps = s.learn_maps().unwrap();
    assert_eq!(maps.len(), 1, "the learn made its map: {maps:?}");
    assert!(maps[0].text.starts_with("Keys"), "{}", maps[0].text);
    assert_60_never_reached_the_chain();
}

/// Plan 5g-1 Ruling 2 (the owner's rule), a finished map: a note-on the
/// learned map takes, sent alone and held, drives the map's target and
/// never reaches the input chain, from either path.
#[test]
fn a_note_on_a_learned_map_takes_never_reaches_an_input_chain() {
    use vizdaw_ffi::host::{debug_midi_from_source, drain_offline_log};
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let t = synth_fader(&s);
    s.learn_target(t).unwrap();
    assert!(s.inject_midi("Keys".into(), vec![0x90, 60, 100]).unwrap());
    debug_advance(301);
    s.idle().unwrap();
    let source = s.learn_maps().unwrap()[0].source.clone();
    s.set_learn_pickup(source, false).unwrap();
    debug_advance(501);
    s.idle().unwrap();
    chords_with_an_arpeggiator(&s);
    assert!(learn_state().waiting.is_none());
    s.idle().unwrap();
    drain_offline_log();
    debug_midi_from_source("Keys", 0, &[0x90, 60, 100]);
    assert!(
        s.inject_midi("Keys".into(), vec![0x90, 60, 100]).unwrap(),
        "the map takes the injected note-on"
    );
    s.idle().unwrap();
    assert!(
        s.automation_state().unwrap().touched.contains(&t),
        "the map drove its target"
    );
    assert_60_never_reached_the_chain();
}

/// Learns `bytes` from "Pedal" to command `id`.
fn learn(s: &Session, id: &str, bytes: &[u8]) {
    learn_command(id.into()).unwrap();
    s.inject_midi("Pedal".into(), bytes.to_vec()).unwrap();
    debug_advance(301);
    s.idle().unwrap();
}

/// The commands that asked since the last call, each with its time.
fn asked(s: &Session) -> Vec<(String, Option<u64>)> {
    use vizdaw_ffi::surfaces::SurfaceEventRow as E;
    s.idle().unwrap();
    let events = s.take_surface_events().unwrap().into_iter();
    events
        .filter_map(|e| match e {
            E::Command {
                id, host_time_ns, ..
            } => Some((id, host_time_ns)),
            _ => None,
        })
        .collect()
}

/// Looper plan Task 10: a pedal or a pad presses once, when it goes down.
#[test]
fn a_learned_note_and_a_learned_cc_press_once() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    learn(&s, "looper.loop_1", &[0x99, 36, 100]);
    learn(&s, "looper.stop", &[0xB0, 64, 127]);
    learn(&s, "looper.loop_2", &[0xB1, 64, 127]);
    // The pedal the learn heard is still down, and comes up.
    s.inject_midi("Pedal".into(), vec![0xB0, 64, 90]).unwrap();
    assert_eq!(asked(&s), [], "the learn's own press goes on");
    for bytes in [[0x89, 36, 0], [0xB0, 64, 0], [0xB1, 64, 0]] {
        s.inject_midi("Pedal".into(), bytes.to_vec()).unwrap();
    }
    asked(&s);
    let presses = |bytes: &[u8]| -> Vec<String> {
        s.inject_midi("Pedal".into(), bytes.to_vec()).unwrap();
        asked(&s).into_iter().map(|(id, _)| id).collect()
    };
    let none: [&str; 0] = [];
    for _ in 0..2 {
        assert_eq!(presses(&[0x99, 36, 100]), ["looper.loop_1"]);
        assert_eq!(presses(&[0x89, 36, 64]), none, "a note off");
        assert_eq!(presses(&[0x99, 36, 1]), ["looper.loop_1"]);
        assert_eq!(presses(&[0x99, 36, 0]), none, "a note on of velocity 0");
        assert_eq!(presses(&[0x99, 37, 100]), none, "another note");
    }
    for _ in 0..2 {
        assert_eq!(presses(&[0xB0, 64, 40]), none, "on its way down");
        assert_eq!(presses(&[0xB0, 64, 64]), ["looper.stop"]);
        assert_eq!(presses(&[0xB0, 64, 127]), none, "still down");
        assert_eq!(presses(&[0xB0, 64, 90]), none, "on its way up");
        // The same controller on another channel is another pedal.
        assert_eq!(presses(&[0xB1, 64, 127]), ["looper.loop_2"]);
        assert_eq!(presses(&[0xB2, 64, 127]), none, "not learned");
        assert_eq!(presses(&[0xB0, 65, 127]), none, "another controller");
        assert_eq!(presses(&[0xB0, 64, 63]), none, "a release");
        assert_eq!(presses(&[0xB0, 64, 0]), none);
        assert_eq!(presses(&[0xB1, 64, 0]), none);
    }
}

/// Looper plan Task 10: the message's own time, however late it is handled.
#[test]
fn a_learned_command_says_when_its_message_came() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    learn(&s, "looper.loop_1", &[0x99, 36, 100]);
    asked(&s);
    let came = vizdaw_ffi::clock::now_ns();
    assert!(debug_input_at("Pedal", &[0x99, 36, 100], came));
    assert!(debug_input_at("Pedal", &[0x89, 36, 0], came + 1));
    assert!(debug_input_at("Pedal", &[0x99, 36, 100], came + 2));
    std::thread::sleep(std::time::Duration::from_millis(40));
    let id = || "looper.loop_1".to_owned();
    assert_eq!(asked(&s), [(id(), Some(came)), (id(), Some(came + 2))]);
}

/// Looper plan Task 10: a control learned again is as down as it was heard
/// last, not as its old command left it.
#[test]
fn a_control_learned_again_does_not_miss_its_next_press() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    // A latching pedal: on, then learned with the push that turns it off.
    learn(&s, "looper.stop", &[0xB0, 64, 127]);
    learn(&s, "looper.stop", &[0xB0, 64, 0]);
    asked(&s);
    s.inject_midi("Pedal".into(), vec![0xB0, 64, 127]).unwrap();
    assert_eq!(asked(&s).len(), 1, "the next push is a press");
    // A fine control that sends its low byte first, near its bottom.
    learn_command("looper.loop_1".into()).unwrap();
    for bytes in [[0xB0, 36, 100], [0xB0, 4, 0]] {
        s.inject_midi("Pedal".into(), bytes.to_vec()).unwrap();
    }
    debug_advance(301);
    asked(&s);
    for bytes in [[0xB0, 4, 127], [0xB0, 36, 0]] {
        s.inject_midi("Pedal".into(), bytes.to_vec()).unwrap();
    }
    assert_eq!(asked(&s).len(), 1, "the next push is a press");
}

/// Step sequencer plan Task 12: sixteen pads learn the sixteen steps. A
/// learned pad is a button: it plays no note, so step entry hears none.
#[test]
fn sixteen_learned_pads_ask_for_sixteen_steps() {
    let _g = serial();
    let s = Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let ids: Vec<String> = (1..=16).map(|n| format!("pattern.step_{n}")).collect();
    let pads = 36u8..;
    for (id, pad) in ids.iter().zip(pads.clone()) {
        learn(&s, id, &[0x99, pad, 100]);
    }
    assert_eq!(command_maps().len(), 16);
    asked(&s);
    let entry = vizdaw_ffi::NoteInput::new();
    for (id, pad) in ids.iter().zip(pads) {
        for bytes in [[0x99, pad, 90], [0x89, pad, 0]] {
            s.inject_midi("Pedal".into(), bytes.to_vec()).unwrap();
            entry.inject_from("Pedal".into(), bytes.to_vec()).unwrap();
        }
        let ran: Vec<String> = asked(&s).into_iter().map(|(id, _)| id).collect();
        assert_eq!(ran, [id.as_str()], "once, when it goes down");
    }
    assert_eq!(entry.take().unwrap(), [], "no note");
    // A pad that is not learned, and the same pad of another device, play.
    entry
        .inject_from("Pedal".into(), vec![0x99, 60, 90])
        .unwrap();
    entry
        .inject_from("Keys".into(), vec![0x99, 36, 90])
        .unwrap();
    let heard: Vec<u8> = entry.take().unwrap().iter().map(|n| n.pitch).collect();
    assert_eq!(heard, [60, 36]);
}
