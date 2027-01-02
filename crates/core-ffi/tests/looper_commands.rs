//! The looper's commands in the core (looper plan Task 10): the changes to
//! the song by their registry names, and what Co-Producer's sheet says.
//! Offline, on the fixture song, whose looper has a loop of three layers.

mod common;

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::PlannedRow;
use vizdaw_ffi::co_producer_fixture::{self, Fixture, flag, int, text};
use vizdaw_ffi::control::ControlArg;
use vizdaw_ffi::looper::{LoopOutputRow, LooperRow};
use vizdaw_ffi::mixer::StripKindRow;
use vizdaw_ffi::{Session, VizError};

use core_control::registry::ArgValue;
use core_dsp::looper::{LoopId, LoopState, Press};
use core_model::looper::{LoopStopAt, LoopUnit};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

type Args = Vec<(String, ArgValue)>;

fn args(slot: u64, more: &[(&str, ArgValue)]) -> Args {
    let slot = ("slot".to_owned(), ArgValue::Int(slot as i64));
    let more = more.iter().map(|(n, v)| ((*n).to_owned(), v.clone()));
    std::iter::once(slot).chain(more).collect()
}

fn words(v: &str) -> ArgValue {
    ArgValue::Text(v.into())
}

fn row(s: &Session, slot: u64) -> LooperRow {
    s.looper(slot).expect("a looper").0
}

fn message(e: VizError) -> String {
    match e {
        VizError::Model { message } | VizError::Busy { message } => message,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_looper_change_is_one_undo_step() {
    let _g = serial();
    let (s, fx) = fixture();
    let slot = fx.own_looper;
    let one = &[("loop", ArgValue::Int(1))];
    let two = ("loop", ArgValue::Int(2));
    let run = |id: &str, more: &[(&str, ArgValue)]| {
        s.looper_change(id, &args(slot, more))
            .unwrap_or_else(|e| panic!("{id}: {e:?}"))
            .undo_label
    };
    let old = row(&s, slot);
    assert_eq!((old.loops[0].layers, old.loops[0].shown), (3, 2));
    run("looper.redo_layer", one);
    assert_eq!(row(&s, slot).loops[0].shown, 3);
    let undo = run("looper.undo_layer", one);
    assert_eq!(undo.as_deref(), Some("Undo Layer"));
    assert_eq!(row(&s, slot).loops[0].shown, 2);
    for on in [true, false] {
        run("looper.reverse", one);
        run("looper.half", one);
        let now = row(&s, slot);
        assert_eq!((now.loops[0].reverse, now.loops[0].half), (on, on));
        assert!(!now.loops[1].reverse, "the other loop stays");
    }
    let six = [
        two.clone(),
        ("unit", words("beats")),
        ("count", ArgValue::Int(6)),
    ];
    run("looper.set_length", &six);
    let now = row(&s, slot);
    assert_eq!(
        (now.loops[1].unit, now.loops[1].count),
        (LoopUnit::Beats, 6)
    );
    run("looper.set_level", &[one[0].clone(), ("db", words("-3.5"))]);
    assert_eq!(row(&s, slot).loops[0].level_db, -3.5);
    for (option, value) in [
        ("take_turns", "on"),
        ("with_song", "off"),
        ("stop_at", "loop_end"),
    ] {
        let set = [("option", words(option)), ("value", words(value))];
        run("looper.set_option", &set);
    }
    let now = row(&s, slot);
    assert_eq!(
        (now.take_turns, now.with_song, now.stop_at),
        (true, false, LoopStopAt::LoopEnd)
    );
    s.undo().unwrap();
    assert_eq!(row(&s, slot).stop_at, LoopStopAt::Now, "one step each");
    assert!(row(&s, slot).take_turns);
    // As it is already: no step.
    run("looper.set_level", &[one[0].clone(), ("db", words("-3.5"))]);
    s.undo().unwrap();
    assert!(row(&s, slot).with_song, "the step before is undone");
}

#[test]
fn a_looper_change_that_cannot_be_says_why() {
    let _g = serial();
    let (s, fx) = fixture();
    let slot = fx.own_looper;
    let says = |id: &str, slot: u64, loop_: i64, more: &[(&str, ArgValue)]| {
        let mut all = vec![("loop", ArgValue::Int(loop_))];
        all.extend_from_slice(more);
        message(s.looper_change(id, &args(slot, &all)).unwrap_err())
    };
    let before = s.debug_document_json();
    assert_eq!(
        says("looper.undo_layer", slot, 2, &[]),
        "Loop 2 has no layer to undo."
    );
    assert_eq!(
        says("looper.redo_layer", slot, 2, &[]),
        "Loop 2 has no layer to redo."
    );
    let bars = [("unit", words("bars")), ("count", ArgValue::Int(4))];
    assert!(says("looper.set_length", slot, 1, &bars).contains("clear the loop"));
    assert!(says("looper.reverse", slot, 3, &[]).contains("`loop`"));
    assert!(says("looper.reverse", fx.own_builtin, 1, &[]).contains("no looper"));
    assert!(says("looper.reverse", u64::MAX / 2, 1, &[]).contains("no looper"));
    assert!(says("looper.set_level", slot, 1, &[("db", words("13"))]).contains("`db`"));
    assert_eq!(s.debug_document_json(), before, "nothing changed");
}

#[test]
fn the_sheet_says_what_a_looper_does() {
    let _g = serial();
    let (s, fx) = fixture();
    let slot = || int("slot", fx.own_looper);
    let first = || int("loop", 1);
    let cases: Vec<(&str, Vec<ControlArg>, &str, bool)> = vec![
        (
            "looper.loop_1",
            vec![slot()],
            "insert Looper Loop 1 pressed: it plays, records a layer or keeps the one being recorded; a recording on the other loop ends and is kept",
            true,
        ),
        (
            "looper.loop_2",
            vec![slot()],
            "insert Looper Loop 2 pressed: it starts, ends or cancels a recording, or plays one just made; a recording on the other loop ends and is kept",
            true,
        ),
        (
            "looper.stop",
            vec![slot()],
            "insert Looper stops both loops; a first recording under way is kept, a layer being added is dropped",
            true,
        ),
        (
            "looper.clear",
            vec![slot(), first()],
            "insert Looper Loop 1 cleared",
            true,
        ),
        (
            "looper.clear_all",
            vec![slot()],
            "insert Looper both loops cleared",
            true,
        ),
        // Its own looper: a setting needs no yes.
        (
            "looper.set_level",
            vec![slot(), first(), text("db", "-3.5")],
            "insert Looper Loop 1 level 0.0 dB → −3.5 dB",
            false,
        ),
    ];
    let before = s.debug_document_json();
    for (id, args, change, asks) in cases {
        let plan = vec![PlannedRow {
            id: id.into(),
            args,
        }];
        let p = s
            .co_producer_preview(plan)
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        let said: Vec<_> = p.items.iter().map(|i| i.change.as_str()).collect();
        assert_eq!(said, [change], "{id}");
        assert_eq!(p.items[0].thing, "Strip Fixture Loops (Co-Producer)");
        assert_eq!(p.items[0].composers_work, asks, "{id}");
        s.co_producer_forget(p.token);
    }
    assert_eq!(s.debug_document_json(), before, "a preview runs nothing");
    let plan = vec![PlannedRow {
        id: "looper.stop".into(),
        args: vec![int("slot", fx.own_builtin)],
    }];
    let e = message(s.co_producer_preview(plan).unwrap_err());
    assert!(e.contains("names no looper"), "{e}");
}

/// In Take Turns a press also stops the other loop.
#[test]
fn the_sheet_says_what_a_press_does_to_the_other_loop() {
    use core_model::command::LooperCmd;
    use core_model::ids::PluginInstanceId;
    use core_model::looper::LoopStopAt;
    let _g = serial();
    let (s, fx) = fixture();
    let said = |id: &str| {
        let plan = vec![PlannedRow {
            id: id.into(),
            args: vec![int("slot", fx.own_looper)],
        }];
        let p = s.co_producer_preview(plan).unwrap();
        s.co_producer_forget(p.token);
        p.items[0].change.clone()
    };
    for take_turns in [false, true] {
        s.looper_edit(LooperCmd::SetOptions {
            slot: PluginInstanceId(fx.own_looper),
            take_turns,
            stop_at: LoopStopAt::LoopEnd,
            with_song: true,
        })
        .unwrap();
        for id in ["looper.loop_1", "looper.loop_2"] {
            let said = said(id);
            let end = if take_turns {
                "; a recording on the other loop ends and is kept, and the other loop stops"
            } else {
                "; a recording on the other loop ends and is kept"
            };
            assert!(said.ends_with(end), "{said}");
        }
    }
}

/// To Track adds, so it needs no yes; the preview says what comes, and where.
#[test]
fn the_preview_of_to_track_says_what_is_made() {
    use core_model::time::PPQ;
    use vizdaw_ffi::{EditCommand, SequenceEdit};
    let _g = serial();
    let (s, fx) = fixture();
    let told = |loop_: u64, split: Option<bool>| {
        let mut args = vec![int("slot", fx.own_looper), int("loop", loop_)];
        args.extend(split.map(|on| flag("split", on)));
        s.co_producer_preview(vec![PlannedRow {
            id: "looper.to_track".into(),
            args,
        }])
        .map(|p| {
            assert!(!p.needs_yes);
            s.co_producer_forget(p.token);
            let line = |i: &vizdaw_ffi::co_producer::ChangeItemRow| {
                assert!(!i.composers_work);
                format!("{}: {}", i.thing, i.change)
            };
            p.items.iter().map(line).collect::<Vec<_>>()
        })
    };
    let before = s.debug_document_json();
    let rows = s.snapshot().unwrap().sequences;
    let seq = rows.iter().find(|r| r.top_level).unwrap().id;
    let doc = core_model::file::from_json(&before).unwrap();
    let lanes = &doc.sequence(core_model::ids::SeqId(seq)).unwrap().lanes;
    let last = lanes.last().unwrap().name.clone();
    s.locate(4 * PPQ + 10).unwrap();
    let ends = "then Loop 1 of the looper stops and is kept";
    assert_eq!(
        told(1, None).unwrap(),
        [format!(
            "Track \"Loop 1\": added below \"{last}\", one copy at 2.1.0; {ends}"
        )]
    );
    let two = told(1, Some(true)).unwrap();
    assert!(two.len() > 1, "{two:?}");
    assert!(
        two[0].starts_with("Track \"Loop 1 layer 1\": added below"),
        "{two:?}"
    );
    assert!(
        two[1].starts_with("Track \"Loop 1 layer 2\": added below"),
        "{two:?}"
    );
    assert!(two[1].contains("below \"Loop 1 layer 1\""), "{two:?}");
    assert_eq!(message(told(2, None).unwrap_err()), "Loop 2 is empty.");
    assert_eq!(s.debug_document_json(), before, "a preview runs nothing");
    // The song's loop range is filled.
    let range = vizdaw_ffi::selection::TickRange {
        start: 0,
        end: 400 * PPQ,
    };
    let edit = SequenceEdit::SetLoopRange {
        seq,
        range: Some(range),
    };
    s.edit(EditCommand::Sequence { edit }, None).unwrap();
    s.set_loop(true).unwrap();
    let line = told(1, None).unwrap().remove(0);
    assert!(line.contains(" copies from 1.1.0 to 101.1.0;"), "{line}");
}

/// The layers are the composer's, whoever made the looper's strip: a change
/// to which of them sound, or to how they play, needs a yes.
#[test]
fn a_change_to_recorded_layers_asks_on_co_producers_own_strip() {
    use core_model::command::{LooperCmd, NewLoop, NewMedia};
    use core_model::ids::{PluginInstanceId, SeqId};
    let _g = serial();
    let (s, fx) = fixture();
    let slot = fx.own_looper;
    let asks = |id: &str, more: Vec<ControlArg>| {
        let mut args = vec![int("slot", slot)];
        args.extend(more);
        let plan = vec![PlannedRow {
            id: id.into(),
            args,
        }];
        let p = s
            .co_producer_preview(plan)
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert_eq!(p.items.len(), 1, "{id}: {:?}", p.items);
        assert_eq!(p.items[0].thing, "Strip Fixture Loops (Co-Producer)");
        assert_eq!(p.needs_yes, p.items[0].composers_work, "{id}");
        s.co_producer_forget(p.token);
        p.needs_yes
    };
    let two = || int("loop", 2);
    // Nothing is recorded on Loop 2: these are settings only.
    for id in ["looper.reverse", "looper.half"] {
        assert!(!asks(id, vec![two()]), "{id} on an empty loop");
    }
    // The composer records three layers there by hand, and undoes one.
    let media = s.media().unwrap();
    let like = media.iter().find(|m| m.name == "Loop 1").expect("a layer");
    let file = std::path::PathBuf::from(s.media_file(like.id).unwrap());
    for n in 1..=3 {
        let name = format!("By Hand {n}.wav");
        std::fs::copy(&file, file.with_file_name(&name)).unwrap();
        s.looper_edit(LooperCmd::AddLayer {
            slot: PluginInstanceId(slot),
            seq: SeqId(s.snapshot().unwrap().sequences[0].id),
            loop_: 1,
            media: NewMedia {
                path: format!("Media/{name}"),
                sample_rate: like.sample_rate,
                channels: 1,
                length_frames: like.frames,
                content_hash: format!("by-hand-{n}"),
                name: format!("By hand {n}"),
            },
            row: NewLoop {
                unit: Default::default(),
                count: 0,
                beats: None,
                frames_exact: like.frames as f64,
                rate: f64::from(like.sample_rate),
                bpm: 120.0,
                beats_per_bar: 4,
                offset_beats: 0.0,
                on: false,
                speed: 1.0,
                reversed: false,
            },
        })
        .unwrap();
    }
    s.looper_change(
        "looper.undo_layer",
        &args(slot, &[("loop", ArgValue::Int(2))]),
    )
    .unwrap();
    let now = row(&s, slot);
    assert_eq!((now.loops[1].layers, now.loops[1].shown), (3, 2));
    for id in [
        "looper.undo_layer",
        "looper.redo_layer",
        "looper.reverse",
        "looper.half",
    ] {
        assert!(asks(id, vec![two()]), "{id}");
    }
    assert!(!asks("looper.set_level", vec![two(), text("db", "-3.5")]));
    let option = vec![text("option", "take_turns"), text("value", "on")];
    assert!(!asks("looper.set_option", option));
}

/// The app opens an edit for a level that is dragged.
#[test]
fn a_dragged_level_is_one_undo_step() {
    let _g = serial();
    let (s, fx) = fixture();
    let slot = fx.own_looper;
    let to = |db: &str| {
        let all = args(slot, &[("loop", ArgValue::Int(1)), ("db", words(db))]);
        s.looper_change("looper.set_level", &all).unwrap();
    };
    s.begin_edit("Change Looper".into()).unwrap();
    for db in ["-1.0", "-2.0", "-3.0", "-3.0"] {
        to(db);
    }
    let undo = s.end_edit().unwrap().undo_label;
    assert_eq!(undo.as_deref(), Some("Change Looper"));
    assert_eq!(row(&s, slot).loops[0].level_db, -3.0);
    // One that ends where it began is no step.
    s.begin_edit("Change Looper".into()).unwrap();
    to("-3.0");
    s.end_edit().unwrap();
    s.undo().unwrap();
    assert_eq!(row(&s, slot).loops[0].level_db, 0.0);
}

// ---- A loop's output ----

/// The strip named `name`.
fn strip(s: &Session, name: &str) -> u64 {
    let strips = s.mixer().unwrap().strips;
    let found = strips.iter().find(|x| x.name == name);
    found.unwrap_or_else(|| panic!("no strip {name}")).id
}

fn master(s: &Session) -> u64 {
    let strips = s.mixer().unwrap().strips;
    let found = strips.iter().find(|x| x.kind == StripKindRow::Master);
    found.unwrap().id
}

fn bus(s: &Session, name: &str) -> u64 {
    s.add_bus(name.into()).unwrap();
    strip(s, name)
}

/// A looper added at the end of `strip`; its slot.
fn looper_on(s: &Session, strip: u64) -> u64 {
    let looper = core_host::builtin::looper::looper_ref();
    s.add_insert(strip, None, (&looper).into()).unwrap();
    let strips = s.mixer().unwrap().strips;
    let on = strips.iter().find(|x| x.id == strip).unwrap();
    on.inserts.last().unwrap().id
}

fn to_args(slot: u64, loop_: i64, to: &str, bus: Option<u64>) -> Args {
    let mut more = vec![("loop", ArgValue::Int(loop_)), ("to", words(to))];
    more.extend(bus.map(|b| ("bus", ArgValue::Int(b as i64))));
    args(slot, &more)
}

fn outputs(s: &Session, slot: u64) -> [LoopOutputRow; 2] {
    row(s, slot).loops.map(|l| l.output)
}

fn undo_label(s: &Session) -> Option<String> {
    s.snapshot().unwrap().undo_label
}

/// Idles until loop `id` is in state `want`.
fn wait(s: &Session, slot: u64, id: LoopId, want: LoopState) {
    let until = std::time::Instant::now() + common::wait_limit();
    let i = usize::from(id == LoopId::Two);
    loop {
        s.idle().unwrap();
        let view = s.looper_now(slot).unwrap().view;
        if view.loops[i].state == want && !view.loading[i] {
            return;
        }
        assert!(
            std::time::Instant::now() < until,
            "{want:?}: {:?}",
            view.loops[i]
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Presses loop `id`'s button, again while the looper or the loop loads.
fn press(s: &Session, slot: u64, id: LoopId) {
    let until = std::time::Instant::now() + common::wait_limit();
    while let Err(e) = s.looper_press(slot, Press::Loop(id), 0) {
        let passes = [
            "The looper is not ready yet.",
            "The loop is still loading.",
            "The song's plug-ins are still loading.",
        ];
        let busy = matches!(&e, VizError::Busy { message } if passes.contains(&&**message));
        assert!(busy && std::time::Instant::now() < until, "{e:?}");
        eprintln!("{id:?} pressed: {e:?}");
        s.idle().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn an_output_is_one_step() {
    let _g = serial();
    let (s, fx) = fixture();
    let slot = fx.own_looper;
    let echo = bus(&s, "Echo");
    let set = |loop_, to: &str, bus| {
        let all = to_args(slot, loop_, to, bus);
        s.looper_change("looper.set_output", &all).unwrap()
    };
    let (channel, on_echo) = (LoopOutputRow::Channel, LoopOutputRow::Bus(echo));
    assert_eq!(outputs(&s, slot), [channel; 2]);
    // As it is already: no step.
    let before = s.snapshot().unwrap().version;
    assert_eq!(set(1, "channel", None).version, before);
    assert_eq!(undo_label(&s).as_deref(), Some("Add Bus"));
    let snap = set(1, "bus", Some(echo));
    assert_eq!(snap.undo_label.as_deref(), Some("Change Looper"));
    assert_eq!(outputs(&s, slot), [on_echo, channel]);
    assert_eq!(set(1, "bus", Some(echo)).version, snap.version);
    set(2, "master", None);
    assert_eq!(outputs(&s, slot), [on_echo, LoopOutputRow::Master]);
    s.undo().unwrap();
    assert_eq!(outputs(&s, slot), [on_echo, channel]);
    s.undo().unwrap();
    assert_eq!(outputs(&s, slot), [channel; 2]);
    assert_eq!(undo_label(&s).as_deref(), Some("Add Bus"));

    // While one loop plays, and the other records.
    let press = |id| press(&s, slot, id);
    wait(&s, slot, LoopId::One, LoopState::Stopped);
    press(LoopId::One);
    wait(&s, slot, LoopId::One, LoopState::Playing);
    set(1, "bus", Some(echo));
    s.idle().unwrap();
    let state = |i: usize| s.looper_now(slot).unwrap().view.loops[i].state;
    assert_eq!(state(0), LoopState::Playing, "it plays on");
    s.undo().unwrap();
    assert_eq!(outputs(&s, slot), [channel; 2], "one step");
    press(LoopId::Two);
    wait(&s, slot, LoopId::Two, LoopState::Recording);
    let snap = set(2, "bus", Some(echo));
    assert_eq!(snap.undo_label.as_deref(), Some("Change Looper"));
    assert_eq!(outputs(&s, slot), [channel, on_echo]);
    s.idle().unwrap();
    assert_eq!(state(1), LoopState::Recording, "it records on");
    s.close().unwrap();
}

#[test]
fn an_output_that_feeds_back_says_why() {
    let _g = serial();
    let (s, fx) = fixture();
    let slot = fx.own_looper;
    let loops = strip(&s, "Fixture Loops (Co-Producer)");
    let drums = bus(&s, "Drums");
    s.set_output(drums, Some(loops)).unwrap();
    let on_master = looper_on(&s, master(&s));
    let before = s.debug_document_json();
    let says = |slot, to: &str, bus| {
        let all = to_args(slot, 1, to, bus);
        message(s.looper_change("looper.set_output", &all).unwrap_err())
    };
    assert_eq!(
        says(slot, "bus", Some(drums)),
        "Drums feeds this channel, so a loop here cannot go to it."
    );
    let none = "On Master, a loop has no other output.";
    assert_eq!(says(on_master, "master", None), none);
    assert_eq!(says(on_master, "bus", Some(drums)), none);
    assert_eq!(
        says(slot, "bus", Some(loops)),
        "A loop cannot go to the channel it is on."
    );
    // A strip that is no bus, and none at all.
    for id in [fx.composers_strip, u64::MAX / 2] {
        assert!(says(slot, "bus", Some(id)).contains("`bus` names no bus"));
    }
    assert!(says(slot, "bus", None).contains("`bus`"));
    assert!(says(slot, "master", Some(drums)).contains("`bus`"));
    assert!(says(slot, "speakers", None).contains("`to`"));
    assert_eq!(s.debug_document_json(), before, "nothing changed");
    // Staying on the channel is no error on Master.
    let stay = to_args(on_master, 1, "channel", None);
    s.looper_change("looper.set_output", &stay).unwrap();
    assert_eq!(s.debug_document_json(), before);
    s.close().unwrap();
}

#[test]
fn new_bus_for_a_loop_is_one_step() {
    let _g = serial();
    let (s, fx) = fixture();
    let slot = fx.own_looper;
    // The setting as it is now counts, not as it was at the last edit.
    vizdaw_ffi::set_new_channel_eq(false);
    bus(&s, "Plain");
    vizdaw_ffi::set_new_channel_eq(true);
    let label = undo_label(&s);
    let snap = s.new_bus_for_loop(slot, 1, " Echo ".into()).unwrap();
    assert_eq!(snap.undo_label.as_deref(), Some("New Bus"));
    let echo = strip(&s, "Echo");
    let strips = s.mixer().unwrap().strips;
    let made = strips.iter().find(|x| x.id == echo).unwrap();
    assert_eq!(made.kind, StripKindRow::Bus);
    let eq = made.eq.as_ref().map(|e| e.plugin.name.as_str());
    assert_eq!(eq, Some("Channel EQ"));
    let channel = LoopOutputRow::Channel;
    assert_eq!(outputs(&s, slot), [channel, LoopOutputRow::Bus(echo)]);
    s.undo().unwrap();
    assert_eq!(outputs(&s, slot), [channel; 2]);
    assert!(!s.mixer().unwrap().strips.iter().any(|x| x.id == echo));
    assert_eq!(undo_label(&s), label);

    let on_master = looper_on(&s, master(&s));
    let before = (s.debug_document_json(), undo_label(&s));
    let refused = |slot, loop_, name: &str| {
        message(s.new_bus_for_loop(slot, loop_, name.into()).unwrap_err())
    };
    assert_eq!(refused(slot, 0, "  "), "A bus needs a name.");
    assert_eq!(
        refused(on_master, 0, "Echo"),
        "On Master, a loop has no other output."
    );
    assert!(refused(slot, 2, "Echo").contains("1 or 2"));
    assert!(refused(fx.own_builtin, 0, "Echo").contains("no looper"));
    s.begin_edit("Drag".into()).unwrap();
    let e = s.new_bus_for_loop(slot, 0, "Echo".into()).unwrap_err();
    assert!(matches!(e, VizError::Busy { .. }), "{e:?}");
    s.end_edit().unwrap();
    assert_eq!((s.debug_document_json(), undo_label(&s)), before);
    s.close().unwrap();
}

/// Runs `make` as Co-Producer.
fn as_co_producer(s: &Session, make: impl FnOnce()) {
    s.co_producer_begin("loop outputs".into()).unwrap();
    s.co_producer_enter("2026-12-31 12-00".into()).unwrap();
    make();
    s.co_producer_leave();
    s.co_producer_end().unwrap();
}

#[test]
fn co_producer_asks_for_a_loops_output() {
    let _g = serial();
    let (s, fx) = fixture();
    let own = fx.own_looper;
    as_co_producer(&s, || {
        s.add_bus("Echo".into()).unwrap();
    });
    let strips = s.mixer().unwrap().strips;
    let echo = strips.iter().find(|x| x.name.starts_with("Echo")).unwrap();
    let (echo, echo_name) = (echo.id, echo.name.clone());
    let hall = bus(&s, "Hall");
    let yours = looper_on(&s, fx.composers_strip);
    let preview = |slot, to: &str, bus: Option<u64>| {
        let mut args = vec![int("slot", slot), int("loop", 1), text("to", to)];
        args.extend(bus.map(|b| int("bus", b)));
        let plan = vec![PlannedRow {
            id: "looper.set_output".into(),
            args,
        }];
        let p = s.co_producer_preview(plan).unwrap();
        s.co_producer_forget(p.token);
        assert_eq!(p.items.len(), 1, "{:?}", p.items);
        assert_eq!(p.needs_yes, p.items[0].composers_work);
        (p.items[0].change.clone(), p.needs_yes)
    };
    let said = |to: &str| format!("insert Looper Loop 1 output This channel → {to}");
    assert_eq!(preview(own, "bus", Some(echo)), (said(&echo_name), false));
    assert!(!preview(own, "master", None).1);
    // Your looper, wherever its loop goes.
    assert_eq!(preview(yours, "bus", Some(echo)), (said(&echo_name), true));
    assert!(preview(yours, "master", None).1);
    // Its looper, into your bus, and out of it again.
    assert_eq!(preview(own, "bus", Some(hall)), (said("Hall"), true));
    s.looper_change("looper.set_output", &to_args(own, 1, "bus", Some(hall)))
        .unwrap();
    assert!(preview(own, "channel", None).1);
    // Nor does the looper leave with it unasked.
    for (id, more) in [
        ("mixer.remove_insert", vec![]),
        (
            "mixer.replace_insert",
            vec![text("plugin", "builtin:channel-eq")],
        ),
    ] {
        let mut args = vec![int("slot", own)];
        args.extend(more);
        let plan = vec![PlannedRow {
            id: id.into(),
            args,
        }];
        let p = s.co_producer_preview(plan).unwrap();
        let on_strip = p.items.iter().find(|i| i.thing.starts_with("Strip "));
        assert!(on_strip.unwrap().composers_work, "{id}: {:?}", p.items);
        s.co_producer_forget(p.token);
    }
    s.close().unwrap();
}
