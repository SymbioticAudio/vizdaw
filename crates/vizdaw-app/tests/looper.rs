//! The looper's commands in the app (looper plan Task 10): the active
//! looper and its loop pressed last, which a key or a pedal acts on; the
//! time a press counts from; a level's drag as one undo step.

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use core_control::registry::ArgValue;
use core_dsp::looper::{LoopId, LoopState, Press};
use core_model::ids::{LaneId, PluginInstanceId};
use support::{FakeSession, mixer_fake, slot_row};
use vizdaw_app::looper::{self, Action, ActiveLooper, LOOPER_FAILED, LoopView, LooperCommand};
use vizdaw_app::plugin_window::PluginWindowModel;
use vizdaw_app::surface_relay::{RelayStep, SurfaceCommand};
use vizdaw_app::testing::JobScript;
use vizdaw_app::{DocumentModel, commands};
use vizdaw_ffi::looper::{LoopOutputChoice, LoopOutputRow, LooperRow, LooperView, ToTrackReport};
use vizdaw_ffi::snapshot::{PluginFormatTag, PluginRefRow};
use vizdaw_ffi::surfaces::SurfaceEventRow;
use vizdaw_ffi::{JobKindRow, VizError};

/// A song whose first strips have the loopers `slots`, one on each.
fn song(slots: &[u64]) -> (Arc<FakeSession>, DocumentModel) {
    let f = mixer_fake();
    put(&f, slots);
    let f = Arc::new(f);
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

fn put(f: &FakeSession, slots: &[u64]) {
    f.edit_mixer(|m| {
        for (i, strip) in m.strips.iter_mut().enumerate() {
            strip.inserts = slots
                .get(i)
                .map(|id| {
                    let mut slot = slot_row(*id, "Looper");
                    slot.plugin.format = PluginFormatTag::Builtin;
                    slot.plugin.id = "looper".into();
                    slot
                })
                .into_iter()
                .collect();
        }
    });
}

/// A key's command: what it did in the core, and what the status line says
/// if it was refused.
fn key(id: &str, f: &FakeSession, m: &mut DocumentModel) -> Result<Vec<String>, String> {
    f.clear_calls();
    m.set_status(None);
    match commands::perform_from_menu_in(id, m, None) {
        Ok(_) => Ok(looped(f)),
        Err(e) => {
            assert_eq!(m.status(), Some(e.message.as_str()), "{id}");
            assert!(m.alert.is_none(), "{id}");
            Err(e.message)
        }
    }
}

/// What the looper was asked, and the edits opened and closed for it.
fn looped(f: &FakeSession) -> Vec<String> {
    let ours = |c: &String| c.starts_with("looper.") || c.contains("_edit");
    f.calls().into_iter().filter(ours).collect()
}

fn panel(slot: u64, action: Action, m: &mut DocumentModel) {
    looper::run(&looper::command(slot, action, Instant::now()), m);
}

#[test]
fn the_active_looper_is_the_last_touched_or_the_only_one() {
    let [a, b] = [PluginInstanceId(10), PluginInstanceId(20)];
    let mut active = ActiveLooper::default();
    assert_eq!(active.resolve(&[]), None);
    assert_eq!(active.resolve(&[a]), Some(a), "the only one");
    assert_eq!(active.resolve(&[a, b]), None, "two, none touched");
    active.touch(b);
    assert_eq!(active.resolve(&[a, b]), Some(b));
    assert_eq!(active.resolve(&[a]), Some(a), "the touched one is gone");

    let (f, mut m) = song(&[10, 20]);
    let choose = Err("Choose a looper first".to_owned());
    assert_eq!(key("looper.loop_1", &f, &mut m), choose);
    assert!(looped(&f).is_empty());
    // A control of its panel makes a looper the active one.
    panel(20, Action::TakeTurns(true), &mut m);
    let got = key("looper.loop_1", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.loop_1 slot=20".to_owned()]));
    panel(10, Action::Loop(LoopId::Two), &mut m);
    let got = key("looper.stop", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.stop slot=10".to_owned()]));
    // Only that one shows the frame.
    assert_eq!(m.armed_loop(10), Some(LoopId::Two));
    assert_eq!(m.armed_loop(20), None);

    // With none there is none to choose.
    let (f, mut m) = song(&[]);
    let none = Err("The song has no looper.".to_owned());
    assert_eq!(key("looper.stop", &f, &mut m), none);
}

#[test]
fn a_looper_added_or_removed_is_seen() {
    let (f, mut m) = song(&[10, 20]);
    panel(20, Action::Stop, &mut m);
    put(&f, &[10, 30]);
    m.undo();
    let choose = Err("Choose a looper first".to_owned());
    assert_eq!(key("looper.stop", &f, &mut m), choose);
    put(&f, &[30]);
    m.undo();
    let got = key("looper.stop", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.stop slot=30".to_owned()]));
}

/// A looper picked for a strip's EQ slot is one as any other.
#[test]
fn a_looper_in_the_eq_slot_is_found() {
    let (f, mut m) = song(&[10]);
    f.edit_mixer(|m| {
        let strip = &mut m.strips[0];
        strip.eq = strip.inserts.pop();
    });
    m.undo();
    let got = key("looper.loop_1", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.loop_1 slot=10".to_owned()]));
}

#[test]
fn layer_commands_use_the_last_pressed_loop() {
    let (f, mut m) = song(&[10, 20]);
    let one = |id: &str| vec![format!("{id} slot=10 loop=1")];
    let two = |id: &str| vec![format!("{id} slot=10 loop=2")];
    const LAYER: [&str; 5] = [
        "looper.undo_layer",
        "looper.redo_layer",
        "looper.reverse",
        "looper.half",
        "looper.clear",
    ];
    // Until a loop is pressed it is Loop 1, which the frame shows.
    panel(10, Action::Stop, &mut m);
    assert_eq!(m.armed_loop(10), Some(LoopId::One));
    for id in LAYER {
        assert_eq!(key(id, &f, &mut m), Ok(one(id)));
    }
    key("looper.loop_2", &f, &mut m).unwrap();
    for id in LAYER {
        assert_eq!(key(id, &f, &mut m), Ok(two(id)));
    }
    // Another control of the first loop is no press of it.
    panel(10, Action::Reverse(LoopId::One), &mut m);
    assert_eq!(key("looper.half", &f, &mut m), Ok(two("looper.half")));
    // Each looper has its own.
    panel(20, Action::Loop(LoopId::One), &mut m);
    let got = key("looper.half", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.half slot=20 loop=1".to_owned()]));
    panel(10, Action::Stop, &mut m);
    assert_eq!(key("looper.half", &f, &mut m), Ok(two("looper.half")));
    // Both loops: no loop is named.
    let got = key("looper.clear_all", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.clear_all slot=10".to_owned()]));
}

#[test]
fn a_press_refused_is_not_the_last_press() {
    let (f, mut m) = song(&[10]);
    key("looper.loop_1", &f, &mut m).unwrap();
    f.fail_next(
        "looper_press",
        VizError::Busy {
            message: "The loop is still loading.".into(),
        },
    );
    let got = key("looper.loop_2", &f, &mut m);
    assert_eq!(got, Err("The loop is still loading.".into()));
    assert_eq!(m.armed_loop(10), Some(LoopId::One));
}

/// The steps the window gets for a learned command whose message came at
/// `host`, as the window's surface tick makes them.
fn learned(id: &str, host: Option<u64>, f: &FakeSession, m: &mut DocumentModel) -> SurfaceCommand {
    f.push_surface_events(vec![SurfaceEventRow::Command {
        id: id.into(),
        programmatic: false,
        host_time_ns: host,
    }]);
    assert!(m.surface_tick(Instant::now()));
    let steps = m.take_surface_steps();
    assert_eq!(
        steps,
        [RelayStep::Command {
            id: id.into(),
            programmatic: false,
            host_time_ns: host
        }]
    );
    let step = steps.into_iter().next().unwrap();
    m.apply_surface_step(step).expect("a command")
}

#[test]
fn a_press_carries_the_midi_time_not_the_tick() {
    let (f, mut m) = song(&[10]);
    // The message came a quarter of a second before the app got to it.
    let came = vizdaw_ffi::clock::now_ns() - 250_000_000;
    let c = learned("looper.loop_1", Some(came), &f, &mut m);
    std::thread::sleep(Duration::from_millis(5));
    looper::run_key(&c.id, c.host_time_ns, &mut m).unwrap();
    assert_eq!(
        f.looper_presses(),
        [(10, Press::Loop(LoopId::One), came)],
        "the message's time, to the nanosecond"
    );
    // One that has no time of its own counts from now, which is 0.
    let c = learned("looper.stop", None, &f, &mut m);
    looper::run_key(&c.id, c.host_time_ns, &mut m).unwrap();
    assert_eq!(f.looper_presses()[1..], [(10, Press::Stop, 0)]);
}

#[test]
fn a_panels_press_counts_from_the_mouse_down() {
    let (f, mut m) = song(&[10]);
    let down = Instant::now();
    let clock = vizdaw_ffi::clock::now_ns();
    std::thread::sleep(Duration::from_millis(60));
    looper::run(
        &looper::command(10, Action::Loop(LoopId::Two), down),
        &mut m,
    );
    let (_, press, at) = f.looper_presses()[0];
    assert_eq!(press, Press::Loop(LoopId::Two));
    let off = at.abs_diff(clock);
    assert!(off < 20_000_000, "{off} ns from the mouse-down");
}

#[test]
fn every_panel_command_reaches_the_core() {
    use Action::*;
    use core_model::looper::{LoopStopAt, LoopUnit};
    let (one, two) = (LoopId::One, LoopId::Two);
    let (f, mut m) = song(&[10]);
    let length = SetLength {
        loop_: two,
        unit: LoopUnit::Bars,
        count: 4,
    };
    let output = |to| SetOutput { loop_: two, to };
    for (action, want) in [
        (Loop(one), "looper.loop_1 slot=10"),
        (Stop, "looper.stop slot=10"),
        (Clear(two), "looper.clear slot=10 loop=2"),
        (ClearAll, "looper.clear_all slot=10"),
        (UndoLayer(one), "looper.undo_layer slot=10 loop=1"),
        (length, "looper.set_length slot=10 loop=2 unit=bars count=4"),
        (
            StopAt(LoopStopAt::LoopEnd),
            "looper.set_option slot=10 option=stop_at value=loop_end",
        ),
        (
            output(LoopOutputRow::Channel),
            "looper.set_output slot=10 loop=2 to=channel",
        ),
        (
            output(LoopOutputRow::Master),
            "looper.set_output slot=10 loop=2 to=master",
        ),
        (
            output(LoopOutputRow::Bus(5)),
            "looper.set_output slot=10 loop=2 to=bus bus=5",
        ),
    ] {
        f.clear_calls();
        panel(10, action, &mut m);
        assert_eq!(looped(&f), [want]);
        assert!(m.alert.is_none(), "{want}");
    }
}

/// To Track by panel, key and Co-Producer: one way into the core, as a job
/// whose end the status line tells.
#[test]
fn to_track_is_a_job_that_says_what_it_made() {
    let (f, mut m) = song(&[10]);
    let made = |split: bool, copies: usize, tracks: u64, effects_not_copied: bool| ToTrackReport {
        loop_: 1,
        tracks: (0..tracks).map(LaneId).collect(),
        split,
        copies,
        in_range: copies > 1,
        effects_not_copied,
        warnings: Vec::new(),
    };
    let cut = ToTrackReport {
        warnings: vec!["Loop 2 ends where the song ended.".into()],
        ..made(false, 1, 1, false)
    };
    let two = LoopId::Two;
    for (split, report, says) in [
        (false, made(false, 1, 1, false), "Loop 2 is on a new track."),
        (
            false,
            made(false, 4, 1, true),
            "Loop 2 is on a new track, 4 copies. Effects after the looper were not copied.",
        ),
        (
            true,
            made(true, 1, 3, false),
            "Loop 2 is on 3 new tracks, one for each layer.",
        ),
        (
            true,
            made(true, 4, 3, false),
            "Loop 2 is on 3 new tracks, one for each layer, 4 copies on each.",
        ),
        (
            false,
            cut,
            "Loop 2 is on a new track. Loop 2 ends where the song ended.",
        ),
    ] {
        f.clear_calls();
        m.set_status(None);
        f.set_to_track_report(report);
        f.script_job(JobScript::done().steps(&[0.5]));
        panel(10, Action::ToTrack { loop_: two, split }, &mut m);
        assert!(m.alert.is_none());
        let want = format!("looper.to_track slot=10 loop=2 split={split}");
        assert_eq!(looped(&f), [want]);
        assert_eq!(m.jobs()[0].kind, JobKindRow::LoopToTrack);
        assert_eq!(m.status(), None, "nothing is made yet");
        while !m.jobs().is_empty() {
            m.poll_jobs();
        }
        assert_eq!(m.status(), Some(says));
    }
    // A key: the loop pressed last, mixed.
    panel(10, Action::Loop(two), &mut m);
    let got = key("looper.to_track", &f, &mut m);
    let one_track = "looper.to_track slot=10 loop=2 split=false".to_owned();
    assert_eq!(got, Ok(vec![one_track]));
    // Co-Producer hears that it goes on.
    let args = [("slot".to_owned(), ArgValue::Int(10))];
    let ran = commands::run("looper.to_track", &args, &mut m).unwrap();
    assert!(ran.job.is_some());
    let said = m.looper_asked("looper.to_track", &args);
    assert_eq!(
        said,
        Some("started; the tracks come when their files are made")
    );
    // A refusal is told as any other.
    let records = VizError::Busy {
        message: "Stop recording the loop first.".into(),
    };
    f.fail_next("looper_to_track", records);
    let track = Action::ToTrack {
        loop_: LoopId::One,
        split: false,
    };
    panel(10, track, &mut m);
    let alert = m.alert.take().expect("an alert");
    assert_eq!(alert.title, LOOPER_FAILED);
    assert_eq!(alert.message, "Stop recording the loop first.");
    // So is a failure on the way.
    f.script_job(JobScript::failed("Loop 1: the loop's file is offline"));
    panel(10, track, &mut m);
    m.poll_jobs();
    let alert = m.alert.take().expect("an alert");
    assert_eq!(alert.title, "To Track Failed");
    assert_eq!(alert.message, "Loop 1: the loop's file is offline");
}

/// A pedal's press counts from its own time.
#[test]
fn a_pedals_to_track_counts_from_the_press() {
    let (f, mut m) = song(&[10]);
    looper::run_key("looper.to_track", Some(77), &mut m).unwrap();
    assert_eq!(f.to_track_times(), [77]);
}

#[test]
fn a_refused_panel_command_is_an_alert_in_the_cores_words() {
    let (f, mut m) = song(&[10]);
    let message = "Loop 1 has no layer to undo.";
    f.fail_next(
        "looper_change",
        VizError::Model {
            message: message.into(),
        },
    );
    panel(10, Action::UndoLayer(LoopId::One), &mut m);
    let alert = m.alert.take().expect("an alert");
    assert_eq!(
        (alert.title.as_str(), alert.message.as_str()),
        (LOOPER_FAILED, message)
    );
}

fn level(db: f64, more: bool) -> LooperCommand {
    let action = Action::SetLevel {
        loop_: LoopId::One,
        db,
    };
    LooperCommand {
        more,
        ..looper::command(10, action, Instant::now())
    }
}

#[test]
fn a_level_drag_is_one_undo_step() {
    let (f, mut m) = song(&[10]);
    let set = |db: &str| format!("looper.set_level slot=10 loop=1 db={db}");
    let begin = "begin_edit(Change Looper)".to_owned();
    let end = || "end_edit".to_owned();
    looper::run(&level(-1., true), &mut m);
    looper::run(&level(-2., true), &mut m);
    assert!(m.gesture_open(), "undo and other edits wait");
    looper::run(&level(-3., false), &mut m);
    assert!(!m.gesture_open());
    assert_eq!(
        looped(&f),
        [begin.clone(), set("-1.0"), set("-2.0"), set("-3.0"), end()]
    );
    // One value is a step of its own.
    f.clear_calls();
    looper::run(&level(0., false), &mut m);
    assert_eq!(looped(&f), [set("0.0")]);
    // Any other looper command ends the drag first: a pedal pressed.
    f.clear_calls();
    looper::run(&level(-1., true), &mut m);
    looper::run_key("looper.stop", None, &mut m).unwrap();
    assert!(!m.gesture_open());
    let stop = "looper.stop slot=10".to_owned();
    assert_eq!(looped(&f), [begin, set("-1.0"), end(), stop]);
}

#[test]
fn a_level_drag_that_is_lost_or_met_busy_still_ends() {
    let (f, mut m) = song(&[10]);
    looper::run(&level(-1., true), &mut m);
    // The panel went away under it.
    m.end_looper_drag();
    assert!(!m.gesture_open());
    assert_eq!(f.count("end_edit"), 1);
    // The core was busy at the mouse-up: the next tick closes it.
    looper::run(&level(-1., true), &mut m);
    let busy = || VizError::Busy {
        message: "busy".into(),
    };
    f.fail_next("end_edit", busy());
    looper::run(&level(-2., false), &mut m);
    assert!(m.gesture_open());
    m.tick();
    assert!(!m.gesture_open());
    // A move that met it is dropped, with no alert: the next one comes.
    f.fail_next("looper_change", busy());
    looper::run(&level(-1., true), &mut m);
    assert!(m.alert.is_none());
    looper::run(&level(-2., false), &mut m);
    assert!(!m.gesture_open());
}

/// Looper `slot` has a panel: two empty loops.
fn show(f: &FakeSession, slot: u64) {
    let still = LoopView {
        state: LoopState::Empty,
        on: false,
        position: 0.0,
        layers: 0,
        shown: 0,
        len_beats: None,
        frames: 0,
        bpm: 120.0,
        offset_beats: 0.0,
    };
    let view = LooperView {
        loops: [still, still],
        loading: [false; 2],
        out_of_tempo: [false; 2],
        meet_beats: None,
    };
    let row = LooperRow {
        loops: Default::default(),
        take_turns: false,
        stop_at: Default::default(),
        with_song: true,
        bpm: 120.0,
        sample_rate: 48_000.0,
        input: None,
        not_hearing: false,
        own_strip: false,
        outputs: vec![],
    };
    f.set_looper(slot, row, view.into());
}

/// The looper goes away under a drag: its window closes, and the step with
/// it, or Undo would wait for good.
#[test]
fn a_level_drag_ends_when_its_window_closes_with_the_slot_gone() {
    let (f, mut m) = song(&[10, 20]);
    show(&f, 10);
    let mut other = PluginWindowModel::new(&mut m, 20);
    let mut w = PluginWindowModel::new(&mut m, 10);
    assert!(w.looper_panel().is_some());
    looper::run(&level(-1., true), &mut m);
    put(&f, &[]);
    assert!(w.refresh(&mut m) && w.is_gone());
    assert!(w.looper_panel().is_none());
    // Another looper's window leaves the drag alone.
    other.closed(&mut m, Instant::now());
    assert!(m.gesture_open());
    w.closed(&mut m, Instant::now());
    assert!(!m.gesture_open());
    assert_eq!(f.count("end_edit"), 1);
}

#[test]
fn the_channels_command_leaves_the_active_looper() {
    // Co-Producer's change to another looper does not move the pedal.
    let (f, mut m) = song(&[10, 20]);
    panel(10, Action::Loop(LoopId::Two), &mut m);
    let args = vec![
        ("slot".to_owned(), ArgValue::Int(20)),
        ("loop".to_owned(), ArgValue::Int(1)),
    ];
    commands::run("looper.reverse", &args, &mut m).unwrap();
    commands::run("looper.loop_1", &args[..1], &mut m).unwrap();
    let got = key("looper.reverse", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.reverse slot=10 loop=2".to_owned()]));
    // Nor does its press of the other loop of the same looper.
    let mine = vec![("slot".to_owned(), ArgValue::Int(10))];
    commands::run("looper.loop_1", &mine, &mut m).unwrap();
    assert_eq!(m.armed_loop(10), Some(LoopId::Two));
    let got = key("looper.clear", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.clear slot=10 loop=2".to_owned()]));
    // Without a slot it means the active one too.
    f.clear_calls();
    commands::run("looper.stop", &[], &mut m).unwrap();
    assert_eq!(looped(&f), ["looper.stop slot=10"]);
    let bad = vec![("loop".to_owned(), ArgValue::Int(1))];
    assert!(commands::run("looper.stop", &bad, &mut m).is_err());
    // A slot that is no looper is refused before the core hears of it.
    f.clear_calls();
    let other = vec![("slot".to_owned(), ArgValue::Int(99))];
    assert!(commands::run("looper.stop", &other, &mut m).is_err());
    assert!(looped(&f).is_empty());
}

/// Looper `slot`'s loops may go to `outputs`, this channel aside.
fn may_go(f: &FakeSession, slot: u64, outputs: &[(LoopOutputRow, &str, bool)]) {
    use vizdaw_app::DocSession;
    show(f, slot);
    let (mut row, live) = f.looper(slot).unwrap();
    let channel = [(LoopOutputRow::Channel, "This channel", true)];
    let all = channel.iter().chain(outputs);
    row.outputs = all
        .map(|(to, title, allowed)| LoopOutputChoice {
            to: *to,
            title: (*title).into(),
            allowed: *allowed,
        })
        .collect();
    f.set_looper(slot, row, live);
}

#[test]
fn next_output_steps_in_menu_order() {
    let (f, mut m) = song(&[10, 20]);
    let buses = [
        (LoopOutputRow::Master, "Master", true),
        (LoopOutputRow::Bus(5), "A", true),
        // It feeds the looper's channel.
        (LoopOutputRow::Bus(6), "B", false),
        (LoopOutputRow::Bus(7), "C", true),
    ];
    may_go(&f, 10, &buses);
    may_go(&f, 20, &[]);
    const NEXT: &str = "looper.next_output";
    let set = |loop_: u8, to: &str| format!("looper.set_output slot=10 loop={loop_} to={to}");
    panel(10, Action::Stop, &mut m);
    for (to, title) in [
        ("master", "Master"),
        ("bus bus=5", "A"),
        ("bus bus=7", "C"),
        ("channel", "This channel"),
        ("master", "Master"),
    ] {
        assert_eq!(key(NEXT, &f, &mut m), Ok(vec![set(1, to)]));
        assert_eq!(m.status(), Some(format!("Loop 1 → {title}").as_str()));
    }
    // The loop pressed last, by a learned pedal.
    panel(10, Action::Loop(LoopId::Two), &mut m);
    f.clear_calls();
    let c = learned(NEXT, None, &f, &mut m);
    looper::run_key(&c.id, c.host_time_ns, &mut m).unwrap();
    assert_eq!(looped(&f), [set(2, "master")]);
    assert_eq!(m.status(), Some("Loop 2 → Master"));
    // One that Co-Producer or a script names.
    f.clear_calls();
    let args = [
        ("slot".to_owned(), ArgValue::Int(10)),
        ("loop".to_owned(), ArgValue::Int(1)),
    ];
    commands::run(NEXT, &args, &mut m).unwrap();
    assert_eq!(looped(&f), [set(1, "bus bus=5")]);
    // On Master there is no other, and nothing is asked of the core.
    panel(20, Action::Stop, &mut m);
    let none = "On Master, a loop has no other output.".to_owned();
    assert_eq!(key(NEXT, &f, &mut m), Err(none));
    assert!(looped(&f).is_empty());
    // A step the core refuses says why, and is not told as done.
    panel(10, Action::Stop, &mut m);
    let why = "The song is busy.";
    let busy = VizError::Busy {
        message: why.into(),
    };
    f.fail_next("looper_change", busy);
    assert_eq!(key(NEXT, &f, &mut m), Err(why.into()));
}

#[test]
fn co_producer_is_told_where_a_loop_goes() {
    use serde_json::json;
    let (f, mut m) = song(&[10]);
    may_go(&f, 10, &[(LoopOutputRow::Bus(5), "Echo", true)]);
    let told = |m: &DocumentModel| m.loopers_json()[0]["loops"][0]["output"].clone();
    assert_eq!(told(&m), json!({"to": "channel"}));
    key("looper.next_output", &f, &mut m).unwrap();
    assert_eq!(told(&m), json!({"to": "bus", "bus": 5, "name": "Echo"}));
}

#[test]
fn a_new_bus_for_a_loop_reaches_the_core() {
    use vizdaw_app::DocSession;
    let (f, _m) = song(&[10]);
    may_go(&f, 10, &[]);
    f.clear_calls();
    f.new_bus_for_loop(10, 1, "Echo").unwrap();
    assert_eq!(f.calls(), ["new_bus_for_loop(10,1,Echo)"]);
    let made = f.mixer().unwrap().buses.last().unwrap().clone();
    assert_eq!(made.name, "Echo");
    let row = f.looper(10).unwrap().0;
    assert_eq!(row.loops[1].output, LoopOutputRow::Bus(made.id));
}

/// The app's own session: the bus is for the loop that is named.
#[test]
fn a_new_bus_is_for_the_loop_named() {
    use vizdaw_app::DocSession;
    vizdaw_ffi::host::force_offline();
    let session = vizdaw_ffi::Session::new_empty().unwrap();
    let s: &dyn DocSession = session.as_ref();
    s.add_bus("Loops").unwrap();
    let on = s.mixer().unwrap().buses[0].id;
    let plugin = PluginRefRow {
        format: PluginFormatTag::Builtin,
        id: core_model::looper::LOOPER_ID.into(),
        name: "Looper".into(),
        vendor: String::new(),
        version: String::new(),
    };
    s.add_insert(on, None, plugin).unwrap();
    let strips = s.mixer().unwrap().strips;
    let strip = strips.iter().find(|x| x.id == on).unwrap();
    let slot = strip.inserts.last().unwrap().id;
    let snap = s.new_bus_for_loop(slot, 1, "Echo").unwrap();
    assert_eq!(snap.undo_label.as_deref(), Some("New Bus"));
    let buses = s.mixer().unwrap().buses;
    let echo = buses.iter().find(|b| b.name == "Echo").unwrap().id;
    let outputs = s.looper(slot).unwrap().0.loops.map(|l| l.output);
    assert_eq!(outputs, [LoopOutputRow::Channel, LoopOutputRow::Bus(echo)]);
    session.close().unwrap();
}

#[test]
fn next_output_waits_for_an_open_drag() {
    let (f, mut m) = song(&[10]);
    may_go(&f, 10, &[(LoopOutputRow::Master, "Master", true)]);
    const NEXT: &str = "looper.next_output";
    let drag = || Err("Finish the drag first.".to_owned());
    // A drag in the editor.
    assert!(m.begin_gesture("Move Block", vec![(3, 31)]));
    assert_eq!(key(NEXT, &f, &mut m), drag());
    assert!(looped(&f).iter().all(|c| !c.contains("set_output")));
    assert!(m.cancel_gesture());
    // A level's, whose end the core was too busy to take.
    looper::run(&level(-1., true), &mut m);
    let busy = || VizError::Busy {
        message: "busy".into(),
    };
    f.fail_next("end_edit", busy());
    assert_eq!(key(NEXT, &f, &mut m), drag());
    assert!(looped(&f).iter().all(|c| !c.contains("set_output")));
    let set = "looper.set_output slot=10 loop=1 to=master".to_owned();
    assert!(key(NEXT, &f, &mut m).unwrap().contains(&set));
}

/// From the panel: one call to the core, with the name that the Send menu
/// would give it, and a refusal is an alert.
#[test]
fn the_panels_new_bus_is_one_call() {
    let (f, mut m) = song(&[10, 20]);
    may_go(&f, 10, &[]);
    f.clear_calls();
    panel(10, Action::NewBus(LoopId::Two), &mut m);
    let mut calls = f.calls();
    calls.retain(|c| c.contains("bus") || c.starts_with("looper."));
    assert_eq!(calls, ["new_bus_for_loop(10,1,Bus 2)"]);
    assert!(m.alert.is_none());
    // The looper is the one used last.
    let got = key("looper.stop", &f, &mut m);
    assert_eq!(got, Ok(vec!["looper.stop slot=10".to_owned()]));
    let why = "On Master, a loop has no other output.";
    let refused = VizError::Model {
        message: why.into(),
    };
    f.fail_next("new_bus_for_loop", refused);
    panel(10, Action::NewBus(LoopId::One), &mut m);
    let alert = m.alert.take().expect("an alert");
    assert_eq!(alert.title, LOOPER_FAILED);
    assert_eq!(alert.message, why);
    // Not into another edit's step.
    looper::run(&level(-1., true), &mut m);
    f.clear_calls();
    panel(10, Action::NewBus(LoopId::One), &mut m);
    let calls = f.calls();
    let ended = calls.iter().position(|c| c == "end_edit");
    let made = calls.iter().position(|c| c.starts_with("new_bus_for_loop"));
    assert!(ended.is_some() && ended < made, "{calls:?}");
}

/// While a drag in an editor holds its edit open, New Bus is refused and the
/// core is not asked.
#[test]
fn the_panels_new_bus_waits_for_an_editors_drag() {
    let (f, mut m) = song(&[10]);
    may_go(&f, 10, &[]);
    assert!(m.begin_gesture("Move", vec![]));
    f.clear_calls();
    panel(10, Action::NewBus(LoopId::One), &mut m);
    let alert = m.alert.take().expect("an alert");
    assert_eq!(alert.title, LOOPER_FAILED);
    assert!(!f.calls().iter().any(|c| c.contains("bus")));
    assert!(m.gesture_open(), "the drag goes on");
}
