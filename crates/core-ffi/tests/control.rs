//! The control channel through the FFI (control spec §4, §5.5): calls
//! reach the app as typed requests and typed results become the reply's
//! JSON. Success paths wait generously (slow CI).

use core_control::client::{CallError, Client};
use core_control::request::{Command, CrashAnswer, RecoveryAnswers};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use vizdaw_ffi::control::{request_of, result_json};
use vizdaw_ffi::{
    AlertRow, ControlCall, ControlErrorCode, ControlFailure, ControlRequest, ControlResult,
    ControlServer, CrashAnswerRow, DocFactsRow, LayoutStateRow, PaneRow, Session, UiNodeRow,
    ViewPanesRow, WaitConditionRow, WaitFactsRow, control_command_ids, control_element_check,
    control_wait_met,
};

const LONG: Duration = Duration::from_secs(20);

#[cfg(unix)]
fn private_dir() -> tempfile::TempDir {
    let d = tempfile::Builder::new()
        .prefix("vzf")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}

/// A private directory under the temporary folder: the counterpart of
/// `chmod 700`.
#[cfg(windows)]
fn private_dir() -> tempfile::TempDir {
    let d = tempfile::Builder::new().prefix("vzf").tempdir().unwrap();
    core_fsafe::make_private_dir(d.path()).unwrap();
    d
}

fn socket(d: &tempfile::TempDir) -> PathBuf {
    d.path().join("s.sock")
}

/// The next call, waiting for it (generously).
fn next(s: &ControlServer) -> ControlCall {
    let deadline = Instant::now() + LONG;
    loop {
        if let Some(c) = s.next_call().unwrap() {
            return c;
        }
        assert!(Instant::now() < deadline, "no call arrived");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Sends `cmd` from another thread; returns its outcome's handle.
fn send(
    path: &Path,
    cmd: &'static str,
    params: Value,
) -> thread::JoinHandle<Result<Value, CallError>> {
    let path = path.to_path_buf();
    thread::spawn(move || Client::connect(&path).unwrap().call(cmd, params, LONG))
}

#[test]
fn a_state_call_round_trips_as_typed_rows() {
    let d = private_dir();
    let s = ControlServer::start(socket(&d).to_string_lossy().into_owned(), 60_000).unwrap();
    let h = send(
        &socket(&d),
        "state.get",
        json!({"target": "document", "window": 9}),
    );
    let call = next(&s);
    assert!(matches!(
        call.request,
        ControlRequest::State {
            target: vizdaw_ffi::StateTargetRow::Document,
            window: Some(vizdaw_ffi::WindowRefRow::Number { number: 9 })
        }
    ));
    // The developer channel reads no peer (plan 8b Task 6).
    assert_eq!(call.peer, None);
    let session = Session::new_demo().unwrap();
    let snapshot = session.snapshot().unwrap();
    let r = ControlResult::Document {
        doc: "D1".into(),
        path: None,
        snapshot,
        selected_seq: None,
        lanes: vec![],
        markers: vec![],
        loop_range: None,
        destinations: vec![],
        read: Default::default(),
        alert: Some(AlertRow {
            title: "Play Failed".into(),
            message: "no device".into(),
        }),
    };
    assert!(s.reply(call.token, r).unwrap());
    let v = h.join().unwrap().unwrap();
    assert_eq!(v["doc"], "D1");
    let names: Vec<&str> = v["sequences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Song"), "{names:?}");
    assert_eq!(v["alert"]["title"], "Play Failed");
    assert!(!s.is_waiting(call.token));
    s.stop().unwrap();
    assert!(!socket(&d).exists());
}

#[test]
fn failures_carry_their_code_and_dialog() {
    let d = private_dir();
    let s = ControlServer::start(socket(&d).to_string_lossy().into_owned(), 60_000).unwrap();
    let h = send(&socket(&d), "command.run", json!({"id": "file.save"}));
    let call = next(&s);
    s.fail(
        call.token,
        ControlFailure {
            code: ControlErrorCode::DialogRequired,
            message: "this would open the \"Save\" dialog; pass `path` instead".into(),
            dialog: Some("Save".into()),
        },
    )
    .unwrap();
    match h.join().unwrap() {
        Err(CallError::Reply(e)) => {
            assert_eq!(e.code.as_str(), "dialog_required");
            assert_eq!(e.dialog.as_deref(), Some("Save"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_wait_that_times_out_reports_its_last_facts() {
    let d = private_dir();
    let s = ControlServer::start(socket(&d).to_string_lossy().into_owned(), 60_000).unwrap();
    let h = send(
        &socket(&d),
        "wait",
        json!({"condition": "playing", "timeout_ms": 50}),
    );
    let call = next(&s);
    let ControlRequest::Wait {
        condition,
        timeout_ms,
        ..
    } = call.request
    else {
        panic!("{:?}", call.request)
    };
    let facts = WaitFactsRow {
        document: Some(DocFactsRow {
            playing: false,
            tick: 120,
            detail_kind: "none".into(),
        }),
        documents: 1,
        window_titles: vec!["Untitled".into()],
    };
    assert!(!control_wait_met(condition.clone(), facts.clone()));
    s.wait_timed_out(call.token, condition, facts, timeout_ms)
        .unwrap();
    match h.join().unwrap() {
        Err(CallError::Reply(e)) => {
            assert_eq!(e.code.as_str(), "timeout");
            let d = e.details.unwrap();
            assert_eq!(d["facts"]["document"]["tick"], 120);
            assert_eq!(d["timeout_ms"], 50);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn screenshots_default_to_the_socket_folder_and_answers_map() {
    let d = private_dir();
    let s =
        Arc::new(ControlServer::start(socket(&d).to_string_lossy().into_owned(), 60_000).unwrap());
    let h = send(&socket(&d), "ui.screenshot", json!({}));
    let call = next(&s);
    let ControlRequest::Screenshot { path, .. } = &call.request else {
        panic!("{:?}", call.request)
    };
    assert!(
        path.starts_with(&d.path().to_string_lossy().into_owned()) && path.ends_with(".png"),
        "{path}"
    );
    s.reply(
        call.token,
        ControlResult::Screenshot {
            window: 3,
            path: path.clone(),
            width: 20,
            height: 10,
        },
    )
    .unwrap();
    assert_eq!(h.join().unwrap().unwrap()["width"], 20);
    let open = request_of(
        Command::AppOpen {
            path: "/tmp/a.vizdaw".into(),
            answers: RecoveryAnswers {
                plugins: Some(CrashAnswer::Off),
                restore_autosave: Some(true),
            },
        },
        || unreachable!(),
    );
    match open {
        Some(ControlRequest::Open { answers, .. }) => {
            assert_eq!(answers.plugins, Some(CrashAnswerRow::PluginsOff));
            assert_eq!(answers.restore_autosave, Some(true));
        }
        other => panic!("{other:?}"),
    }
    assert!(
        request_of(Command::Ping, || unreachable!()).is_none(),
        "the server answers it"
    );
}

#[test]
fn tree_nodes_nest_by_path_and_carry_checked_ids() {
    let node = |path: Vec<u32>, role: &str, label: Option<&str>| UiNodeRow {
        path,
        role: role.into(),
        subrole: None,
        label: label.map(str::to_string),
        title: None,
        value: None,
        x: 1.0,
        y: 2.0,
        width: 3.0,
        height: 4.0,
        enabled: true,
        selected: false,
        focused: false,
        actions: vec![],
    };
    let r = ControlResult::Tree {
        window: 5,
        nodes: vec![
            node(vec![0], "AXGroup", Some("Arrangement")),
            node(vec![0, 0], "AXButton", Some("Block Chords")),
            node(vec![0, 1], "AXButton", Some("Block Bass")),
            node(vec![1], "AXToolbar", None),
            node(vec![0, 10], "AXButton", Some("Block Late")),
        ],
        truncated: false,
    };
    let v = result_json(&r);
    let roots = v["nodes"].as_array().unwrap();
    assert_eq!(roots.len(), 2);
    let kids: Vec<&str> = roots[0]["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        kids,
        ["Block Chords", "Block Bass", "Block Late"],
        "siblings in index order"
    );
    let id = roots[0]["children"][1]["id"].as_str().unwrap();
    let e = core_control::element::parse(id).unwrap();
    assert_eq!(e.path, vec![0, 1]);
    assert_eq!(
        e.check,
        control_element_check("AXButton".into(), Some("Block Bass".into()), None)
    );
    assert_eq!(
        control_element_check("AXWindow".into(), None, Some("Untitled".into())),
        control_element_check(
            "AXWindow".into(),
            Some(String::new()),
            Some("Untitled".into())
        ),
        "no label: the title counts"
    );
    assert!(
        roots[1].get("label").is_none(),
        "absent fields are left out"
    );
}

#[test]
fn the_registry_ids_reach_swift() {
    let ids = control_command_ids();
    assert!(ids.contains(&"transport.play_stop".to_string()));
    assert_eq!(ids.len(), core_control::registry::COMMANDS.len());
    assert!(control_wait_met(
        WaitConditionRow::DocumentsAtLeast { count: 2 },
        WaitFactsRow {
            document: None,
            documents: 2,
            window_titles: vec![]
        }
    ));
}

#[test]
fn an_empty_label_falls_back_to_the_title_in_the_id() {
    let r = ControlResult::Tree {
        window: 1,
        nodes: vec![UiNodeRow {
            path: vec![0],
            role: "AXButton".into(),
            subrole: None,
            label: Some(String::new()),
            title: Some("Play".into()),
            value: None,
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            enabled: true,
            selected: false,
            focused: false,
            actions: vec![],
        }],
        truncated: false,
    };
    let v = result_json(&r);
    let e = core_control::element::parse(v["nodes"][0]["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        e.check,
        control_element_check("AXButton".into(), Some(String::new()), Some("Play".into()))
    );
}

#[test]
fn the_editor_state_shows_step_entry_and_the_transport_marks() {
    let editor = |step| vizdaw_ffi::EditorStateRow {
        detail: None,
        windows: vec![],
        tool: "arrow".into(),
        snap_enabled: true,
        snap_division: "thirty_second".into(),
        exact_mode: false,
        gesture: false,
        status: None,
        step,
        marks: vizdaw_ffi::TransportMarksRow {
            locators: vec![None, Some(61_440)],
            punch_in: 0,
            punch_out: 245_760,
            punch: true,
            overdub: false,
        },
    };
    let off = result_json(&ControlResult::Editor {
        doc: "D".into(),
        editor: editor(None),
    });
    assert_eq!(off["step"], Value::Null);
    assert_eq!(off["snap"]["division"], "thirty_second");
    assert_eq!(
        off["transport"],
        json!({"locators": [null, 61_440], "punch_in": 0, "punch_out": 245_760, "punch": true, "overdub": false})
    );
    let on = result_json(&ControlResult::Editor {
        doc: "D".into(),
        editor: editor(Some(vizdaw_ffi::StepEntryStateRow {
            seq: 3,
            lane: 31,
            tick: 7_680,
            value: "eighth".into(),
            dotted: true,
            triplet: false,
            steps: 2,
        })),
    });
    assert_eq!(
        on["step"],
        json!({"seq": 3, "lane": 31, "tick": 7_680, "value": "eighth", "dotted": true, "triplet": false, "steps": 2})
    );
}

#[test]
fn media_and_project_results_as_json() {
    use vizdaw_ffi::{
        BitDepthRow, MediaOriginRow, MediaRow, OfflineReasonRow, ProjectFormatRow, ProjectInfoRow,
    };
    let v = result_json(&ControlResult::Media {
        doc: "D".into(),
        items: vec![MediaRow {
            id: 2,
            name: "kick".into(),
            path: "Media/kick.caf".into(),
            channels: 2,
            frames: 10,
            sample_rate: 48_000,
            origin: MediaOriginRow::Imported,
            original_name: Some("kick.wav".into()),
            offline: Some(OfflineReasonRow::Format),
            uses: 3,
            used_percent: 40.0,
            peak: Some(0.25),
        }],
    });
    assert_eq!(v["items"][0]["offline_reason"], "format");
    assert_eq!(v["items"][0]["offline"], true);
    assert_eq!(v["items"][0]["used_percent"], json!(40.0));
    assert_eq!(v["items"][0]["peak"], json!(0.25));
    let changed = result_json(&ControlResult::Media {
        doc: "D".into(),
        items: vec![MediaRow {
            id: 3,
            name: "pad".into(),
            path: "Media/pad.caf".into(),
            channels: 2,
            frames: 10,
            sample_rate: 48_000,
            origin: MediaOriginRow::Imported,
            original_name: None,
            offline: Some(OfflineReasonRow::Changed),
            uses: 0,
            used_percent: 0.0,
            peak: None,
        }],
    });
    assert_eq!(changed["items"][0]["offline_reason"], "changed");
    assert_eq!(changed["items"][0]["peak"], Value::Null);
    let p = result_json(&ControlResult::Project {
        doc: "D".into(),
        info: ProjectInfoRow {
            format: ProjectFormatRow {
                sample_rate: 44_100,
                depth: BitDepthRow::Float32,
            },
            mismatched: 1,
            rate_mismatch: true,
            device_rate: 48_000.0,
        },
        song_info: Default::default(),
    });
    assert_eq!(p["rate"], json!(44_100));
    assert_eq!(p["depth"], json!("32f"));
    assert_eq!(p["label"], json!("44.1 kHz, 32-bit float"));
    assert_eq!(p["rate_mismatch"], json!(true));
}

/// A job outlives the app timeout once the app extends its call (fix round 1,
/// I-1); an unextended call still times out.
#[test]
fn an_extended_call_outlives_the_app_timeout() {
    let d = private_dir();
    let s = ControlServer::start(socket(&d).to_string_lossy().into_owned(), 300).unwrap();
    // An absolute path on this system (`/tmp` is not one on Windows).
    let x = if cfg!(windows) {
        "C:/tmp/x.wav"
    } else {
        "/tmp/x.wav"
    };
    let params = json!({"id": "media.import", "params": {"path": x}});
    let h = send(&socket(&d), "command.run", params.clone());
    let call = next(&s);
    assert!(s.extend_timeout(call.token, 20_000).unwrap());
    thread::sleep(Duration::from_millis(900));
    assert!(
        s.is_waiting(call.token),
        "still waiting past the app timeout"
    );
    let r = ControlResult::Ran {
        command: "media.import".into(),
        doc: Some("D".into()),
        window: None,
        undo_label: None,
        status: None,
    };
    assert!(s.reply(call.token, r).unwrap());
    assert_eq!(h.join().unwrap().unwrap()["command"], "media.import");
    // Without the extension the same call times out.
    let h = send(&socket(&d), "command.run", params);
    let call = next(&s);
    thread::sleep(Duration::from_millis(900));
    let e = h.join().unwrap().unwrap_err();
    assert!(format!("{e:?}").contains("imeout"), "{e:?}");
    assert!(!s.extend_timeout(call.token, 1000).unwrap());
    s.stop().unwrap();
}

/// Plan 5c Task 14: `state.get record` and `input` as JSON.
#[test]
fn record_and_input_results_as_json() {
    use vizdaw_ffi::{InputInfoRow, RecordLaneRow, RecordSpecRow, RecordStateRow, TickRange};
    let state = RecordStateRow {
        recording: true,
        seq: Some(3),
        spec: Some(RecordSpecRow {
            replace: false,
            punch: Some(TickRange { start: 0, end: 10 }),
            looped: true,
            count_in_bars: 0,
            pre_roll_bars: 1,
            passes_as_takes: true,
        }),
        pass: 2,
        kept: 1,
        discarded: 0,
        lanes: vec![RecordLaneRow {
            lane: 7,
            audio: true,
            path: Some("Media/Recorded/Mic.caf".into()),
            clipped: 4,
            peak: 0.25,
            return_frames: 0,
        }],
        frames: 96_000,
        overflows: 0,
        gap_frames: 0,
        free_bytes: Some(1 << 30),
        underruns: 5,
        late_starts: 6,
        recovered: vec!["Media/Recorded/old.caf".into()],
        recovered_files: vec![],
        pass_start_tick: Some(7680),
        pass_start_file_frame: 48_000,
        range_start_tick: 0,
    };
    let v = result_json(&ControlResult::Record {
        doc: "D".into(),
        state: state.clone(),
    });
    assert_eq!(v["recording"], json!(true));
    assert_eq!(v["spec"]["loop"], json!(true));
    assert_eq!(v["spec"]["punch"], json!({"start": 0, "end": 10}));
    assert_eq!(v["pass"], json!(2));
    assert_eq!(v["lanes"][0]["clipped"], json!(4));
    assert_eq!(v["recovered"][0], json!("Media/Recorded/old.caf"));
    // Pre-flight M11: the stream counters ride along.
    assert_eq!(v["underruns"], json!(5));
    assert_eq!(v["late_starts"], json!(6));
    assert_eq!(v["overflows"], json!(0));
    assert_eq!(v["recovered_files"], json!([]));
    let i = result_json(&ControlResult::InputState {
        doc: "D".into(),
        info: InputInfoRow {
            device: "Offline".into(),
            channels: 3,
            names: vec!["Fake In 1".into()],
            input_latency_frames: 512,
            output_latency_frames: 512,
            buffer_frames: 512,
            round_trip_frames: 2048,
            opening: false,
            sample_rate: 48_000.0,
            midi_fx_dropped: 3,
            per_note_dropped: 5,
            mpe_stolen: 2,
        },
        levels: vec![0.25, 1.0, 0.0],
    });
    assert_eq!(i["channels"], json!(3));
    assert_eq!(i["midi_fx_dropped"], json!(3));
    assert_eq!(i["per_note_dropped"], json!(5));
    assert_eq!(i["mpe_stolen"], json!(2));
    assert_eq!(i["input_latency"], json!(512));
    // Plan 5d-1 Ruling 26: the settings, the round trip and the meters.
    assert_eq!(i["device_buffer_frames"], json!(512));
    assert_eq!(i["round_trip_frames"], json!(2048));
    assert_eq!(i["round_trip_ms"], json!(42.67));
    assert_eq!(i["levels"], json!([0.25, 1.0, 0.0]));
    assert_eq!(i["opening"], json!(false));
    assert!(i["software_monitoring"].is_boolean() && i["buffer_frames"].is_u64());
    assert!(i["latency_trim"].is_i64(), "{i}");
    assert_eq!(v["lanes"][0]["peak"], json!(0.25));
    assert_eq!(v["lanes"][0]["return_frames"], json!(0));
    assert_eq!(v["pass_start_tick"], json!(7680));
    assert_eq!(v["pass_start_file_frame"], json!(48_000));
    assert_eq!(v["range_start_tick"], json!(0));
    // Task 10: the anchor is signed (a file that starts after the pass's
    // tick), and a synth return lane's take lands `return_frames` earlier.
    let mut early = state.clone();
    early.pass_start_file_frame = -256;
    early.pass_start_tick = None;
    if let Some(l) = early.lanes.first_mut() {
        l.return_frames = 1200;
    }
    let e = result_json(&ControlResult::Record {
        doc: "D".into(),
        state: early,
    });
    assert_eq!(e["pass_start_file_frame"], json!(-256));
    assert_eq!(e["pass_start_tick"], Value::Null);
    assert_eq!(e["lanes"][0]["return_frames"], json!(1200));
}

/// Plan 5c-2 Task 10: `destination.measure_return` answers with the
/// milliseconds it set and the onsets it found.
#[test]
fn a_measurement_answers_with_its_milliseconds() {
    let v = result_json(&ControlResult::Measured {
        doc: "D".into(),
        dest: 4,
        return_latency_ms: 12.5,
        onsets: 5,
    });
    assert_eq!(
        v,
        json!({"doc": "D", "dest": 4, "return_latency_ms": 12.5, "onsets": 5})
    );
    // An f32 shows as the thousandths it means, not its rounding.
    let v = result_json(&ControlResult::Measured {
        doc: "D".into(),
        dest: 4,
        return_latency_ms: 24.9,
        onsets: 3,
    });
    assert_eq!(v["return_latency_ms"], json!(24.9));
}

/// Plan 5c Task 14: document lanes show their takes, input and monitor
/// (channels counted from 1), and the transport carries the record faults.
#[test]
fn lanes_show_takes_input_and_monitor() {
    use vizdaw_ffi::{LaneInputRow, MonitorModeRow};
    let session = Session::new_demo().unwrap();
    let snapshot = session.snapshot().unwrap();
    let seq = snapshot.sequences[0].id;
    let one = session.lanes(seq).unwrap().remove(0);
    let mut lanes = vec![one.clone(), one.clone(), one.clone(), one];
    lanes[0].input = Some(LaneInputRow::Audio {
        first: 2,
        stereo: true,
        return_of: Some(7),
    });
    lanes[3].input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: false,
        return_of: None,
    });
    lanes[0].monitor = MonitorModeRow::Input;
    lanes[0].input_fx = vec![vizdaw_ffi::InputFxRow {
        kind: vizdaw_ffi::InputFxKindRow::Transpose { semitones: 12 },
        bypass: false,
    }];
    lanes[1].input = Some(LaneInputRow::Midi {
        port: Some("Keys".into()),
        channel: Some(15),
    });
    lanes[2].input = None;
    let v = result_json(&ControlResult::Document {
        doc: "D".into(),
        path: None,
        snapshot,
        selected_seq: Some(seq),
        lanes,
        markers: vec![],
        loop_range: None,
        destinations: vec![],
        read: Default::default(),
        alert: None,
    });
    let l = v["lanes"].as_array().unwrap();
    assert_eq!(
        l[0]["input"],
        json!({"kind": "audio", "channel": 3, "stereo": true, "return_of": 7})
    );
    // Plan 5c-2 Task 10: plain audio links no synth.
    assert_eq!(
        l[3]["input"],
        json!({"kind": "audio", "channel": 1, "stereo": false, "return_of": null})
    );
    assert_eq!(
        l[0]["input_fx"],
        json!([{"kind": {"transpose": {"semitones": 12}}}])
    );
    assert_eq!(l[1]["input_fx"], json!([]));
    assert_eq!(l[0]["monitor"], json!("input"));
    assert_eq!(
        l[1]["input"],
        json!({"kind": "midi", "port": "Keys", "midi_channel": 16})
    );
    assert_eq!(l[2]["input"], Value::Null);
    assert_eq!(l[2]["monitor"], json!("auto"));
    assert!(l[2]["takes"].is_number() && l[2]["active_take"].is_string());
}

/// Plan tracks Task 2: `state.get document`'s lanes say what kind of track
/// each is.
#[test]
fn document_state_lanes_carry_kind() {
    use vizdaw_ffi::TrackKindRow;
    let session = Session::new_empty().unwrap();
    let seq = session.snapshot().unwrap().sequences[0].id;
    session.new_track(seq, TrackKindRow::Audio, None).unwrap();
    session
        .new_track(seq, TrackKindRow::Instrument, None)
        .unwrap();
    session.new_track(seq, TrackKindRow::Midi, None).unwrap();
    let v = result_json(&ControlResult::Document {
        doc: "D".into(),
        path: None,
        snapshot: session.snapshot().unwrap(),
        selected_seq: Some(seq),
        lanes: session.lanes(seq).unwrap(),
        markers: vec![],
        loop_range: None,
        destinations: vec![],
        read: Default::default(),
        alert: None,
    });
    let l = v["lanes"].as_array().unwrap();
    assert_eq!(l[0]["kind"], json!("audio"));
    assert_eq!(l[1]["kind"], json!("instrument"));
    assert_eq!(l[2]["kind"], json!("midi"));
}

/// Slice s88 Task 9: `state.get document` carries the shown sequence's
/// loop range, `{start, end}` in ticks, or `null` when none is set.
#[test]
fn document_state_carries_the_loop_range() {
    let session = Session::new_demo().unwrap();
    let doc = |loop_range| {
        result_json(&ControlResult::Document {
            doc: "D".into(),
            path: None,
            snapshot: session.snapshot().unwrap(),
            selected_seq: None,
            lanes: vec![],
            markers: vec![],
            loop_range,
            destinations: vec![],
            read: Default::default(),
            alert: None,
        })
    };
    assert_eq!(doc(None)["loop_range"], Value::Null);
    assert!(doc(None).as_object().unwrap().contains_key("loop_range"));
    assert_eq!(
        doc(Some(vizdaw_ffi::TickRange {
            start: 61_440,
            end: 122_880
        }))["loop_range"],
        json!({"start": 61_440, "end": 122_880})
    );
}

/// Plan 5g-1b Task 4: `state.get document` lists the destinations with
/// their MIDI mix (null when a controller value is unset).
#[test]
fn document_state_reports_the_midi_mix_per_destination() {
    use vizdaw_ffi::{DestRow, MidiMixRow};
    let session = Session::new_empty().unwrap();
    let row = |id, external, mix| DestRow {
        id,
        name: format!("D{id}"),
        plugin: None,
        external,
        return_latency_ms: 12.5,
        midi_mix: mix,
        channel: None,
        mpe: None,
        builtin_sound: None,
        port: None,
    };
    let v = result_json(&ControlResult::Document {
        doc: "D".into(),
        path: None,
        snapshot: session.snapshot().unwrap(),
        selected_seq: None,
        lanes: vec![],
        markers: vec![],
        loop_range: None,
        destinations: vec![
            row(
                4,
                true,
                MidiMixRow {
                    volume: Some(90),
                    pan: None,
                    mute: true,
                },
            ),
            row(5, false, MidiMixRow::default()),
        ],
        read: Default::default(),
        alert: None,
    });
    let d = v["destinations"].as_array().unwrap();
    assert_eq!(d.len(), 2);
    assert_eq!(d[0]["id"], json!(4));
    assert_eq!(d[0]["external"], json!(true));
    assert_eq!(d[0]["return_latency_ms"], json!(12.5));
    assert_eq!(d[0]["midi_volume"], json!(90));
    assert_eq!(d[0]["midi_pan"], Value::Null);
    assert_eq!(d[0]["midi_mute"], json!(true));
    assert_eq!(d[1]["midi_volume"], Value::Null);
    assert_eq!(d[1]["midi_mute"], json!(false));
}

/// Plan release-fixes Task 10: `state.get document` names a track's output
/// path (null for none) and a Built-in Synth destination's sound.
#[test]
fn document_state_shows_outputs_and_synth_sounds() {
    use vizdaw_ffi::{BuiltinSound, DestRow, MidiMixRow, TrackKindRow};
    let session = Session::new_empty().unwrap();
    let seq = session.snapshot().unwrap().sequences[0].id;
    session.new_track(seq, TrackKindRow::Audio, None).unwrap();
    session.new_track(seq, TrackKindRow::Midi, None).unwrap();
    let lanes = session.lanes(seq).unwrap();
    let row = |id, sound| DestRow {
        id,
        name: format!("D{id}"),
        plugin: None,
        external: false,
        return_latency_ms: 0.0,
        midi_mix: MidiMixRow::default(),
        channel: None,
        mpe: None,
        builtin_sound: sound,
        port: None,
    };
    let v = result_json(&ControlResult::Document {
        doc: "D".into(),
        path: None,
        snapshot: session.snapshot().unwrap(),
        selected_seq: Some(seq),
        lanes: lanes.clone(),
        markers: vec![],
        loop_range: None,
        destinations: vec![row(1, Some(BuiltinSound::Drums)), row(2, None)],
        read: Default::default(),
        alert: None,
    });
    let l = v["lanes"].as_array().unwrap();
    assert_eq!(l[0]["audio_out"], json!(lanes[0].audio_out));
    assert!(l[0]["audio_out"].is_number(), "{}", l[0]);
    assert_eq!(l[1]["audio_out"], Value::Null);
    let d = v["destinations"].as_array().unwrap();
    assert_eq!(d[0]["sound"], json!("drums"));
    assert_eq!(d[1]["sound"], Value::Null);
}

/// Plan 5d-1 Task 12 (Ruling 26): `state.get transport` says whether a
/// count-in is playing.
#[test]
fn the_transport_says_when_it_counts_in() {
    let state = vizdaw_ffi::TransportState {
        playing: false,
        seq: Some(1),
        tick: 0,
        position_bbu: "1.1.000".into(),
        seconds: 0.0,
        sample_rate: 48_000.0,
        device: "Offline".into(),
        faults: vec![],
        report: vec![],
        host_time_ns: 0,
        ticks_per_second: 960.0,
        rate_mismatch: false,
        counting_in: true,
        click: None,
    };
    let t = result_json(&ControlResult::Transport {
        doc: "D".into(),
        state: state.clone(),
    });
    assert_eq!(t["counting_in"], json!(true), "{t}");
    let t = result_json(&ControlResult::Transport {
        doc: "D".into(),
        state: vizdaw_ffi::TransportState {
            counting_in: false,
            click: Some(vizdaw_ffi::ClickRow {
                on: true,
                level_db: -12.0,
                mode: vizdaw_ffi::ClickModeRow::RecordOnly,
            }),
            ..state
        },
    });
    assert_eq!(t["counting_in"], json!(false), "{t}");
    // Groups-vcas-transport Task 10: the click's settings.
    assert_eq!(
        t["click"],
        json!({"on": true, "level_db": -12.0, "mode": "record_only"}),
        "{t}"
    );
}

/// Plan 5e-1 Task 10: `state.get automation` spells modes as the
/// registry's Choice does and targets as the channel does (Ruling 17).
#[test]
fn automation_state_answers_in_the_channels_spelling() {
    use vizdaw_ffi::{AutomationModeRow, AutomationStateRow, AutomationTargetRow, StripModeRow};
    let r = ControlResult::Automation {
        doc: "d".into(),
        state: AutomationStateRow {
            modes: vec![
                StripModeRow {
                    strip: 1,
                    mode: AutomationModeRow::Touch,
                },
                StripModeRow {
                    strip: 0,
                    mode: AutomationModeRow::Read,
                },
            ],
            touched: vec![AutomationTargetRow::SendLevel { strip: 1, send: 0 }],
            touched_values: vec![0.5],
            suspended: true,
            writing: false,
        },
    };
    assert_eq!(
        result_json(&r),
        json!({
            "doc": "d", "suspended": true, "writing": false,
            "modes": [{"strip": 1, "mode": "touch"}, {"strip": 0, "mode": "read"}],
            "touched": ["send:1:1"],
        })
    );
}

/// Plan 5f-1 Task 9: `state.get surfaces` spells types as `surface.add`
/// does; without a document `doc` is null and `feedback` empty (M29).
#[test]
fn surfaces_state_answers_in_the_channels_spelling() {
    use vizdaw_ffi::surfaces::{SurfaceFeedbackRow, SurfaceKindRow, SurfaceRow, SurfaceStateRow};
    let unit = |id, kind, position| SurfaceRow {
        id,
        kind,
        input: "In".into(),
        output: "Out".into(),
        position,
        connected: true,
        online: id == 0,
        ignored: 2,
        driven: true,
    };
    let state = SurfaceStateRow {
        surfaces: vec![
            unit(0, SurfaceKindRow::Mcu, 0),
            unit(1, SurfaceKindRow::McuXt, 1),
            unit(2, SurfaceKindRow::Hui, 0),
        ],
        feedback: vec![SurfaceFeedbackRow {
            surface: 0,
            messages: vec!["90 5e 7f".into()],
            meters_sent: 4,
        }],
        learning: Some("Fader 1".into()),
        problems: vec!["1 MIDI messages from surfaces were dropped".into()],
    };
    let r = ControlResult::Surfaces {
        doc: Some("d".into()),
        state: state.clone(),
    };
    let row = |id: u32, kind: &str, position: u8| {
        json!({
            "id": id, "type": kind, "input": "In", "output": "Out", "position": position,
            "connected": true, "online": id == 0, "ignored": 2,
        })
    };
    assert_eq!(
        result_json(&r),
        json!({
            "doc": "d",
            "surfaces": [row(0, "mcu", 0), row(1, "mcu_xt", 1), row(2, "hui", 0)],
            "feedback": [{"surface": 0, "messages": ["90 5e 7f"], "meters_sent": 4}],
            "learning": "Fader 1",
            "problems": ["1 MIDI messages from surfaces were dropped"],
        })
    );
    let none = result_json(&ControlResult::Surfaces {
        doc: None,
        state: SurfaceStateRow {
            feedback: vec![],
            learning: None,
            ..state
        },
    });
    assert_eq!(none["doc"], Value::Null, "{none}");
    assert_eq!(none["feedback"], json!([]), "{none}");
    assert_eq!(none["learning"], Value::Null, "{none}");
    assert_eq!(none["surfaces"].as_array().map(Vec::len), Some(3), "{none}");
}

#[test]
fn layout_result_json() {
    let pane = |p: &str, v: &str| PaneRow {
        pane: p.into(),
        shown: p != "right",
        view: v.into(),
        size: 220.0,
        views: vec![v.into()],
    };
    let j = result_json(&ControlResult::Layout {
        doc: "D".into(),
        layout: LayoutStateRow {
            main: "arrange".into(),
            left_strip: Some(3),
            left_shows: "strip".into(),
            views: vec![ViewPanesRow {
                main: "arrange".into(),
                panes: vec![
                    pane("left", "strip"),
                    pane("bottom", "piano_roll"),
                    pane("right", "markers"),
                ],
            }],
        },
    });
    assert_eq!(j["doc"], "D");
    assert_eq!(j["main"], "arrange");
    assert_eq!(j["left_strip"], 3);
    assert_eq!(j["left_shows"], "strip");
    assert_eq!(
        j["views"][0]["panes"][1],
        json!({"pane": "bottom", "shown": true, "view": "piano_roll", "size": 220.0, "views": ["piano_roll"]})
    );
    assert_eq!(j["views"][0]["panes"][2]["shown"], false);
}

/// Plan 7b Ruling 11: `state.get mixer` answers each strip with exactly
/// the ruling's keys (plus plan 8b's `co_producer`); the demo's synth has no EQ, the instrument kind
/// colour and no colour of its own.
#[test]
fn state_get_mixer_answers_json() {
    use core_control::request::StateTarget;
    assert!(matches!(
        request_of(
            Command::StateGet {
                target: StateTarget::Mixer,
                window: None
            },
            || unreachable!()
        ),
        Some(ControlRequest::State {
            target: vizdaw_ffi::StateTargetRow::Mixer,
            window: None
        })
    ));
    let session = Session::new_demo().unwrap();
    let mixer = session.mixer().unwrap();
    let j = result_json(&ControlResult::Mixer {
        doc: "D".into(),
        mixer,
    });
    assert_eq!(j["doc"], "D");
    let strips = j["strips"].as_array().unwrap();
    assert_eq!(strips.len(), 2);
    let keys = [
        "id",
        "name",
        "kind_label",
        "kind_colour",
        "colour",
        "co_producer",
        "gain_db",
        "pan",
        "mute",
        "solo",
        "output",
        "output_name",
        "automation",
        "eq",
        "inserts",
        "sends",
        "group",
        "vcas",
        "vca_offset_db",
        "vca_mark",
        "instrument",
        "free_outputs",
        "solo_muted",
    ];
    assert_eq!(j["groups"], json!([]), "groups-vcas-transport Task 2");
    assert_eq!(j["vcas"], json!([]), "groups-vcas-transport Task 5");
    for s in strips {
        let mut have: Vec<&str> = s.as_object().unwrap().keys().map(String::as_str).collect();
        have.sort_unstable();
        let mut want = keys.to_vec();
        want.sort_unstable();
        assert_eq!(have, want, "{s}");
    }
    let synth = &strips[0];
    assert_eq!(synth["name"], "Built-in Synth");
    assert_eq!(synth["kind_label"], "Built-in Synth");
    assert_eq!(synth["kind_colour"], "instrument");
    assert_eq!(synth["eq"], Value::Null);
    assert_eq!(synth["colour"], Value::Null);
    assert_eq!(synth["output"], Value::Null);
    // Plan 8d Ruling 5: where it goes, by name; master goes nowhere.
    assert_eq!(synth["output_name"], "Master");
    assert_eq!(strips[1]["output_name"], Value::Null);
    assert_eq!(synth["automation"], "read");
    assert_eq!(synth["gain_db"], 0.0);
    assert_eq!(synth["inserts"], json!([]));
    assert_eq!(synth["sends"], json!([]));
    assert_eq!(strips[1]["kind_colour"], "master");
}

/// Plan 7b Ruling 11: the EQ, inserts and sends in the channel's
/// spelling, and a user colour by its swatch name.
#[test]
fn state_get_mixer_spells_slots_sends_and_colours() {
    use vizdaw_ffi::{
        MixerSnapshot, PluginFormatTag, PluginRefRow, SendRow, SlotRow, SlotStatus, StripColourRow,
        SwatchRow,
    };
    let session = Session::new_demo().unwrap();
    let mut m: MixerSnapshot = session.mixer().unwrap();
    let slot = |id: u64, name: &str, bypass: bool| SlotRow {
        id,
        plugin: PluginRefRow {
            format: PluginFormatTag::Clap,
            id: "x".into(),
            name: name.into(),
            vendor: "V".into(),
            version: "1".into(),
        },
        instrument: false,
        bypass,
        sidechain: None,
        status: SlotStatus::Live,
        latency: 0,
        has_sidechain_input: false,
        outputs: 1,
        has_editor: false,
    };
    m.strips[0].eq = Some(slot(9, "Tone", true));
    let mut off = slot(11, "Off", false);
    off.status = SlotStatus::Placeholder {
        reason: "Disabled in Plugin Manager".into(),
    };
    let mut loading = slot(12, "Slow", false);
    loading.status = SlotStatus::Loading;
    m.strips[0].inserts = vec![slot(10, "Gain", false), off, loading];
    m.strips[0].sends = vec![SendRow {
        target: 7,
        level_db: -6.0,
        pre_fader: false,
        enabled: true,
    }];
    m.strips[0].colour = Some(SwatchRow::Pink);
    m.strips[0].output = Some(7);
    m.strips[1].kind_colour = StripColourRow::AuxReturn;
    let j = result_json(&ControlResult::Mixer {
        doc: "D".into(),
        mixer: m,
    });
    let s = &j["strips"][0];
    // Plan 8d Ruling 5: each slot names its plug-in by reference text.
    assert_eq!(
        s["eq"],
        json!({"slot": 9, "name": "Tone", "plugin": "clap:x", "bypass": true,
            "status": "live", "reason": null, "sidechain": "none",
            "has_sidechain_input": false})
    );
    // Slice 10a: each slot says whether it runs, loads or is a
    // placeholder, and why.
    assert_eq!(
        s["inserts"],
        json!([
            {"slot": 10, "name": "Gain", "plugin": "clap:x", "bypass": false,
                "status": "live", "reason": null, "sidechain": "none",
                "has_sidechain_input": false},
            {"slot": 11, "name": "Off", "plugin": "clap:x", "bypass": false,
                "status": "placeholder", "reason": "Disabled in Plugin Manager",
                "sidechain": "none", "has_sidechain_input": false},
            {"slot": 12, "name": "Slow", "plugin": "clap:x", "bypass": false,
                "status": "loading", "reason": null, "sidechain": "none",
                "has_sidechain_input": false},
        ])
    );
    assert_eq!(
        s["sends"],
        json!([{"target": 7, "level_db": -6.0, "pre_fader": false, "enabled": true}])
    );
    assert_eq!(s["colour"], "pink");
    assert_eq!(s["output"], 7);
    // No strip 7 in this snapshot: its ID stands in for the name.
    assert_eq!(s["output_name"], "Strip 7");
    assert_eq!(j["strips"][1]["kind_colour"], "aux_return");
}

/// Gap slice Task 19 (H7, H8): each slot names the strip feeding its
/// sidechain ("none" for none, as `mixer.set_sidechain` takes it) and
/// whether it has a sidechain input; each strip carries its instrument's
/// slot (or null), how many outputs have no strip yet, and whether
/// another strip's solo silences it. The sidechain read goes straight
/// back into `mixer.set_sidechain`'s `source`.
#[test]
fn slot_and_strip_json_have_the_new_fields() {
    use vizdaw_ffi::{MixerSnapshot, PluginFormatTag, PluginRefRow, SlotRow, SlotStatus};
    let session = Session::new_demo().unwrap();
    let mut m: MixerSnapshot = session.mixer().unwrap();
    let slot = |id: u64, name: &str, sidechain: Option<u64>, input: bool| SlotRow {
        id,
        plugin: PluginRefRow {
            format: PluginFormatTag::Clap,
            id: "x".into(),
            name: name.into(),
            vendor: "V".into(),
            version: "1".into(),
        },
        instrument: false,
        bypass: false,
        sidechain,
        status: SlotStatus::Live,
        latency: 0,
        has_sidechain_input: input,
        outputs: 1,
        has_editor: false,
    };
    let mut synth = slot(20, "plug-in A", None, false);
    synth.instrument = true;
    synth.outputs = 4;
    m.strips[0].instrument = Some(synth);
    m.strips[0].inserts = vec![
        slot(21, "plug-in B", Some(1), true),
        slot(22, "plug-in C", None, true),
        slot(23, "plug-in D", None, false),
    ];
    m.strips[0].free_outputs = vec![3, 4];
    m.strips[0].solo_muted = true;
    let j = result_json(&ControlResult::Mixer {
        doc: "D".into(),
        mixer: m,
    });
    let s = &j["strips"][0];
    assert_eq!(
        s["instrument"],
        json!({"slot": 20, "name": "plug-in A", "plugin": "clap:x", "bypass": false,
            "status": "live", "reason": null, "sidechain": "none",
            "has_sidechain_input": false})
    );
    assert_eq!(s["free_outputs"], 2);
    assert_eq!(s["solo_muted"], true);
    let ins = s["inserts"].as_array().unwrap();
    assert_eq!(ins[0]["sidechain"], "1");
    assert_eq!(ins[0]["has_sidechain_input"], true);
    assert_eq!(ins[1]["sidechain"], "none");
    assert_eq!(ins[1]["has_sidechain_input"], true);
    assert_eq!(ins[2]["has_sidechain_input"], false);
    // Master has no instrument, no free outputs and is not silenced.
    let master = &j["strips"][1];
    assert_eq!(master["instrument"], Value::Null);
    assert_eq!(master["free_outputs"], 0);
    assert_eq!(master["solo_muted"], false);
    // Each read sidechain is a `source` the command takes.
    let spec = core_control::registry::find("mixer.set_sidechain").unwrap();
    for i in ins {
        let params = json!({"slot": i["slot"], "source": i["sidechain"]});
        core_control::registry::validate_args(spec, params.as_object().unwrap())
            .unwrap_or_else(|e| panic!("{params}: {e:?}"));
    }
}

/// Plan 7b Ruling 11: `state.get windows` names the app's theme, which is
/// app-wide (not per window).
#[test]
fn windows_json_names_the_theme() {
    let j = result_json(&ControlResult::Windows {
        windows: vec![],
        alerts: vec![],
        theme: "flat".into(),
    });
    assert_eq!(j["theme"], "flat");
    assert_eq!(j["windows"], json!([]));
    assert_eq!(j["alerts"], json!([]));
}

/// Plan 7c Ruling 10: `state.get audio_editor` serialises to the ruling's
/// JSON; `gain_db` is rounded to thousandths and `boxes` is an object.
#[test]
fn audio_editor_result_json() {
    use vizdaw_ffi::{
        AudioEditorBoxRow, AudioEditorRegionRow, AudioEditorStateRow, FadeRow, FadeShapeRow,
    };
    let boxes = [
        ("gain", "\u{2212}4.2 dB"),
        ("fade_in", "250 ms"),
        ("fade_out", "0 ms"),
        ("start", "0:00.500"),
        ("length", "0:01.000"),
        ("peak", "\u{2212}0.3 dB"),
    ]
    .map(|(n, t)| AudioEditorBoxRow {
        name: n.into(),
        text: t.into(),
    })
    .to_vec();
    let editor = AudioEditorStateRow {
        shown: true,
        region: Some(AudioEditorRegionRow {
            event: 71,
            media: 5,
            name: "tone".into(),
            gain_db: -4.2_f32,
            fade_in: FadeRow {
                length: 12000,
                shape: FadeShapeRow::Linear,
            },
            fade_out: FadeRow {
                length: 0,
                shape: FadeShapeRow::Linear,
            },
            source_offset: 24000,
            length: 48000,
            media_frames: 96000,
            sample_rate: 48000,
            offline: false,
            crossfade: false,
            crossfade_with: None,
        }),
        message: None,
        frames_per_point: 88.0,
        origin_frame: 21600.0,
        amplitude: 1,
        boxes,
    };
    let j = result_json(&ControlResult::AudioEditor {
        doc: "D".into(),
        editor,
    });
    assert_eq!(
        j,
        json!({"doc": "D", "shown": true, "message": null,
            "frames_per_point": 88.0, "origin_frame": 21600.0, "amplitude": 1,
            "boxes": {"gain": "\u{2212}4.2 dB", "fade_in": "250 ms", "fade_out": "0 ms",
                      "start": "0:00.500", "length": "0:01.000", "peak": "\u{2212}0.3 dB"},
            "region": {"event": 71, "media": 5, "name": "tone", "gain_db": -4.2,
                "fade_in": {"frames": 12000, "shape": "linear"},
                "fade_out": {"frames": 0, "shape": "linear"},
                "source_offset": 24000, "length": 48000,
                "media_frames": 96000, "sample_rate": 48000, "offline": false,
                "crossfade": null}})
    );
    let empty = result_json(&ControlResult::AudioEditor {
        doc: "D".into(),
        editor: AudioEditorStateRow {
            shown: false,
            region: None,
            message: Some("Select one audio region to edit it.".into()),
            frames_per_point: 512.0,
            origin_frame: 0.0,
            amplitude: 1,
            boxes: vec![],
        },
    });
    assert_eq!(empty["region"], Value::Null);
    assert_eq!(empty["boxes"], json!({}));
    assert_eq!(empty["message"], "Select one audio region to edit it.");
    for (shape, name) in [
        (FadeShapeRow::SCurve, "s_curve"),
        (FadeShapeRow::EqualPower, "equal_power"),
        (FadeShapeRow::Exponential, "exponential"),
    ] {
        let mut e = AudioEditorRegionRow {
            event: 1,
            media: 0,
            name: String::new(),
            gain_db: 0.0,
            fade_in: FadeRow { length: 1, shape },
            fade_out: FadeRow { length: 1, shape },
            source_offset: 0,
            length: 1,
            media_frames: 0,
            sample_rate: 0,
            offline: true,
            crossfade: false,
            crossfade_with: None,
        };
        e.gain_db = 6.0;
        let j = result_json(&ControlResult::AudioEditor {
            doc: "D".into(),
            editor: AudioEditorStateRow {
                shown: true,
                region: Some(e),
                message: None,
                frames_per_point: 1.0,
                origin_frame: 0.0,
                amplitude: 1,
                boxes: vec![],
            },
        });
        assert_eq!(j["region"]["fade_in"]["shape"], name);
        assert_eq!(j["region"]["fade_out"]["shape"], name);
    }
}

/// Plan 6c Task 4: a crossfaded region shows its length, shape and partner;
/// any other shows `null`.
#[test]
fn audio_editor_state_shows_the_crossfade() {
    use vizdaw_ffi::{AudioEditorRegionRow, AudioEditorStateRow, FadeRow, FadeShapeRow};
    let state = |crossfade: bool, with: Option<u64>| {
        result_json(&ControlResult::AudioEditor {
            doc: "D".into(),
            editor: AudioEditorStateRow {
                shown: true,
                region: Some(AudioEditorRegionRow {
                    event: 8,
                    media: 5,
                    name: "tone".into(),
                    gain_db: 0.0,
                    fade_in: FadeRow {
                        length: 4800,
                        shape: FadeShapeRow::EqualPower,
                    },
                    fade_out: FadeRow {
                        length: 0,
                        shape: FadeShapeRow::Linear,
                    },
                    source_offset: 0,
                    length: 48000,
                    media_frames: 96000,
                    sample_rate: 48000,
                    offline: false,
                    crossfade,
                    crossfade_with: with,
                }),
                message: None,
                frames_per_point: 1.0,
                origin_frame: 0.0,
                amplitude: 1,
                boxes: vec![],
            },
        })
    };
    assert_eq!(
        state(true, Some(7))["region"]["crossfade"],
        json!({"frames": 4800, "shape": "equal_power", "with": 7})
    );
    assert_eq!(state(false, None)["region"]["crossfade"], Value::Null);
}

#[test]
fn screenshot_requests_carry_live() {
    for live in [false, true] {
        let r = request_of(
            Command::UiScreenshot {
                window: None,
                path: Some("/tmp/a.png".into()),
                scale: None,
                live,
            },
            || unreachable!("a path was given"),
        );
        match r {
            Some(ControlRequest::Screenshot { live: got, .. }) => assert_eq!(got, live),
            other => panic!("{other:?}"),
        }
    }
}

/// Plan 5g-2 Task 7: `state.get document` shows a track's and a
/// destination's MPE setting, null when there is none.
#[test]
fn document_state_reports_mpe_per_track_and_destination() {
    use vizdaw_ffi::mpe::{MpeRow, MpeZoneRow};
    use vizdaw_ffi::{DestRow, MidiMixRow};
    let session = Session::new_demo().unwrap();
    let snapshot = session.snapshot().unwrap();
    let seq = snapshot.sequences[0].id;
    let one = session.lanes(seq).unwrap().remove(0);
    let mut lanes = vec![one.clone(), one];
    let setting = MpeRow {
        zone: MpeZoneRow::Upper,
        members: 7,
        bend_range: 24,
    };
    lanes[0].mpe = Some(setting);
    lanes[1].mpe = None;
    let dest = |id, mpe| DestRow {
        id,
        name: "Synth".into(),
        plugin: None,
        external: true,
        return_latency_ms: 0.0,
        midi_mix: MidiMixRow::default(),
        channel: Some(0),
        mpe,
        builtin_sound: None,
        port: None,
    };
    let v = result_json(&ControlResult::Document {
        doc: "D".into(),
        path: None,
        snapshot,
        selected_seq: Some(seq),
        lanes,
        markers: vec![],
        loop_range: None,
        destinations: vec![dest(4, Some(setting)), dest(5, None)],
        read: Default::default(),
        alert: None,
    });
    let want = json!({"zone": "upper", "members": 7, "bend_range": 24});
    assert_eq!(v["lanes"][0]["mpe"], want);
    assert_eq!(v["lanes"][1]["mpe"], Value::Null);
    assert_eq!(v["destinations"][0]["mpe"], want);
    assert_eq!(v["destinations"][1]["mpe"], Value::Null);
    for k in ["midi_volume", "midi_pan", "midi_mute"] {
        assert!(v["destinations"][0].get(k).is_some(), "{k}");
    }
}

/// Groups-vcas-transport Task 5: `state.get mixer` lists the groups
/// (Task 2's fields) and the VCAs (this task's), and each strip answers
/// its group, its VCAs, its VCA offset and its VCA mark.
#[test]
fn state_get_mixer_lists_groups_and_vcas() {
    use vizdaw_ffi::TrackKindRow;
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    let text = |name: &str, value: &str| ControlArg {
        name: name.into(),
        value: ControlValue::Text {
            value: value.into(),
        },
    };
    let s = Session::new_empty().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    for _ in 0..2 {
        s.new_track(seq, TrackKindRow::Audio, None).unwrap();
    }
    let ids: Vec<u64> = s
        .mixer()
        .unwrap()
        .strips
        .iter()
        .filter(|x| x.name.starts_with("Audio"))
        .map(|x| x.id)
        .collect();
    let (a, b) = (ids[0], ids[1]);
    s.run_mixer(
        "mixer.new_group".into(),
        vec![text("strips", &format!("{a},{b}")), text("name", "Drums")],
    )
    .unwrap();
    s.run_mixer(
        "mixer.new_vca".into(),
        vec![text("strips", &a.to_string()), text("name", "Kit")],
    )
    .unwrap();
    let vca = s.mixer().unwrap().vcas[0].id;
    s.run_mixer(
        "mixer.set_vca".into(),
        vec![
            ControlArg {
                name: "vca".into(),
                value: ControlValue::Int { value: vca as i64 },
            },
            text("gain_db", "-3"),
            ControlArg {
                name: "mute".into(),
                value: ControlValue::Flag { value: true },
            },
        ],
    )
    .unwrap();
    let j = result_json(&ControlResult::Mixer {
        doc: "D".into(),
        mixer: s.mixer().unwrap(),
    });
    let group = j["groups"][0]["id"].clone();
    assert_eq!(
        j["groups"],
        json!([{"id": group, "name": "Drums", "colour": "red", "members": [a, b],
                "link_mute": true, "link_solo": true}])
    );
    assert_eq!(
        j["vcas"],
        json!([{"id": vca, "name": "Kit", "colour": "red", "members": [a],
                "gain_db": -3.0, "mute": true, "solo": false, "automation": "read"}])
    );
    let strip = |id: u64| {
        j["strips"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap()
            .clone()
    };
    let (sa, sb) = (strip(a), strip(b));
    assert_eq!(
        (
            &sa["group"],
            &sa["vcas"],
            &sa["vca_offset_db"],
            &sa["vca_mark"]
        ),
        (&group, &json!([vca]), &json!(-3.0), &json!(true))
    );
    assert_eq!(
        (
            &sb["group"],
            &sb["vcas"],
            &sb["vca_offset_db"],
            &sb["vca_mark"]
        ),
        (&group, &json!([]), &json!(0.0), &json!(false))
    );
    assert_eq!(
        (&sa["gain_db"], &sa["mute"]),
        (&json!(0.0), &json!(false)),
        "the VCA leaves the strip's own fader and mute"
    );
}

// Gap slice Task 18: read-backs of regions, the document's maps and play
// settings, and the song info.

mod read_backs {
    use super::*;
    use std::sync::{Mutex, MutexGuard};
    use vizdaw_ffi::co_producer_fixture::{self, Fixture, int, text};
    use vizdaw_ffi::edit::{EditCommand, ReferenceEdit, SequenceEdit};
    use vizdaw_ffi::events::{MeterEntryRow, SegmentShapeRow, TempoPointRow};
    use vizdaw_ffi::{SequenceTemplate, VizError};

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

    fn regions_json(s: &Session, seq: u64, lane: Option<u64>) -> Value {
        result_json(&ControlResult::Regions {
            doc: "D".into(),
            seq,
            rows: s.regions(seq, lane).unwrap(),
        })
    }

    fn document_json(s: &Session, seq: u64) -> Value {
        result_json(&ControlResult::Document {
            doc: "D".into(),
            path: None,
            snapshot: s.snapshot().unwrap(),
            selected_seq: Some(seq),
            lanes: s.lanes(seq).unwrap(),
            markers: vec![],
            loop_range: None,
            destinations: vec![],
            read: s.document_read().unwrap(),
            alert: None,
        })
    }

    #[test]
    fn regions_json_has_every_field() {
        let _g = serial();
        let (s, fx) = fixture();
        // A second sequence for the reference to play, and a reference to it
        // on the composer's MIDI track.
        s.new_sequence_from_template("Bridge".into(), SequenceTemplate::Empty)
            .unwrap();
        let bridge = s
            .snapshot()
            .unwrap()
            .sequences
            .iter()
            .find(|q| q.name == "Bridge")
            .unwrap()
            .id;
        s.edit(
            EditCommand::Reference {
                edit: ReferenceEdit::Insert {
                    seq: fx.seq,
                    lane: fx.composers_midi,
                    tick: 61_440,
                    target: bridge,
                    length: Some(30_720),
                    loop_count: 0,
                    transpose: -2,
                },
            },
            None,
        )
        .unwrap();
        // The out fade gets another shape, in the word the command takes.
        s.run_translated(
            "region.set_fade_shape".into(),
            vec![
                int("seq", fx.seq),
                int("lane", fx.composers_audio),
                int("event", fx.composers_region),
                text("fade", "out"),
                text("shape", "s_curve"),
            ],
        )
        .unwrap();
        let before = s.debug_document_json();
        let v = regions_json(&s, fx.seq, None);
        assert_eq!(s.debug_document_json(), before, "a read changes nothing");
        assert_eq!(v["seq"], json!(fx.seq));
        let rows = v["regions"].as_array().unwrap();
        let region = rows
            .iter()
            .find(|r| r["event"] == json!(fx.composers_region))
            .expect("the composer's region");
        for key in [
            "event",
            "lane",
            "name",
            "media",
            "tick",
            "length",
            "source_offset",
            "gain_db",
            "fade_in_ms",
            "fade_out_ms",
            "fade_in_shape",
            "fade_out_shape",
            "reference",
        ] {
            assert!(region.get(key).is_some(), "region lacks {key}: {region}");
        }
        assert_eq!(region["lane"], json!(fx.composers_audio));
        assert!(region["media"].is_u64());
        assert_eq!(region["tick"], json!(0));
        assert_eq!(region["length"], json!(192_000));
        assert_eq!(region["gain_db"], json!("0"));
        // 4 800 frames at 48 kHz is 100 ms.
        assert_eq!(region["fade_in_ms"], json!(100));
        assert_eq!(region["fade_in_shape"], json!("linear"));
        assert_eq!(region["fade_out_shape"], json!("s_curve"));
        assert_eq!(region["reference"], Value::Null);
        // MIDI regions Task 17: the kind, mute, loop count and events.
        assert_eq!(region["kind"], json!("audio"));
        assert_eq!(region["mute"], json!(false));
        assert_eq!(region["loop_count"], json!(1));
        assert_eq!(region["events"], json!(0));
        let reference = rows
            .iter()
            .find(|r| r["reference"]["target"] == json!(bridge))
            .expect("the reference");
        assert_eq!(reference["lane"], json!(fx.composers_midi));
        assert_eq!(reference["media"], Value::Null);
        assert_eq!(reference["tick"], json!(61_440));
        assert_eq!(reference["name"], json!("Bridge"));
        assert_eq!(
            reference["reference"],
            json!({
                "target": bridge, "target_name": "Bridge", "length": 30_720,
                "loop_count": 0, "transpose": -2,
            })
        );
        assert_eq!(reference["kind"], json!("reference"));
        // One track only: its notes' MIDI region and the reference.
        let one = regions_json(&s, fx.seq, Some(fx.composers_midi));
        let one = one["regions"].as_array().unwrap();
        assert_eq!(one.len(), 2, "{one:?}");
        assert!(one.iter().any(|r| r["reference"].is_object()));
        let midi = one
            .iter()
            .find(|r| r["kind"] == json!("midi"))
            .expect("the MIDI region");
        assert_eq!(midi["event"], json!(fx.composers_midi_region));
        assert_eq!(midi["events"], json!(4));
        assert_eq!(midi["media"], Value::Null);
        // Every read-back value goes straight back into its command.
        s.run_translated(
            "region.set_gain".into(),
            vec![
                int("event", fx.composers_region),
                text("gain_db", region["gain_db"].as_str().unwrap()),
            ],
        )
        .unwrap();
        s.run_translated(
            "region.set_fades".into(),
            vec![
                int("event", fx.composers_region),
                int("fade_in_ms", region["fade_in_ms"].as_u64().unwrap()),
                int("fade_out_ms", region["fade_out_ms"].as_u64().unwrap()),
            ],
        )
        .unwrap();
        s.run_translated(
            "sequence.set_reference".into(),
            vec![
                int("event", reference["event"].as_u64().unwrap()),
                int("length", reference["reference"]["length"].as_u64().unwrap()),
                int(
                    "loop_count",
                    reference["reference"]["loop_count"].as_u64().unwrap(),
                ),
            ],
        )
        .unwrap();
        // Silence reads back as -inf, and that goes back too.
        s.run_translated(
            "region.set_gain".into(),
            vec![int("event", fx.composers_region), text("gain_db", "-inf")],
        )
        .unwrap();
        let silent = regions_json(&s, fx.seq, Some(fx.composers_audio));
        let silent = silent["regions"][0]["gain_db"].as_str().unwrap().to_owned();
        assert_eq!(silent, "-inf");
        s.run_translated(
            "region.set_gain".into(),
            vec![int("event", fx.composers_region), text("gain_db", &silent)],
        )
        .unwrap();
        // The shape words go straight back into the fade command.
        s.run_translated(
            "region.set_fade_shape".into(),
            vec![
                int("seq", fx.seq),
                int("lane", fx.composers_audio),
                int("event", fx.composers_region),
                text("fade", "in"),
                text("shape", region["fade_out_shape"].as_str().unwrap()),
            ],
        )
        .unwrap();
    }

    #[test]
    fn regions_read_refuses_what_is_not_there() {
        let _g = serial();
        let (s, fx) = fixture();
        s.new_sequence_from_template("Bridge".into(), SequenceTemplate::Empty)
            .unwrap();
        let bridge = s
            .snapshot()
            .unwrap()
            .sequences
            .iter()
            .find(|q| q.name == "Bridge")
            .unwrap()
            .id;
        let before = s.debug_document_json();
        let refused = |seq: u64, lane: Option<u64>, param: &str| match s.regions(seq, lane) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(&format!("`{param}`")), "{message}");
            }
            other => panic!("expected a refusal naming {param}: {other:?}"),
        };
        refused(9_999_999, None, "seq");
        refused(u64::MAX, None, "seq");
        refused(fx.seq, Some(9_999_999), "lane");
        refused(fx.seq, Some(u64::MAX), "lane");
        // A real track, but of another sequence.
        refused(bridge, Some(fx.composers_audio), "lane");
        assert_eq!(s.debug_document_json(), before);
    }

    #[test]
    fn document_json_has_maps_and_play_settings() {
        let _g = serial();
        let (s, fx) = fixture();
        let tempo = |tick: i64, bpm: f64, shape| TempoPointRow { tick, bpm, shape };
        s.edit(
            EditCommand::Sequence {
                edit: SequenceEdit::SetTempo {
                    seq: fx.seq,
                    tempo: vec![
                        tempo(0, 120.0, SegmentShapeRow::Straight),
                        tempo(61_440, 90.0, SegmentShapeRow::Hold),
                        tempo(122_880, 140.0, SegmentShapeRow::SCurve { bend: 500 }),
                    ],
                },
            },
            None,
        )
        .unwrap();
        let meter = |tick: i64, num: u8| MeterEntryRow {
            tick,
            num,
            den: 4,
            sharps: 0,
            minor: false,
        };
        s.edit(
            EditCommand::Sequence {
                edit: SequenceEdit::SetMeter {
                    seq: fx.seq,
                    meter: vec![meter(0, 4), meter(61_440, 3)],
                },
            },
            None,
        )
        .unwrap();
        let run = |id: &str, args| s.run_translated(id.into(), args).unwrap();
        run(
            "sequence.set_comment",
            vec![int("seq", fx.seq), text("text", "rough mix")],
        );
        run(
            "sequence.set_key_slot",
            vec![
                int("seq", fx.seq),
                text("key", "3"),
                text("modifiers", "opt+ctrl"),
            ],
        );
        run(
            "lane.set_play_quantize",
            vec![
                int("seq", fx.seq),
                int("lane", fx.composers_midi),
                text("grid", "1/8"),
            ],
        );
        run(
            "lane.set_play_shift",
            vec![
                int("seq", fx.seq),
                int("lane", fx.composers_midi),
                int("ticks", 120),
            ],
        );
        let before = s.debug_document_json();
        let v = document_json(&s, fx.seq);
        assert_eq!(s.debug_document_json(), before, "a read changes nothing");
        let q = v["sequences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|q| q["id"] == json!(fx.seq))
            .unwrap();
        // Index 0 is the point at the start of the song, as the edits count.
        assert_eq!(
            q["tempo"],
            json!([
                {"index": 0, "tick": 0, "bpm": 120.0, "shape": "straight"},
                {"index": 1, "tick": 61_440, "bpm": 90.0, "shape": "hold"},
                {"index": 2, "tick": 122_880, "bpm": 140.0, "shape": "s_curve"},
            ])
        );
        assert_eq!(
            q["meter"],
            json!([
                {"index": 0, "tick": 0, "meter": "4/4"},
                {"index": 1, "tick": 61_440, "meter": "3/4"},
            ])
        );
        assert_eq!(q["comment"], json!("rough mix"));
        // The slot reads back as `sequence.set_key_slot` takes it.
        assert_eq!(q["key_slot"], json!({"key": "3", "modifiers": "ctrl+opt"}));
        let slot = &q["key_slot"];
        run(
            "sequence.set_key_slot",
            vec![
                int("seq", fx.seq),
                text("key", slot["key"].as_str().unwrap()),
                text("modifiers", slot["modifiers"].as_str().unwrap()),
            ],
        );
        let lanes = v["lanes"].as_array().unwrap();
        let midi = lanes
            .iter()
            .find(|l| l["id"] == json!(fx.composers_midi))
            .unwrap();
        assert_eq!(midi["play_quantize"], json!("1/8"));
        assert_eq!(midi["play_shift"], json!(120));
        let audio = lanes
            .iter()
            .find(|l| l["id"] == json!(fx.composers_audio))
            .unwrap();
        assert_eq!(audio["play_quantize"], json!("off"));
        assert_eq!(audio["play_shift"], json!(0));
        // The punch range, overdub and locators are one per document and
        // read back by `state.get editor`.
        for key in ["punch", "overdub", "locators"] {
            assert!(v.get(key).is_none(), "{key} is not in the document");
            assert!(q.get(key).is_none(), "{key} is not in a sequence");
        }
        // No slot reads back as null.
        run(
            "sequence.set_key_slot",
            vec![int("seq", fx.seq), text("key", "none")],
        );
        let v = document_json(&s, fx.seq);
        let q = v["sequences"]
            .as_array()
            .unwrap()
            .iter()
            .find(|q| q["id"] == json!(fx.seq))
            .unwrap();
        assert_eq!(q["key_slot"], Value::Null);
    }

    #[test]
    fn project_json_has_song_info() {
        let _g = serial();
        let (s, _fx) = fixture();
        let project = |s: &Session| {
            result_json(&ControlResult::Project {
                doc: "D".into(),
                info: s.project_info().unwrap(),
                song_info: s.song_info().unwrap(),
            })
        };
        let fields = [
            "title",
            "artist",
            "album",
            "original_artist",
            "composer",
            "songwriter",
            "producer",
            "arranger",
            "year",
            "genre",
            "copyright",
            "website",
            "comment",
        ];
        let before = s.debug_document_json();
        let v = project(&s);
        assert_eq!(s.debug_document_json(), before, "a read changes nothing");
        assert_eq!(v["song_info"].as_object().unwrap().len(), 13);
        for f in fields {
            assert_eq!(v["song_info"][f], json!(""), "{f} is empty when unset");
        }
        s.run_translated(
            "file.set_song_info".into(),
            vec![text("title", "Night Drive"), text("year", "2026")],
        )
        .unwrap();
        let v = project(&s);
        assert_eq!(v["song_info"]["title"], json!("Night Drive"));
        assert_eq!(v["song_info"]["year"], json!("2026"));
        assert_eq!(v["song_info"]["artist"], json!(""));
        assert_eq!(v["rate"], json!(48_000));
    }
}
