//! The Co-Producer gate (plan 8a Rulings 5, 6, 11 and pre-flight P1–P3):
//! command classes, the allow-list, plans, tokens, request names, the
//! never-replace path check and the filtered `commands.list`.

mod support;

use core_control::co_producer::{
    self, MAX_PLAN, Output, PREVIEWABLE, Planned, admit, canonical, check_output, effective_class,
    output,
};
use core_control::protocol::{RawRequest, RequestId};
use core_control::registry::InSong;
use core_control::registry::{self, ArgValue, COMMANDS, Class};
use core_control::{ControlError, ErrorCode, looper, pattern, track_flags, validate};
use serde_json::{Value, json};
use std::path::Path;

fn req(cmd: &str, params: Value) -> RawRequest {
    RawRequest {
        id: RequestId::Num(1),
        cmd: cmd.into(),
        // Windows: the tests' Unix-style absolute paths, on drive C:.
        params: support::native_paths(params)
            .as_object()
            .cloned()
            .unwrap_or_default(),
    }
}

/// Validates, then admits: the Co-Producer socket's order.
fn gate(cmd: &str, params: Value) -> Result<(), ControlError> {
    admit(&validate(&req(cmd, params))?)
}

fn refused(cmd: &str, params: Value) -> ControlError {
    match gate(cmd, params.clone()) {
        Ok(()) => panic!("{cmd} {params} was admitted"),
        Err(e) => e,
    }
}

fn assert_code(cmd: &str, params: Value, code: ErrorCode) -> String {
    let e = refused(cmd, params.clone());
    assert_eq!(e.code, code, "{cmd} {params}: {}", e.message);
    e.message
}

fn run(id: &str, params: Value) -> Value {
    json!({ "id": id, "params": params })
}

const READ: &[&str] = &[
    "help.search",
    "help.manual",
    "help.shortcuts",
    "help.show",
    "plugins.show_presets_folder",
    "mixer.reset_loudness",
    "transport.play_stop",
    "transport.play",
    "transport.stop",
    "transport.play_from_edit_in",
    "transport.play_from_selection",
    "transport.play_selection",
    "transport.rewind",
    "transport.fast_forward",
    "transport.return_to_start",
    "transport.go_edit_in",
    "transport.go_position",
    "transport.go_punch",
    "transport.next_marker",
    "transport.previous_marker",
    "transport.loop",
    "transport.scrub",
    "file.interchange_report",
    // View toggles of the arrange window: nothing in the song changes.
    "ui.tempo_lane",
    "ui.automation_lane",
    "ui.track_height",
    // Gap slice Task 19: what the window shows, and a media item's users.
    "selection.set",
    "sequence.show",
    "media.users",
    "pattern.get",
    "pattern.select",
    "pattern.next_row",
    "pattern.previous_row",
    "pattern.next_step",
    "pattern.previous_step",
    "pattern.next_bar",
    "pattern.previous_bar",
    "pattern.show_repeats",
];
const ADD: &[&str] = &[
    "looper.to_track",
    "track.new_audio",
    "track.new_instrument",
    "track.new_midi",
    "track.duplicate",
    "media.import",
    "file.import_midi",
    "mixer.new_bus",
    "marker.add",
    "track.new_plugin_instrument",
    "mixer.new_group",
    "mixer.new_vca",
    "mixer.save_preset",
    "sequence.new",
    "sequence.duplicate",
];
const OUTWARD: &[&str] = &[
    "looper.loop_1",
    "looper.loop_2",
    "looper.stop",
    "file.bounce",
    "file.export_midi",
    "file.export_midi_clip",
    "file.export_dawproject",
    "file.export_aaf",
    "file.export_for_daw",
];
const CHANGE: &[&str] = &[
    "looper.set_output",
    "looper.next_output",
    "track.bounce_in_place",
    "region.bounce_in_place",
    "pattern.create",
    "pattern.set_steps",
    "pattern.set_row",
    "pattern.add_row",
    "pattern.row_up",
    "pattern.row_down",
    "pattern.spread",
    "pattern.turn",
    "pattern.set_swing",
    "pattern.to_notes",
    "pattern.from_notes",
    "looper.undo_layer",
    "looper.redo_layer",
    "looper.reverse",
    "looper.half",
    "looper.set_length",
    "looper.set_level",
    "looper.set_option",
    "track.rename",
    "track.select_previous",
    "track.select_next",
    "track.hide",
    "track.show_all_hidden",
    "track.lock",
    "mixer.set_colour",
    "track.choose_take",
    "track.rename_take",
    "edit.undo",
    "edit.redo",
    "edit.split_at_playhead",
    "edit.join",
    "edit.mute_regions",
    "edit.loop_regions",
    "edit.rename_region",
    "edit.cut",
    "edit.copy",
    "edit.paste",
    "edit.duplicate",
    "edit.repeat",
    "edit.select_all",
    "file.save",
    "file.project_settings",
    "region.normalize",
    "region.fade_in_to_cursor",
    "region.fade_out_from_cursor",
    "region.crossfade",
    "region.set_fade_shape",
    "lane.set_input",
    "lane.set_monitor",
    "lane.set_output",
    "lane.set_input_fx",
    "lane.set_fx_acts_on",
    "lane.set_mpe",
    "lane.track_synth",
    "destination.set_midi_mix",
    "destination.set_mpe",
    "destination.set_return_latency",
    "destination.set_sound",
    "destination.add_midi",
    "destination.edit_midi",
    "automation.set_mode",
    "automation.gesture",
    "automation.suspend",
    "drum.add_row",
    "drum.split_row",
    "sequence.make_reference",
    "media.rename",
    "media.relink",
    "media.convert",
    "editors.insert_event",
    "editors.nudge_earlier",
    "editors.nudge_later",
    "editors.nudge_up",
    "editors.nudge_down",
    "marker.rename",
    "mixer.set_strip",
    "mixer.set_output",
    "mixer.add_send",
    "mixer.set_send",
    "mixer.add_insert",
    "mixer.move_insert",
    "mixer.set_bypass",
    "mixer.set_eq",
    "mixer.set_sidechain",
    "mixer.replace_insert",
    "mixer.set_param",
    "mixer.load_preset",
    "mixer.rename_preset",
    "track.set_instrument",
    "automation.write",
    "automation.set_shape",
    "automation.thin",
    "automation.thin_low",
    "automation.thin_medium",
    "automation.thin_high",
    "mixer.rename_group",
    "mixer.set_group_colour",
    "mixer.add_to_group",
    "mixer.remove_from_group",
    "mixer.set_group_links",
    "mixer.rename_vca",
    "mixer.set_vca_colour",
    "mixer.assign_vca",
    "mixer.unassign_vca",
    "mixer.set_vca",
    "transport.set_loop_range",
    "transport.insert_tempo",
    "transport.insert_meter",
    "transport.tap_tempo",
    "track.set_flags",
    "mixer.rename_strip",
    "lane.set_destination",
    "lane.set_play_quantize",
    "lane.set_play_shift",
    "region.set_gain",
    "region.rename",
    "region.move",
    "region.copy",
    "region.trim",
    "region.split",
    "region.set_fades",
    "region.mute",
    "region.create",
    "region.loop",
    "region.join",
    "midi.write_notes",
    "midi.move_notes",
    "midi.set_notes",
    "midi.write_controller",
    "sequence.rename",
    "sequence.set_comment",
    "sequence.set_key_slot",
    "sequence.set_reference",
    "sequence.make_private_copy",
    "sequence.flatten",
    "sequence.re_point",
    "transport.set_tempo",
    "transport.set_meter",
    "marker.move",
    "drum.rename_row",
    "drum.set_row_note",
    "file.set_song_info",
    "transport.set_click",
    "plugins.set_enabled",
    "transport.set_overdub",
    "transport.set_punch",
    "locator.set",
    "locator.clear",
];
const REMOVE: &[&str] = &[
    "pattern.remove_row",
    "looper.clear",
    "looper.clear_all",
    "region.delete",
    "midi.delete_notes",
    "track.delete",
    "track.delete_take",
    "region.remove_fades",
    "region.remove_crossfade",
    "drum.remove_row",
    "marker.remove",
    "mixer.remove_send",
    "mixer.remove_insert",
    "mixer.remove_bus",
    "mixer.delete_group",
    "mixer.delete_vca",
    "mixer.delete_preset",
    "transport.clear_loop_range",
    "sequence.delete",
    "transport.remove_tempo",
    "transport.remove_meter",
    "media.remove",
];
/// Spec §6.5's refused commands (the layout `ui.*` included).
const SPEC_REFUSED: &[&str] = &[
    // A read for Co-Producer only, through `effective_class` (gap slice
    // Task 19, spec §12 C5).
    "plugins.rescan",
    "media.compact",
    "region.reload_external",
    "keys.save",
    "keys.load",
    "keys.reset",
    "transport.record",
    "record.keep_pass",
    "record.discard_pass",
    "record.set",
    "record.recover",
    "file.close",
    "file.save_as",
    "plugins.new_channel_eq",
    "plugins.show_panels",
    "audio.set",
    "ui.theme",
    "ui.view_arrange",
    "ui.view_mix",
    "ui.toggle_left",
    "ui.toggle_bottom",
    "ui.toggle_right",
    "ui.pane",
    "transport.click",
    "transport.set_click_level",
    "transport.set_click_mode",
    "ui.set_transport_bar",
    "ui.reset_transport_bar",
    "ui.customize_transport",
];

/// Ruling 5's class of `id`, by its lists and families.
fn listed_class(id: &str) -> Option<Class> {
    if READ.contains(&id) || id.starts_with("locator.go_") {
        Some(Class::Read)
    } else if ADD.contains(&id) {
        Some(Class::Add)
    } else if OUTWARD.contains(&id) {
        Some(Class::Outward)
    } else if CHANGE.contains(&id)
        || id.starts_with("modify.")
        || id.starts_with("automation.mode.")
        || id.starts_with("locator.set_")
        || id.starts_with("locator.clear_")
    {
        Some(Class::Change)
    } else if REMOVE.contains(&id) {
        Some(Class::Remove)
    } else {
        None
    }
}

#[test]
fn every_command_has_the_spec_class() {
    assert_eq!(
        COMMANDS.len(),
        415 - usize::from(!cfg!(feature = "multiq-install"))
            // Hiding and locking tracks.
            + track_flags::IDS.len(),
        "plan 8d adds thirteen; 8e adds automation.write; 8f adds the two time-record settings; groups-vcas-transport adds seven group commands, seven VCA commands, the three click commands, ui.set_transport_bar and ui.reset_transport_bar; Task 12 adds ui.customize_transport; small-fixes Task 4 adds destination.edit_midi; stems-import Task 8 adds track.set_instrument and Task 10 file.import_stems; slice s88 Task 10 adds the three loop range commands and Task 10b the two insert commands; automation-curves Task 12b adds automation.set_shape, ui.tempo_lane and ui.automation_lane; gap slice Task 6 adds track.set_flags, mixer.rename_strip, lane.set_destination, lane.set_play_quantize and lane.set_play_shift; gap slice Task 7 adds region.set_gain, region.rename, region.move, region.trim, region.split, region.delete and region.set_fades; gap slice Task 8 adds midi.write_notes, midi.delete_notes, midi.move_notes, midi.set_notes and midi.write_controller; gap slice Task 9 adds modify.move_notes, modify.length_notes, modify.humanize_notes and modify.thin_notes; gap slice Task 10 adds sequence.new, sequence.duplicate, sequence.rename, sequence.delete, sequence.set_comment and sequence.set_key_slot; gap slice Task 11 adds transport.set_tempo, transport.set_meter, transport.remove_tempo, transport.remove_meter and marker.move; gap slice Task 12 adds drum.rename_row; gap slice Task 14 adds sequence.set_reference, sequence.make_private_copy, sequence.flatten and sequence.re_point; gap slice Task 15 adds media.remove, file.set_song_info and transport.set_click; gap slice Task 16 adds mixer.set_sidechain and mixer.replace_insert; gap slice Task 17 adds plugins.set_enabled, transport.set_overdub, transport.set_punch, locator.set and locator.clear; gap slice Task 19 adds selection.set, sequence.show, media.users and plugins.rescan; MIDI effects Task 8a adds lane.set_fx_acts_on; midi-regions Task 12 adds edit.split_at_playhead; midi-regions Task 17 adds region.mute and region.create; Task 18 adds region.loop; Task 19 adds edit.join and region.join; plugin-suite Task 6 adds mixer.load_preset; plug-in panels adds plugins.show_panels; Thin Automation adds automation.thin and its three menu commands; Track steps add track.select_previous and track.select_next, and drum.set_row_note changes a row's note; the four editors.tool_ commands pick a tool; help.save_log; mixer.reset_loudness; the looper adds looper.loop_1, looper.loop_2, looper.stop, looper.clear, looper.clear_all, looper.undo_layer, looper.redo_layer, looper.reverse, looper.half, looper.to_track, looper.set_length, looper.set_level and looper.set_option; Tap Tempo adds transport.tap_tempo; Bounce in Place adds track.bounce_in_place and region.bounce_in_place; patterns add pattern.get, pattern.create, pattern.set_steps, pattern.set_row, pattern.add_row, pattern.remove_row, pattern.row_up, pattern.row_down, pattern.spread, pattern.turn, pattern.set_swing, pattern.to_notes and pattern.from_notes; the Step Editor adds editors.step_editor, editors.step_editor_window, pattern.select, pattern.next_row, pattern.previous_row, pattern.next_step, pattern.previous_step, pattern.next_bar, pattern.previous_bar, pattern.show_repeats, pattern.toggle_step, pattern.velocity_up, pattern.velocity_down, pattern.repeats_up, pattern.repeats_down, pattern.longer, pattern.shorter, pattern.next_size, pattern.rename_row, pattern.change_note, pattern.hit_length, pattern.mute_row, pattern.fewer_hits, pattern.more_hits, pattern.swing_up and pattern.swing_down; pads adds pattern.step_1 to pattern.step_16; own presets add mixer.save_preset, mixer.rename_preset, mixer.delete_preset and plugins.show_presets_folder"
    );
    for list in [READ, ADD, OUTWARD, CHANGE, REMOVE, SPEC_REFUSED] {
        for id in list {
            assert!(registry::find(id).is_some(), "{id} is not registered");
        }
    }
    for c in COMMANDS {
        let want = listed_class(c.id).unwrap_or(Class::Refused);
        assert_eq!(c.class, want, "{}", c.id);
    }
    for id in SPEC_REFUSED {
        assert_eq!(registry::find(id).unwrap().class, Class::Refused, "{id}");
    }
    // plugins.install_multiq is refused too, and exists only with the
    // `multiq-install` feature (hidden until a Developer ID, 2026-12-04).
    assert_eq!(
        registry::find("plugins.install_multiq").map(|c| c.class),
        cfg!(feature = "multiq-install").then_some(Class::Refused)
    );
    // The families are whole: ten of each locator, eight Modify, six modes.
    let count = |p: &str| COMMANDS.iter().filter(|c| c.id.starts_with(p)).count();
    assert_eq!(count("locator.go_"), 10);
    assert_eq!(count("locator.set_"), 10);
    assert_eq!(count("locator.clear_"), 10);
    assert_eq!(count("automation.mode."), 6);
    assert!(count("modify.") >= 8);
    for (class, name) in [
        (Class::Read, "read"),
        (Class::Add, "add"),
        (Class::Change, "change"),
        (Class::Remove, "remove"),
        (Class::Outward, "outward"),
        (Class::Refused, "refused"),
    ] {
        assert_eq!(class.name(), name);
    }
    for id in [
        "settings.co_producer",
        "file.open_copy",
        "settings.co_producer_answer",
        "settings.co_producer_metrics",
        "settings.delete_time_records",
    ] {
        assert_eq!(registry::find(id).unwrap().class, Class::Refused, "{id}");
    }
}

/// What acts on the selected step or row is refused, run or previewed, and
/// says what to use; opening the editor and looking round in it are reads.
#[test]
fn the_step_editors_selection_is_the_composers() {
    let selected: Vec<&str> = COMMANDS
        .iter()
        .filter(|c| c.id.starts_with("pattern.") && c.class == Class::Refused)
        .map(|c| c.id)
        .collect();
    assert_eq!(selected, pattern::SELECTED_IDS);
    assert_eq!(selected.len(), 32);
    for id in selected {
        let params = match id {
            "pattern.rename_row" => json!({"name": "Kick"}),
            "pattern.change_note" => json!({"note": 36}),
            "pattern.hit_length" => json!({"percent": 50}),
            _ => json!({}),
        };
        let want = format!(
            "{id} acts on the selected step or row: use pattern.set_steps, pattern.set_row or pattern.set_swing."
        );
        let ran = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(ran, want);
        let plan = json!({"commands": [run(id, params)]});
        let planned = refused("co_producer.preview", plan).message;
        assert!(planned.contains(&want), "{planned}");
    }
    for id in pattern::EDITOR_IDS {
        let spec = registry::find(id).unwrap();
        assert_eq!(effective_class(spec, &[]), Class::Read, "{id}");
        gate("command.run", run(id, json!({}))).unwrap();
        assert_eq!(pattern::is_hidden(id, false), !pattern::OFFERED);
        assert!(!pattern::is_hidden(id, true));
    }
    let at = json!({"region": 7, "row": 1, "step": 5});
    gate("command.run", run("pattern.select", at)).unwrap();
}

#[test]
fn mixer_new_bus_with_a_strip_is_a_change() {
    let spec = registry::find("mixer.new_bus").unwrap();
    assert_eq!(effective_class(spec, &[]), Class::Add);
    assert_eq!(
        effective_class(spec, &[("strip".into(), ArgValue::Int(3))]),
        Class::Change
    );
}

/// A temp folder holding `a.mid` and `a.wav`, both real files.
fn import_files() -> (tempfile::TempDir, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let mid = dir.path().join("a.mid");
    std::fs::write(&mid, b"MThd").unwrap();
    let wav = dir.path().join("a.wav");
    std::fs::write(&wav, b"RIFF").unwrap();
    let (mid, wav) = (mid.to_str().unwrap().into(), wav.to_str().unwrap().into());
    (dir, mid, wav)
}

#[test]
fn import_midi_is_an_add_or_a_change() {
    // Release gate B2 is lifted: a new project is an add, an import onto a
    // track (`lane`) a change.
    let spec = registry::find("file.import_midi").unwrap();
    let path = ("path".to_string(), ArgValue::Text("/tmp/a.mid".into()));
    assert_eq!(
        effective_class(spec, std::slice::from_ref(&path)),
        Class::Add
    );
    assert_eq!(effective_class(spec, &[]), Class::Add);
    assert_eq!(
        effective_class(spec, &[path, ("new_project".into(), ArgValue::Flag(true))]),
        Class::Add
    );
    let (_dir, mid, _) = import_files();
    for params in [
        json!({"path": mid}),
        json!({"path": mid, "new_project": true}),
        json!({"path": mid, "new_project": false}),
    ] {
        gate("command.run", run("file.import_midi", params.clone()))
            .unwrap_or_else(|e| panic!("{params}: {e:?}"));
    }
    let onto = json!({"path": mid, "seq": 1, "lane": 2, "tick": 0});
    let m = assert_code(
        "command.run",
        run("file.import_midi", onto.clone()),
        ErrorCode::NotAllowed,
    );
    assert!(m.contains("changes your work"), "{m}");
    // Gap slice Task 8: its translator previews the file's notes onto the
    // named track; without `seq` the track is not named, and the file's
    // tempo and meter are not previewed.
    assert_eq!(
        preview(json!([{"id": "file.import_midi", "params": onto}])),
        Ok(())
    );
    let e = preview(json!([
        {"id": "file.import_midi", "params": {"path": mid, "lane": 2}}
    ]))
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    assert!(e.message.contains("`seq` and `lane`"), "{e:?}");
    for params in [
        json!({"path": mid, "use_tempo": true}),
        json!({"path": mid, "seq": 1, "lane": 2, "use_tempo": true}),
    ] {
        let e = preview(json!([{"id": "file.import_midi", "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotAllowed, "{e:?}");
        assert_eq!(e.message, co_producer::USE_TEMPO_REFUSED);
        // Gap slice Task 17: nor does it run, with the same words.
        let m = assert_code(
            "command.run",
            run("file.import_midi", params),
            ErrorCode::NotAllowed,
        );
        assert_eq!(m, co_producer::USE_TEMPO_REFUSED);
    }
    assert!(co_producer::USE_TEMPO_REFUSED.contains("changes the song's tempo map from a file"));
    // The developer channel's class is unchanged.
    assert_eq!(spec.class, Class::Add);
}

/// Gap slice Task 8 (H3): the MIDI writes change the composer's work, so
/// they run only through a preview, and a plan names their track.
#[test]
fn co_producer_writes_notes_only_through_a_preview() {
    let writes = [
        (
            "midi.write_notes",
            json!({"seq": 1, "lane": 2, "notes": "0:60:3840:100"}),
        ),
        (
            "midi.delete_notes",
            json!({"seq": 1, "lane": 2, "start": 0, "end": 61_440}),
        ),
        (
            "midi.move_notes",
            json!({"seq": 1, "lane": 2, "start": 0, "end": 61_440, "ticks": 960}),
        ),
        (
            "midi.set_notes",
            json!({"seq": 1, "lane": 2, "start": 0, "end": 61_440, "velocity": 90}),
        ),
        (
            "midi.write_controller",
            json!({"seq": 1, "lane": 2, "kind": "cc", "number": 1, "points": "0:10;960:20"}),
        ),
    ];
    for (id, params) in &writes {
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(
            m,
            format!(
                "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
            )
        );
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id}"
        );
        let mut untargeted = params.clone();
        untargeted.as_object_mut().unwrap().remove("lane");
        let e = preview(json!([{"id": id, "params": untargeted}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id}: {e:?}");
        assert!(
            e.message.contains("`seq`") && e.message.contains("`lane`"),
            "{id}: {e:?}"
        );
    }
    // The registry checks each value's type and range.
    for (id, params) in [
        (
            "midi.set_notes",
            json!({"seq": 1, "lane": 2, "start": 0, "end": 1, "channel": 17}),
        ),
        (
            "midi.write_controller",
            json!({"seq": 1, "lane": 2, "kind": "cc", "number": 128, "points": "0:1"}),
        ),
        (
            "midi.write_controller",
            json!({"seq": 1, "lane": 2, "kind": "aftertouch", "points": "0:1"}),
        ),
    ] {
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id}: {e:?}");
    }
}

/// A stems import makes a new project: for Co-Producer it is an add.
#[test]
fn co_producer_imports_stems_as_an_add() {
    let id = "file.import_stems";
    let spec = registry::find(id).expect("registered");
    assert_eq!(spec.class, Class::Refused, "the registry class stays");
    assert_eq!(effective_class(spec, &[]), Class::Add);
    let list = co_producer::list_json();
    let listed = list["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .expect("listed")
        .clone();
    assert_eq!(listed["class"], "add");
    assert!(!PREVIEWABLE.contains(&id));
    let dir = tempfile::tempdir().unwrap();
    for params in [
        json!({"path": dir.path()}),
        json!({"path": dir.path(), "tempo": "120", "leave_out": "Bass"}),
    ] {
        gate("command.run", run(id, params.clone())).unwrap_or_else(|e| panic!("{params}: {e:?}"));
    }
}

#[test]
fn media_import_onto_an_existing_track_is_refused() {
    let spec = registry::find("media.import").unwrap();
    assert_eq!(effective_class(spec, &[]), Class::Add);
    assert_eq!(
        effective_class(spec, &[("lane".into(), ArgValue::Int(0))]),
        Class::Refused
    );
    let (_dir, _, wav) = import_files();
    for params in [
        json!({"path": wav, "seq": 1, "lane": 2, "tick": 0}),
        json!({"path": wav, "lane": 0}),
        json!({"path": wav, "seq": 1, "lane": 1}),
    ] {
        let m = assert_code(
            "command.run",
            run("media.import", params.clone()),
            ErrorCode::NotAllowed,
        );
        assert!(m.contains("cannot run media.import"), "{params}: {m}");
    }
    // Without a `lane` the import goes on new tracks: still an add.
    for params in [
        json!({"path": wav}),
        json!({"path": wav, "seq": 1, "tick": 0}),
        json!({"path": wav, "lane": null}),
    ] {
        assert_eq!(
            gate("command.run", run("media.import", params.clone())),
            Ok(()),
            "{params}"
        );
    }
    // Hostile `lane`s: each is refused, none panics.
    for lane in [
        json!("2"),
        json!(1.5),
        json!(-1),
        json!(i64::MIN),
        json!(i64::MAX),
        json!(u64::MAX),
        json!(1e300),
        json!(true),
        json!([2]),
        json!({"lane": 2}),
    ] {
        let params = json!({"path": wav, "seq": 1, "lane": lane, "tick": 0});
        assert!(
            gate("command.run", run("media.import", params.clone())).is_err(),
            "{params}"
        );
    }
    assert_eq!(spec.class, Class::Add);
}

#[test]
fn track_duplicate_is_an_add() {
    let spec = registry::find("track.duplicate").unwrap();
    assert_eq!(effective_class(spec, &[]), Class::Add);
    for params in [json!({}), json!({"seq": 1, "lane": 2})] {
        gate("command.run", run("track.duplicate", params.clone()))
            .unwrap_or_else(|e| panic!("{params}: {e:?}"));
    }
    let list = co_producer::list_json();
    let listed = list["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "track.duplicate")
        .expect("listed")
        .clone();
    assert_eq!(listed["class"], "add");
    assert_eq!(spec.class, Class::Add);
}

/// The adds Co-Producer may run, sorted. The new tracks start empty,
/// `media.import` (without `lane`) puts audio on new tracks,
/// `mixer.new_bus` (without `strip`) is a free bus, `mixer.new_group` and
/// `mixer.new_vca` (without `strips`) an empty group or VCA,
/// `mixer.save_preset` a new file (`replace` is refused), and
/// `marker.add` is a marker. `file.import_midi` and `track.duplicate` copy
/// notes; gap slice Task 10's `sequence.duplicate` and `sequence.new` copy
/// tracks (a copy keeps its source's owner). A new add
/// fails `every_add_is_classified` until a reviewer classifies it here.
const CLASSIFIED_ADDS: &[&str] = &[
    "file.import_aaf",
    "file.import_dawproject",
    "file.import_midi",
    "file.import_stems",
    "looper.to_track",
    "marker.add",
    "media.import",
    "mixer.new_bus",
    "mixer.new_group",
    "mixer.new_vca",
    "mixer.save_preset",
    "sequence.duplicate",
    "sequence.new",
    "track.duplicate",
    "track.new_audio",
    "track.new_instrument",
    "track.new_midi",
    "track.new_plugin_instrument",
];

#[test]
fn every_add_is_classified() {
    let mut adds: Vec<&str> = COMMANDS
        .iter()
        .filter(|c| effective_class(c, &[]) == Class::Add)
        .map(|c| c.id)
        .collect();
    adds.sort_unstable();
    assert_eq!(adds, CLASSIFIED_ADDS, "classify every new add here");
    let mut sorted = CLASSIFIED_ADDS.to_vec();
    sorted.sort_unstable();
    assert_eq!(sorted, CLASSIFIED_ADDS, "keep the list sorted");
    // Every add of the registry is classified.
    for c in COMMANDS.iter().filter(|c| c.class == Class::Add) {
        assert!(CLASSIFIED_ADDS.contains(&c.id), "{}", c.id);
    }
}

#[test]
fn the_gate_admits_only_the_allow_list() {
    let dir = tempfile::tempdir().unwrap();
    let new_mid = dir.path().join("new.mid");
    let new_mid = new_mid.to_str().unwrap();
    let existing = dir.path().join("a.mid");
    std::fs::write(&existing, b"MThd").unwrap();
    let existing = existing.to_str().unwrap();
    for (cmd, params) in [
        ("ping", json!({})),
        ("commands.list", json!({})),
        ("state.get", json!({"target": "document"})),
        ("wait", json!({"condition": "stopped"})),
        ("command.run", json!({"id": "track.new_audio"})),
        (
            "command.run",
            run("file.export_midi", json!({"path": new_mid})),
        ),
        ("co_producer.begin", json!({"name": "x"})),
        ("co_producer.end", json!({})),
        ("co_producer.status", json!({"window": 3})),
        ("ui.screenshot", json!({})),
        ("ui.screenshot", json!({"scale": 1.0, "window": "key"})),
        ("command.run", run("transport.loop", json!({"on": true}))),
        (
            "command.run",
            run("mixer.new_bus", json!({"name": "Drums"})),
        ),
    ] {
        assert_eq!(gate(cmd, params.clone()), Ok(()), "{cmd} {params}");
    }
    for (cmd, params) in [
        ("ui.click", json!({"point": {"x": 1, "y": 2}})),
        (
            "ui.drag",
            json!({"from": {"x": 1, "y": 2}, "to": {"x": 3, "y": 4}}),
        ),
        ("ui.key", json!({"key": "space"})),
        ("ui.tree", json!({})),
        ("app.open", json!({"path": "/tmp/a.vizdaw"})),
        ("app.quit", json!({})),
        ("app.new_demo", json!({})),
        ("state.get", json!({"target": "input"})),
        ("command.run", json!({"id": "media.compact"})),
        ("command.run", json!({"id": "transport.record"})),
        (
            "command.run",
            run("keys.save", json!({"path": "/tmp/k.vizkeys"})),
        ),
        (
            "command.run",
            run("file.save_as", json!({"path": "/tmp/a.vizdaw"})),
        ),
        (
            "command.run",
            run("settings.co_producer", json!({"on": false})),
        ),
        (
            "command.run",
            run("file.open_copy", json!({"path": "/tmp/a.vizdaw"})),
        ),
        ("command.run", run("mixer.new_bus", json!({"strip": 3}))),
        ("command.run", json!({"id": "edit.undo"})),
        ("command.run", json!({"id": "file.save"})),
    ] {
        assert_code(cmd, params, ErrorCode::NotAllowed);
    }
    let m = assert_code(
        "command.run",
        run("track.delete", json!({"seq": 1, "lane": 1})),
        ErrorCode::NotAllowed,
    );
    assert!(
        m.contains("track.delete changes your work")
            && m.contains("co_producer.preview")
            && m.contains("composer's yes"),
        "{m}"
    );
    assert_code(
        "command.run",
        run("region.normalize", json!({"peak_db": "-1"})),
        ErrorCode::NotAllowed,
    );
    let m = assert_code(
        "command.run",
        run(
            "file.export_midi",
            json!({"path": new_mid, "replace": true}),
        ),
        ErrorCode::NotAllowed,
    );
    assert!(m.contains("Co-Producer never replaces a file."), "{m}");
    // A MIDI import into a new project is an add, so it is admitted.
    assert_eq!(
        gate(
            "command.run",
            run(
                "file.import_midi",
                json!({"path": existing, "new_project": true}),
            ),
        ),
        Ok(())
    );
    // An outward path that exists never reaches the app.
    let m = assert_code(
        "command.run",
        run("file.export_midi", json!({"path": existing})),
        ErrorCode::NotAllowed,
    );
    assert!(m.contains(existing), "{m}");
    for params in [
        json!({"path": "/tmp/shot.png"}),
        json!({"live": true}),
        json!({"scale": 1.5}),
        json!({"scale": 4.0}),
    ] {
        assert_code("ui.screenshot", params, ErrorCode::InvalidParams);
    }
}

fn preview(commands: Value) -> Result<(), ControlError> {
    gate("co_producer.preview", json!({ "commands": commands }))
}

#[test]
fn plans_check_every_command() {
    let rename = json!({"id": "track.rename", "params": {"seq": 1, "lane": 2, "name": "Vox"}});
    assert_eq!(preview(json!([rename])), Ok(()));
    match validate(&req(
        "co_producer.preview",
        json!({"commands": [rename], "window": 4}),
    ))
    .unwrap()
    {
        core_control::Command::CoProducerPreview { plan, window } => {
            assert_eq!(
                plan,
                vec![Planned {
                    id: "track.rename".into(),
                    args: vec![
                        ("seq".into(), ArgValue::Int(1)),
                        ("lane".into(), ArgValue::Int(2)),
                        ("name".into(), ArgValue::Text("Vox".into())),
                    ],
                }]
            );
            assert_eq!(window, Some(core_control::params::WindowRef::Number(4)));
        }
        other => panic!("{other:?}"),
    }
    // Ruling 6's five pass with explicit targets.
    assert_eq!(
        preview(json!([
            {"id": "track.delete", "params": {"seq": 0, "lane": 0}},
            {"id": "edit.undo"},
            {"id": "edit.redo", "params": null},
            {"id": "file.save", "params": {}},
            rename,
        ])),
        Ok(())
    );
    let many: Vec<Value> = (0..MAX_PLAN + 1)
        .map(|_| json!({"id": "edit.undo"}))
        .collect();
    let full: Vec<Value> = (0..MAX_PLAN).map(|_| json!({"id": "edit.undo"})).collect();
    assert_eq!(preview(json!(full)), Ok(()));
    let huge = "x".repeat(70_000);
    for (commands, code) in [
        (json!([]), ErrorCode::InvalidParams),
        (json!(many), ErrorCode::InvalidParams),
        (json!("edit.undo"), ErrorCode::InvalidParams),
        (json!({"id": "edit.undo"}), ErrorCode::InvalidParams),
        (json!(["edit.undo"]), ErrorCode::InvalidParams),
        (json!([{"params": {}}]), ErrorCode::InvalidParams),
        (json!([{"id": 5}]), ErrorCode::InvalidParams),
        (
            json!([{"id": "edit.undo", "extra": 1}]),
            ErrorCode::InvalidParams,
        ),
        (
            json!([{"id": "track.rename", "params": "seq=1"}]),
            ErrorCode::InvalidParams,
        ),
        (
            json!([{"id": "track.rename", "params": {"seq": 1, "lane": 2, "name": huge}}]),
            ErrorCode::InvalidParams,
        ),
        (
            json!([{"id": "track.rename", "params": {"seq": -1, "lane": 2, "name": "x"}}]),
            ErrorCode::InvalidParams,
        ),
        (
            json!([{"id": "edit.undo", "params": {"count": 2}}]),
            ErrorCode::InvalidParams,
        ),
        (json!([{"id": "file.print"}]), ErrorCode::UnknownId),
        (json!([{"id": huge}]), ErrorCode::InvalidParams),
        (json!([{"id": "track.new_audio"}]), ErrorCode::NotAllowed),
        (json!([{"id": "media.compact"}]), ErrorCode::NotAllowed),
        (
            json!([{"id": "file.export_midi", "params": {"path": "/tmp/n.mid"}}]),
            ErrorCode::NotAllowed,
        ),
    ] {
        let e = preview(commands.clone()).unwrap_err();
        assert_eq!(e.code, code, "{commands}: {}", e.message);
    }
    for params in [
        json!({"seq": 1, "name": "x"}),
        json!({"lane": 1, "name": "x"}),
        json!({"name": "x"}),
    ] {
        let e = preview(json!([{"id": "track.rename", "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{}", e.message);
        assert!(
            e.message.contains("name the track's `seq` and `lane`"),
            "{}",
            e.message
        );
    }
    let e = preview(json!([{"id": "track.delete", "params": {"seq": 1}}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams, "{}", e.message);
    // Gap slice Task 17: Normalize previews in its own branch, on named
    // regions only, never the composer's selection.
    let e = preview(json!([{"id": "region.normalize", "params": {"peak_db": "-1"}}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(
        e.message
            .contains("name the regions' `events` and the `peak_db`"),
        "{}",
        e.message
    );
    assert_eq!(
        preview(json!([{"id": "region.normalize", "params": {"events": "4", "peak_db": "-1"}}])),
        Ok(())
    );
    // Plan 8d Ruling 1: a new bus fed by a strip now previews.
    assert_eq!(
        preview(json!([{"id": "mixer.new_bus", "params": {"strip": 2}}])),
        Ok(())
    );
    let e =
        preview(json!([{"id": "file.save", "params": {"path": "/tmp/Other.vizdaw"}}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert_eq!(
        e.message,
        "Co-Producer saves only over the song's own file."
    );
    // A bad command anywhere in the plan refuses the whole plan.
    let e = preview(
        json!([{"id": "edit.undo"}, {"id": "region.normalize", "params": {"peak_db": "-1"}}]),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    // Apply checks its plan the same way.
    let token = "0123456789abcdef0123456789abcdef";
    assert_eq!(
        gate(
            "co_producer.apply",
            json!({"token": token, "commands": [{"id": "edit.undo"}]})
        ),
        Ok(())
    );
    let e = gate(
        "co_producer.apply",
        json!({"token": token, "commands": [{"id": "region.normalize", "params": {"peak_db": "-1"}}]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    for (cmd, params) in [
        ("co_producer.preview", json!({})),
        (
            "co_producer.preview",
            json!({"commands": [{"id": "edit.undo"}], "extra": 1}),
        ),
        (
            "co_producer.preview",
            json!({"commands": [{"id": "edit.undo"}], "window": 0}),
        ),
        (
            "co_producer.preview",
            json!({"commands": [{"id": "edit.undo"}], "window": "front"}),
        ),
        ("co_producer.apply", json!({"token": token})),
        (
            "co_producer.apply",
            json!({"commands": [{"id": "edit.undo"}]}),
        ),
    ] {
        assert_code(cmd, params, ErrorCode::InvalidParams);
    }
}

#[test]
fn apply_checks_its_token() {
    let plan = json!([{"id": "edit.undo"}]);
    let good = "0123456789abcdef0123456789abcdef";
    assert_eq!(good.len(), 32);
    for token in [
        json!(&good[..31]),
        json!(format!("{good}0")),
        json!(good.to_uppercase()),
        json!(format!("{}\0", &good[..31])),
        json!(format!("{}g", &good[..31])),
        json!(""),
        json!("x".repeat(70_000)),
        json!(12345),
        json!(true),
        json!([good]),
    ] {
        let m = assert_code(
            "co_producer.apply",
            json!({"token": token, "commands": plan}),
            ErrorCode::InvalidParams,
        );
        assert!(m.starts_with("co_producer.apply:"), "{m}");
    }
}

#[test]
fn begin_checks_its_name() {
    for name in ["x", "set up a drum bus", &"é".repeat(200), "  padded  "] {
        assert_eq!(
            gate("co_producer.begin", json!({"name": name})),
            Ok(()),
            "{name}"
        );
    }
    match validate(&req("co_producer.begin", json!({"name": "  Drum bus "}))).unwrap() {
        core_control::Command::CoProducerBegin {
            name,
            asked,
            window,
        } => {
            assert_eq!(name, "Drum bus");
            assert_eq!(asked, None);
            assert_eq!(window, None);
        }
        other => panic!("{other:?}"),
    }
    for name in [
        json!(""),
        json!("   "),
        json!("x".repeat(201)),
        json!("x".repeat(70_000)),
        json!("a\0b"),
        json!("a\nb"),
        json!("a\u{202e}b"),
        json!("a\u{2028}b"),
        json!("a\u{200f}b"),
        json!("a\u{85}b"),
        json!(5),
        json!(null),
        json!(["x"]),
    ] {
        assert_code(
            "co_producer.begin",
            json!({"name": name}),
            ErrorCode::InvalidParams,
        );
    }
    for (cmd, params) in [
        ("co_producer.begin", json!({})),
        ("co_producer.begin", json!({"name": "x", "extra": 1})),
        ("co_producer.begin", json!({"name": "x", "window": -1})),
        ("co_producer.end", json!({"name": "x"})),
        ("co_producer.end", json!({"window": 0})),
        ("co_producer.status", json!({"window": true})),
        ("co_producer.status", json!({"extra": "x"})),
    ] {
        assert_code(cmd, params, ErrorCode::InvalidParams);
    }
}

fn assert_refused(path: &Path, rule: Output) {
    let e = check_output(path, rule).unwrap_err();
    assert_eq!(
        e.code,
        ErrorCode::NotAllowed,
        "{}: {}",
        path.display(),
        e.message
    );
    assert!(
        e.message.contains(&*path.to_string_lossy()),
        "{} is not named in {:?}",
        path.display(),
        e.message
    );
}

#[test]
fn outward_paths_never_replace() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mid = Output::NewFile(&["mid"]);
    let existing = dir.join("old.mid");
    std::fs::write(&existing, b"MThd").unwrap();
    let link = dir.join("link.mid");
    if !support::test_symlink(&existing, &link) {
        eprintln!("{}", support::NO_SYMLINK);
        return;
    }
    let dangling = dir.join("dangling.mid");
    if !support::test_symlink(dir.join("nowhere.mid"), &dangling) {
        eprintln!("{}", support::NO_SYMLINK);
        return;
    }
    let folder = dir.join("folder.mid");
    std::fs::create_dir(&folder).unwrap();
    std::fs::create_dir(dir.join("a")).unwrap();
    let package = dir.join("Song.vizdaw");
    std::fs::create_dir_all(package.join("Media")).unwrap();
    let upper = dir.join("Other.VIZDAW");
    std::fs::create_dir(&upper).unwrap();
    let into_package = dir.join("x");
    if !support::test_symlink(&package, &into_package) {
        eprintln!("{}", support::NO_SYMLINK);
        return;
    }
    let dir_link = dir.join("dirlink");
    if !support::test_symlink(dir, &dir_link) {
        eprintln!("{}", support::NO_SYMLINK);
        return;
    }
    for p in [
        existing.clone(),
        link,
        dangling,
        folder,
        dir.join("a").join("..").join("b.mid"),
        Path::new("b.mid").to_path_buf(),
        package.join("out.mid"),
        upper.join("out.mid"),
        package.join("Media").join("new.mid"),
        into_package.join("Media").join("new.mid"),
        dir_link.join("new.mid"),
        dir.join("missing").join("new.mid"),
        dir.join("new.wav"),
        dir.join(".mid"),
        dir.join(".hidden.mid"),
        existing.join("new.mid"),
        Path::new("/").to_path_buf(),
    ] {
        assert_refused(&p, mid);
    }
    assert_eq!(check_output(&dir.join("new.mid"), mid), Ok(()));
    assert_eq!(check_output(&dir.join("a").join("new.mid"), mid), Ok(()));
    let audio = Output::NewFile(&["wav", "aif", "aiff", "caf"]);
    assert_eq!(check_output(&dir.join("mix.aiff"), audio), Ok(()));
    assert_refused(&dir.join("mix.mid"), audio);
    // Into a folder: an existing, real folder outside any package.
    assert_eq!(check_output(dir, Output::IntoFolder), Ok(()));
    assert_eq!(check_output(&dir.join("a"), Output::IntoFolder), Ok(()));
    for p in [
        existing.clone(),
        dir_link.clone(),
        dir.join("missing"),
        package.clone(),
        package.join("Media"),
        into_package.join("Media"),
        upper.clone(),
        dir.join("a").join(".."),
        Path::new("a").to_path_buf(),
    ] {
        assert_refused(&p, Output::IntoFolder);
    }
    // Which rule each outward command's `path` has.
    let text = |k: &str, v: &str| (k.to_string(), ArgValue::Text(v.into()));
    assert_eq!(
        output("file.bounce", &[text("source", "stems")]),
        Some(Output::IntoFolder)
    );
    assert_eq!(output("file.export_for_daw", &[]), Some(Output::IntoFolder));
    assert_eq!(output("file.export_aaf", &[]), Some(Output::IntoFolder));
    assert!(matches!(
        output("file.bounce", &[]),
        Some(Output::NewFile(_))
    ));
    assert!(matches!(
        output("file.bounce", &[text("source", "selection")]),
        Some(Output::NewFile(_))
    ));
    assert_eq!(
        output("file.bounce", &[text("format", "caf")]),
        Some(Output::NewFile(&["caf"]))
    );
    assert_eq!(
        output("file.export_midi", &[]),
        Some(Output::NewFile(&["mid"]))
    );
    assert_eq!(
        output("file.export_dawproject", &[]),
        Some(Output::NewFile(&["dawproject"]))
    );
    // Plan 8c: every track (no `lanes`) goes into a folder; see
    // `midi_clips_for_several_tracks_go_into_a_folder`.
    assert_eq!(
        output("file.export_midi_clip", &[]),
        Some(Output::IntoFolder)
    );
    for id in [
        "track.new_audio",
        "file.import_midi",
        "media.import",
        "file.save",
    ] {
        assert_eq!(output(id, &[]), None, "{id}");
    }
    // Review I1: a path not in normal form is refused before any link or
    // "already there" check, since a final `/` or `/.` makes the system
    // follow a link (a dangling one into a package, or a folder link).
    let pkg_target = dir.join("pkg_dangle.mid");
    if !support::test_symlink(package.join("target.mid"), &pkg_target) {
        eprintln!("{}", support::NO_SYMLINK);
        return;
    }
    let with = |p: &Path, tail: &str| std::path::PathBuf::from(format!("{}{tail}", p.display()));
    for (p, rule) in [
        (with(&pkg_target, "/"), mid),
        (with(&pkg_target, "/."), mid),
        (with(&dir.join("new.mid"), "/"), mid),
        (with(&dir_link, "/"), Output::IntoFolder),
        (with(&dir_link, "/."), Output::IntoFolder),
        (with(dir, "/"), Output::IntoFolder),
        (with(dir, "/./a"), Output::IntoFolder),
        (with(dir, "//a"), Output::IntoFolder),
        (with(dir, "/a/../a"), Output::IntoFolder),
        (with(dir, "/a/../new.mid"), mid),
        (Path::new("/.").to_path_buf(), Output::IntoFolder),
        (Path::new("/.").to_path_buf(), mid),
    ] {
        let e = check_output(&p, rule).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::NotAllowed,
            "{}: {}",
            p.display(),
            e.message
        );
        assert!(e.message.contains(&*p.to_string_lossy()), "{}", e.message);
    }
    let e = check_output(&with(&pkg_target, "/"), mid).unwrap_err();
    assert!(e.message.contains("normal form"), "{}", e.message);
    let e = gate(
        "command.run",
        run(
            "file.export_midi",
            json!({"path": format!("{}/", pkg_target.display())}),
        ),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAllowed, "{}", e.message);
    let e = gate(
        "command.run",
        run(
            "file.export_for_daw",
            json!({"path": format!("{}/.", dir_link.display())}),
        ),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAllowed, "{}", e.message);
    assert!(
        std::fs::symlink_metadata(package.join("target.mid")).is_err(),
        "nothing was made in the package"
    );
    // A link as the folder is refused as a link, whichever rule.
    for (p, rule) in [
        (dir_link.join("new.mid"), mid),
        (dir_link.clone(), Output::IntoFolder),
    ] {
        let e = check_output(&p, rule).unwrap_err();
        assert!(e.message.contains("is a link"), "{}", e.message);
    }
    // Through the gate: the stems folder must exist, a mix file must not.
    let d = dir.to_str().unwrap();
    assert_eq!(
        gate(
            "command.run",
            run(
                "file.bounce",
                json!({"source": "stems", "strips": "1", "path": d})
            )
        ),
        Ok(())
    );
    assert_code(
        "command.run",
        run("file.bounce", json!({"path": d})),
        ErrorCode::NotAllowed,
    );
    assert_code(
        "command.run",
        run(
            "file.export_aaf",
            json!({"path": package.to_str().unwrap()}),
        ),
        ErrorCode::NotAllowed,
    );
    assert_code(
        "command.run",
        run(
            "file.export_dawproject",
            json!({"path": package.join("x.dawproject").to_str().unwrap()}),
        ),
        ErrorCode::NotAllowed,
    );
}

#[test]
fn the_filtered_list_has_classes() {
    let list = co_producer::list_json();
    let commands = list["commands"].as_array().unwrap();
    let want = COMMANDS
        .iter()
        .filter(|c| effective_class(c, &[]) != Class::Refused)
        .filter(|c| !InSong::default().hides(c.id))
        .count();
    assert_eq!(commands.len(), want);
    let mut previewable = Vec::new();
    for c in commands {
        let id = c["id"].as_str().unwrap();
        let spec = registry::find(id).unwrap();
        assert_ne!(effective_class(spec, &[]), Class::Refused, "{id}");
        assert_eq!(c["class"], effective_class(spec, &[]).name(), "{id}");
        assert!(c["params"].is_array() && c["title"].is_string(), "{c}");
        if c["previewable"] == json!(true) {
            previewable.push(id);
        } else {
            assert_eq!(c["previewable"], json!(false), "{id}");
        }
    }
    previewable.sort_unstable();
    let mut six = PREVIEWABLE.to_vec();
    six.retain(|id| !InSong::default().hides(id));
    six.sort_unstable();
    assert_eq!(previewable, six);
    assert!(commands.iter().all(|c| c["id"] != "ui.theme"));
    // The developer list carries every command's class too.
    let all = registry::list_json();
    for c in all["commands"].as_array().unwrap() {
        let spec = registry::find(c["id"].as_str().unwrap()).unwrap();
        assert_eq!(c["class"], spec.class.name());
    }
}

#[test]
fn canonical_text_is_order_and_value_exact() {
    let rename = |name: &str| Planned {
        id: "track.rename".into(),
        args: vec![
            ("seq".into(), ArgValue::Int(1)),
            ("lane".into(), ArgValue::Int(2)),
            ("name".into(), ArgValue::Text(name.into())),
        ],
    };
    let undo = Planned {
        id: "edit.undo".into(),
        args: vec![],
    };
    let a = [rename("Vox"), undo.clone()];
    let b = [undo.clone(), rename("Vox")];
    let c = [rename("Vox2"), undo.clone()];
    assert_eq!(canonical(&a), canonical(&a.clone()));
    assert_ne!(canonical(&a), canonical(&b));
    assert_ne!(canonical(&a), canonical(&c));
    let flag = Planned {
        id: "x".into(),
        args: vec![("on".into(), ArgValue::Flag(true))],
    };
    let text = Planned {
        id: "x".into(),
        args: vec![("on".into(), ArgValue::Text("true".into()))],
    };
    assert_ne!(canonical(&[flag]), canonical(&[text]));
    // A name cannot forge a second command.
    let forged = [rename("Vox\"},{\"id\":\"edit.undo")];
    assert_ne!(canonical(&forged), canonical(&a));
    let v: Value = serde_json::from_str(&canonical(&a)).unwrap();
    assert_eq!(v[0]["id"], "track.rename");
}

#[test]
fn new_registry_entries_have_their_class() {
    for id in ["track.make_mine", "mixer.make_mine", "window.song_notes"] {
        assert_eq!(registry::find(id).unwrap().class, Class::Refused, "{id}");
    }
    // Make Mine stays refused; Song Notes is a read for Co-Producer.
    let song_notes = registry::find("window.song_notes").unwrap();
    assert_eq!(effective_class(song_notes, &[]), Class::Read);
    assert_eq!(
        registry::find("mixer.set_colour").unwrap().class,
        Class::Change
    );
    let list = co_producer::list_json();
    let commands = list["commands"].as_array().unwrap();
    for id in ["track.make_mine", "mixer.make_mine"] {
        assert!(commands.iter().all(|c| c["id"] != id), "{id} is listed");
    }
    assert!(commands.iter().any(|c| c["id"] == "window.song_notes"));
    let colour = commands
        .iter()
        .find(|c| c["id"] == "mixer.set_colour")
        .expect("mixer.set_colour is listed");
    assert_eq!(colour["previewable"], json!(true));
    assert_eq!(colour["class"], "change");
}

#[test]
fn set_colour_only_through_a_preview() {
    let m = assert_code(
        "command.run",
        run("mixer.set_colour", json!({"strip": 2, "colour": "blue"})),
        ErrorCode::NotAllowed,
    );
    assert_eq!(
        m,
        "mixer.set_colour changes your work: preview it with co_producer.preview and apply it with the composer's yes."
    );
    assert_eq!(
        preview(json!([
            {"id": "mixer.set_colour", "params": {"strip": 2, "colour": "blue"}}
        ])),
        Ok(())
    );
    for colour in [
        "none", "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink",
    ] {
        assert_eq!(
            preview(json!([
                {"id": "mixer.set_colour", "params": {"strip": 1, "colour": colour}}
            ])),
            Ok(()),
            "{colour}"
        );
    }
    for params in [
        json!({"strip": 2, "colour": "mauve"}),
        json!({"strip": 2}),
        json!({"colour": "blue"}),
        json!({"strip": 0, "colour": "blue"}),
        json!({"strip": "2", "colour": "blue"}),
        json!({"strip": 2, "colour": 3}),
        json!({"strip": 2, "colour": "blue", "extra": 1}),
    ] {
        assert_code(
            "command.run",
            run("mixer.set_colour", params.clone()),
            ErrorCode::InvalidParams,
        );
        let e = preview(json!([{"id": "mixer.set_colour", "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{}", e.message);
    }
}

fn export(params: Value) -> Result<(), ControlError> {
    gate("co_producer.export_folder", params)
}

#[test]
fn export_folder_parent_is_checked() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let plain = dir.join("Exports");
    std::fs::create_dir(&plain).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, b"x").unwrap();
    let link = dir.join("link");
    if !support::test_symlink(&plain, &link) {
        eprintln!("{}", support::NO_SYMLINK);
        return;
    }
    let package = dir.join("X.vizdaw");
    std::fs::create_dir_all(package.join("Media")).unwrap();
    let upper = dir.join("x.VIZDAW");
    std::fs::create_dir_all(upper.join("sub")).unwrap();
    let linked_parent = dir.join("up");
    if !support::test_symlink(&upper, &linked_parent) {
        eprintln!("{}", support::NO_SYMLINK);
        return;
    }
    let s = |p: &Path| p.to_str().unwrap().to_string();
    for (parent, reason) in [
        ("Exports".to_string(), "absolute"),
        (s(&dir.join("Exports").join("..").join("Exports")), "`..`"),
        (s(&file), "not a folder"),
        (s(&link), "is a link"),
        (s(&package.join("Media")), "inside a project package"),
        (s(&package), "inside a project package"),
        (s(&linked_parent.join("sub")), "inside a project package"),
    ] {
        let e = export(json!({"what": "stems", "parent": parent})).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotAllowed, "{parent}: {}", e.message);
        assert!(e.message.contains(&parent), "{parent}: {}", e.message);
        assert!(e.message.contains(reason), "{parent}: {}", e.message);
    }
    assert_eq!(
        export(json!({"what": "stems", "parent": s(&plain)})),
        Ok(())
    );
    assert_eq!(export(json!({"what": "mix"})), Ok(()));
    assert_eq!(export(json!({"what": "other_daw", "window": 2})), Ok(()));
    match validate(&req(
        "co_producer.export_folder",
        json!({"what": "midi", "parent": s(&plain), "window": "key"}),
    ))
    .unwrap()
    {
        core_control::Command::CoProducerExportFolder {
            what,
            parent,
            window,
        } => {
            assert_eq!(what, core_control::request::ExportWhat::Midi);
            assert_eq!(parent.as_deref(), Some(plain.as_path()));
            assert_eq!(window, Some(core_control::params::WindowRef::Key));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn export_what_parses_and_labels() {
    use core_control::request::ExportWhat;
    for (s, what, label) in [
        ("stems", ExportWhat::Stems, "Stems"),
        ("mix", ExportWhat::Mix, "Mix"),
        ("selection", ExportWhat::Selection, "Selection"),
        ("midi", ExportWhat::Midi, "MIDI"),
        ("dawproject", ExportWhat::Dawproject, "DAWproject"),
        ("aaf", ExportWhat::Aaf, "AAF"),
        ("other_daw", ExportWhat::OtherDaw, "Other DAW"),
    ] {
        assert_eq!(ExportWhat::parse(s), Some(what), "{s}");
        assert_eq!(what.label(), label);
    }
    for s in ["", "Stems", "video", "other daw", "mix "] {
        assert_eq!(ExportWhat::parse(s), None, "{s:?}");
    }
}

#[test]
fn new_calls_refuse_hostile_input() {
    use core_control::request::{MAX_ASKED, MAX_NOTE, MAX_NOTE_LINES};
    assert_eq!((MAX_ASKED, MAX_NOTE, MAX_NOTE_LINES), (500, 2000, 20));
    let lines = |n: usize| vec!["line"; n].join("\n");
    for text in [
        json!("x"),
        json!("x".repeat(2000)),
        json!(lines(20)),
        json!("the composer wants the drums dry in the verse"),
    ] {
        assert_eq!(gate("co_producer.note", json!({"text": text})), Ok(()));
    }
    match validate(&req(
        "co_producer.note",
        json!({"text": "a\nb", "window": 4}),
    ))
    .unwrap()
    {
        core_control::Command::CoProducerNote { text, window } => {
            assert_eq!(text, "a\nb");
            assert_eq!(window, Some(core_control::params::WindowRef::Number(4)));
        }
        other => panic!("{other:?}"),
    }
    for params in [
        json!({}),
        json!({"text": ""}),
        json!({"text": "   "}),
        json!({"text": "x".repeat(2001)}),
        json!({"text": "x".repeat(70_000)}),
        json!({"text": lines(21)}),
        json!({"text": "a\0b"}),
        json!({"text": "a\rb"}),
        json!({"text": "a\tb"}),
        json!({"text": "a\u{85}b"}),
        json!({"text": "a\u{202E}b"}),
        json!({"text": "a\u{2028}b"}),
        json!({"text": "a\u{2029}b"}),
        json!({"text": "a\u{200F}b"}),
        json!({"text": 5}),
        json!({"text": null}),
        json!({"text": ["x"]}),
        json!({"text": "x", "extra": 1}),
        json!({"text": "x", "window": 0}),
    ] {
        assert_code("co_producer.note", params, ErrorCode::InvalidParams);
    }
    // `asked` on begin.
    for params in [
        json!({"name": "x", "asked": "x".repeat(501)}),
        json!({"name": "x", "asked": "x".repeat(70_000)}),
        json!({"name": "x", "asked": "a\0b"}),
        json!({"name": "x", "asked": "a\rb"}),
        json!({"name": "x", "asked": "a\u{202E}b"}),
        json!({"name": "x", "asked": "a\u{2028}b"}),
        json!({"name": "x", "asked": 5}),
        json!({"name": "x", "asked": ["x"]}),
    ] {
        assert_code("co_producer.begin", params, ErrorCode::InvalidParams);
    }
    let asked = |a: Value| match validate(&req(
        "co_producer.begin",
        json!({"name": "Drum bus", "asked": a}),
    ))
    .unwrap()
    {
        core_control::Command::CoProducerBegin { name, asked, .. } => {
            assert_eq!(name, "Drum bus");
            asked
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(asked(json!("two\nlines")), Some("two lines".into()));
    assert_eq!(asked(json!("  padded \n")), Some("padded".into()));
    assert_eq!(asked(json!("x".repeat(500))), Some("x".repeat(500)));
    assert_eq!(asked(json!(null)), None);
    assert_eq!(asked(json!("   ")), None);
    assert_eq!(
        gate(
            "co_producer.begin",
            json!({"name": "x", "asked": "put my drums on a bus"})
        ),
        Ok(())
    );
    // `export_folder`.
    for params in [
        json!({"what": "video"}),
        json!({}),
        json!({"parent": "/tmp"}),
        json!({"what": 3}),
        json!({"what": "Stems"}),
        json!({"what": "stems", "parent": "/".repeat(70_000)}),
        json!({"what": "stems", "parent": format!("/{}", "x".repeat(70_000))}),
        json!({"what": "stems", "parent": "/tmp/a\0b"}),
        json!({"what": "stems", "parent": 5}),
        json!({"what": "stems", "extra": true}),
        json!({"what": "stems", "window": -2}),
    ] {
        assert_code(
            "co_producer.export_folder",
            params,
            ErrorCode::InvalidParams,
        );
    }
    // `notes`.
    assert_eq!(gate("co_producer.notes", json!({})), Ok(()));
    assert_eq!(gate("co_producer.notes", json!({"window": "main"})), Ok(()));
    for params in [
        json!({"extra": 1}),
        json!({"window": true}),
        json!({"text": "x"}),
    ] {
        assert_code("co_producer.notes", params, ErrorCode::InvalidParams);
    }
}

#[test]
fn new_calls_only_on_the_co_producer_socket() {
    use core_control::client::{CallError, Client};
    use core_control::server::{Config, Server};
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let dev = Server::start(&sock, Config::default()).unwrap();
    let mut c = Client::connect(&sock).unwrap();
    let long = std::time::Duration::from_secs(20);
    for (cmd, params) in [
        ("co_producer.notes", json!({})),
        ("co_producer.note", json!({"text": "x"})),
        ("co_producer.export_folder", json!({"what": "stems"})),
    ] {
        match c.call(cmd, params, long) {
            Err(CallError::Reply(e)) => {
                assert_eq!(e.code, ErrorCode::NotAllowed, "{cmd}: {e}");
                assert!(e.message.contains("only on the Co-Producer socket"), "{e}");
            }
            other => panic!("{cmd}: {other:?}"),
        }
    }
    assert!(dev.next_call().is_none(), "the app never sees them");
}

/// Plan 8b Task 6 (Ruling 11): a fake peer hook for the server.
fn fake_peer(_fd: core_control::transport::RawPeer) -> Option<[u32; 8]> {
    Some([1, 2, 3, 4, 5, 6, 7, 8])
}

/// A private socket folder under `/tmp`, as `server.rs`'s tests make.
#[cfg(unix)]
fn private_tmp() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::Builder::new()
        .prefix("vzc")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}

/// A short folder under the temporary folder, as `server.rs`'s tests
/// make; the server makes its socket's directory private in it.
#[cfg(windows)]
fn private_tmp() -> tempfile::TempDir {
    let d = tempfile::Builder::new().prefix("vzc").tempdir().unwrap();
    core_fsafe::make_private_dir(d.path()).unwrap();
    d
}

/// Sends one `co_producer.status` on `stream` and answers it from
/// `server`; returns the call the app saw.
fn one_call(
    server: &core_control::server::Server,
    stream: &mut core_control::transport::Stream,
) -> core_control::server::Call {
    use std::io::{BufRead, BufReader, Write};
    let line =
        core_control::protocol::request_line(&RequestId::Num(1), "co_producer.status", &json!({}));
    stream.write_all(format!("{line}\n").as_bytes()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let call = loop {
        if let Some(c) = server.next_call() {
            break c;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the call never arrived"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert!(server.reply(call.token, Ok(json!({"request": null}))));
    let mut reply = String::new();
    BufReader::new(stream.try_clone().unwrap())
        .read_line(&mut reply)
        .unwrap();
    assert!(reply.contains("\"ok\":true"), "{reply}");
    call
}

#[test]
fn the_peer_reaches_every_call() {
    use core_control::server::{Config, Role, Server};
    use core_control::transport::Stream;
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let server = Server::start(
        &sock,
        Config {
            role: Role::CoProducer,
            peer: Some(fake_peer),
            ..Config::default()
        },
    )
    .unwrap();
    let mut first = Stream::connect(&sock).unwrap();
    let a = one_call(&server, &mut first);
    let b = one_call(&server, &mut first);
    assert_eq!(a.audit_token, Some([1, 2, 3, 4, 5, 6, 7, 8]));
    assert_eq!(b.audit_token, a.audit_token);
    assert_eq!(a.conn, b.conn, "one connection, one number");
    let mut second = Stream::connect(&sock).unwrap();
    let c = one_call(&server, &mut second);
    assert_ne!(c.conn, a.conn, "a new connection, a new number");
    assert_eq!(c.audit_token, a.audit_token);
    drop(server);

    // No hook: no token.
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let server = Server::start(
        &sock,
        Config {
            role: Role::CoProducer,
            ..Config::default()
        },
    )
    .unwrap();
    assert!(Config::default().peer.is_none());
    let mut s = Stream::connect(&sock).unwrap();
    assert_eq!(one_call(&server, &mut s).audit_token, None);
}

#[test]
fn apply_takes_a_client_label() {
    use core_control::request::{Command, MAX_CLIENT_LABEL};
    let token = "0123456789abcdef0123456789abcdef";
    let plan = json!([{"id": "edit.undo"}]);
    let parsed = |client: Value| {
        validate(&req(
            "co_producer.apply",
            json!({"token": token, "commands": plan, "client": client}),
        ))
    };
    match parsed(json!("  Helper Chat ")).unwrap() {
        Command::CoProducerApply { client, .. } => {
            assert_eq!(client.as_deref(), Some("Helper Chat"))
        }
        other => panic!("{other:?}"),
    }
    match validate(&req(
        "co_producer.apply",
        json!({"token": token, "commands": plan}),
    ))
    .unwrap()
    {
        Command::CoProducerApply { client, .. } => assert_eq!(client, None),
        other => panic!("{other:?}"),
    }
    assert_eq!(MAX_CLIENT_LABEL, 100);
    assert!(parsed(json!("a".repeat(100))).is_ok());
    for bad in [
        json!("a".repeat(101)),
        json!("Helper\0Chat"),
        json!("Helper \u{202E}Chat"),
        json!("Helper\nChat"),
        json!("x".repeat(70_000)),
        json!(12),
        json!(true),
        json!(["Helper Chat"]),
    ] {
        let e = parsed(bad.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{bad}: {}", e.message);
    }
    // The gate admits it as before.
    assert_eq!(
        gate(
            "co_producer.apply",
            json!({"token": token, "commands": plan, "client": "Helper Chat"})
        ),
        Ok(())
    );
}

#[test]
fn the_answer_hook_is_never_co_producers() {
    use core_control::client::{CallError, Client};
    use core_control::server::{Config, Role, Server};
    let spec = registry::find("settings.co_producer_answer").expect("the test hook is registered");
    assert_eq!(spec.class, Class::Refused);
    assert!(!spec.menu_item);
    let names: Vec<&str> = spec.params.iter().map(|p| p.name).collect();
    assert_eq!(names, ["allow", "always", "confirm"]);
    assert!(spec.params[0].required && !spec.params[1].required && !spec.params[2].required);
    let list = co_producer::list_json();
    assert!(
        list["commands"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["id"] != "settings.co_producer_answer")
    );
    assert_code(
        "command.run",
        run("settings.co_producer_answer", json!({"allow": true})),
        ErrorCode::NotAllowed,
    );
    // Through the Co-Producer socket itself.
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let server = Server::start(
        &sock,
        Config {
            role: Role::CoProducer,
            ..Config::default()
        },
    )
    .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    match c.call(
        "command.run",
        run(
            "settings.co_producer_answer",
            json!({"allow": true, "always": true}),
        ),
        std::time::Duration::from_secs(20),
    ) {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::NotAllowed, "{e}"),
        other => panic!("{other:?}"),
    }
    assert!(server.next_call().is_none(), "the app never sees it");
}

/// Plan 8c Rulings 2 and 4: the six chore commands.
const NOTE_CHORES: &[&str] = &[
    "modify.quantize_notes",
    "modify.transpose_notes",
    "modify.velocity_notes",
    "modify.move_notes",
    "modify.length_notes",
    "modify.humanize_notes",
    "modify.thin_notes",
];

#[test]
fn chore_commands_have_their_class() {
    for id in NOTE_CHORES.iter().chain(&["marker.rename"]) {
        assert_eq!(registry::find(id).unwrap().class, Class::Change, "{id}");
    }
    assert_eq!(
        registry::find("marker.remove").unwrap().class,
        Class::Remove
    );
    assert_eq!(registry::find("marker.add").unwrap().class, Class::Add);
    for (id, menu, title) in [
        ("modify.quantize_notes", "Modify", "Quantize Notes"),
        ("modify.transpose_notes", "Modify", "Transpose Notes"),
        ("modify.velocity_notes", "Modify", "Change Velocity"),
        ("modify.move_notes", "Modify", "Move Notes"),
        ("modify.length_notes", "Modify", "Change Note Length"),
        ("modify.humanize_notes", "Modify", "Humanize Notes"),
        ("modify.thin_notes", "Modify", "Thin Notes"),
        ("marker.add", "Transport", "Add Marker"),
        ("marker.rename", "Transport", "Rename Marker"),
        ("marker.remove", "Transport", "Remove Marker"),
    ] {
        let c = registry::find(id).unwrap();
        assert_eq!((c.menu, c.title), (menu, title), "{id}");
        assert!(!c.menu_item, "{id} is key-only");
        assert!(c.document, "{id} acts on a document");
        assert_eq!(c.shortcut, None, "{id}");
    }
    let list = co_producer::list_json();
    let commands = list["commands"].as_array().unwrap();
    let listed = |id: &str| {
        commands
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not listed"))
            .clone()
    };
    for id in NOTE_CHORES
        .iter()
        .chain(&["marker.rename", "marker.remove"])
    {
        assert!(PREVIEWABLE.contains(id), "{id}");
        assert_eq!(listed(id)["previewable"], json!(true), "{id}");
    }
    assert!(!PREVIEWABLE.contains(&"marker.add"));
    assert_eq!(listed("marker.add")["previewable"], json!(false));
    assert_eq!(listed("marker.add")["class"], "add");
}

/// Gap slice Task 11 (H5): the tempo, meter and marker edits are
/// key-only Transport chores, previewed before they run, and the registry
/// refuses their bad values on both sockets.
#[test]
fn map_edits_have_their_class_and_refuse_bad_values() {
    for (id, class, title) in [
        ("transport.set_tempo", Class::Change, "Change Tempo"),
        ("transport.set_meter", Class::Change, "Change Meter"),
        (
            "transport.remove_tempo",
            Class::Remove,
            "Remove Tempo Change",
        ),
        (
            "transport.remove_meter",
            Class::Remove,
            "Remove Meter Change",
        ),
        ("marker.move", Class::Change, "Move Marker"),
    ] {
        let c = registry::find(id).unwrap();
        assert_eq!(
            (c.class, c.menu, c.title),
            (class, "Transport", title),
            "{id}"
        );
        assert!(!c.menu_item && c.document && c.shortcut.is_none(), "{id}");
        assert!(PREVIEWABLE.contains(&id), "{id}");
    }
    let tempo = json!({"seq": 1, "index": 1, "bpm": "96"});
    for params in [
        tempo.clone(),
        json!({"seq": 1, "index": 1, "shape": "s_curve"}),
        json!({"seq": 1, "index": 1, "tick": 15360}),
    ] {
        assert_eq!(
            preview(json!([{"id": "transport.set_tempo", "params": params}])),
            Ok(()),
            "{params}"
        );
        assert_code(
            "command.run",
            run("transport.set_tempo", params),
            ErrorCode::NotAllowed,
        );
    }
    all_invalid(
        "transport.set_tempo",
        &[
            with(&tempo, "bpm", Value::Null),
            with(&tempo, "bpm", json!("fast")),
            with(&tempo, "bpm", json!("1000")),
            with(&tempo, "shape", json!("wobble")),
            with(&tempo, "index", json!(-1)),
            with(&tempo, "tick", json!(-1)),
            with(&tempo, "seq", Value::Null),
        ],
    );
    let meter = json!({"seq": 1, "index": 1, "meter": "3/4"});
    all_invalid(
        "transport.set_meter",
        &[
            with(&meter, "meter", json!("3/0")),
            with(&meter, "meter", Value::Null),
            with(&meter, "index", Value::Null),
        ],
    );
    for id in ["transport.remove_tempo", "transport.remove_meter"] {
        all_invalid(id, &[json!({"seq": 1}), json!({"seq": 1, "index": -1})]);
    }
    let mv = json!({"seq": 1, "index": 1, "tick": 0});
    all_invalid(
        "marker.move",
        &[
            with(&mv, "index", json!(0)),
            with(&mv, "tick", json!(-1)),
            with(&mv, "tick", Value::Null),
        ],
    );
}

#[test]
fn drum_rows_and_takes_have_their_class_and_refuse_bad_values() {
    let c = registry::find("drum.rename_row").unwrap();
    assert_eq!(
        (c.class, c.menu, c.title),
        (Class::Change, "Drum", "Rename Drum Row")
    );
    assert!(!c.menu_item && c.document && c.shortcut.is_none());
    for (id, class) in [
        ("drum.add_row", Class::Change),
        ("drum.rename_row", Class::Change),
        ("drum.split_row", Class::Change),
        ("drum.remove_row", Class::Remove),
        ("track.choose_take", Class::Change),
        ("track.rename_take", Class::Change),
        ("track.delete_take", Class::Remove),
    ] {
        assert_eq!(registry::find(id).unwrap().class, class, "{id}");
        assert!(PREVIEWABLE.contains(&id), "{id}");
    }
    // The gate's own refusal: the targets must be named.
    let named = json!({"seq": 1, "lane": 2, "row": 3});
    assert_eq!(
        preview(json!([{"id": "drum.remove_row", "params": named}])),
        Ok(())
    );
    assert!(preview(json!([{"id": "drum.remove_row", "params": {"row": 3}}])).is_err());
    assert!(preview(json!([{"id": "track.delete_take", "params": {"take": 3}}])).is_err());
    all_invalid(
        "drum.add_row",
        &[
            json!({"seq": 1, "lane": 2, "pitch": 128}),
            json!({"seq": 1, "lane": 2, "pitch": -1}),
            json!({"seq": 1, "lane": -2}),
        ],
    );
    let rename = json!({"seq": 1, "lane": 2, "row": 3, "name": "Kick 2"});
    all_invalid(
        "drum.rename_row",
        &[
            with(&rename, "name", Value::Null),
            with(&rename, "row", Value::Null),
            with(&rename, "row", json!(-1)),
        ],
    );
    let take = json!({"seq": 1, "lane": 2, "take": 3, "name": "Best"});
    all_invalid(
        "track.rename_take",
        &[
            with(&take, "name", Value::Null),
            with(&take, "take", json!(-1)),
        ],
    );
}

#[test]
fn chores_only_through_a_preview() {
    let direct = |id: &str| {
        format!(
            "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
        )
    };
    for (id, params) in [
        (
            "modify.transpose_notes",
            json!({"seq": 1, "lanes": "1", "semitones": 2}),
        ),
        (
            "modify.quantize_notes",
            json!({"seq": 1, "lanes": "1,2", "grid": "1/16", "strength": 50}),
        ),
        (
            "modify.velocity_notes",
            json!({"seq": 1, "lanes": "3", "op": "add", "amount": -10, "start": 0, "end": 15360}),
        ),
        (
            "marker.rename",
            json!({"seq": 1, "index": 1, "name": "Chorus"}),
        ),
        ("marker.remove", json!({"seq": 1, "index": 2})),
    ] {
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(m, direct(id));
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id}"
        );
    }
    assert_eq!(
        gate(
            "command.run",
            run("marker.add", json!({"seq": 1, "tick": 0, "name": "Verse"}))
        ),
        Ok(())
    );
    // A marker add needs no preview.
    let e = preview(json!([
        {"id": "marker.add", "params": {"seq": 1, "tick": 0, "name": "Verse"}}
    ]))
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAllowed, "{}", e.message);
    // Every grid, both velocity ends and both transpose ends are admitted.
    for grid in ["1/4", "1/8", "1/16", "1/32", "1/8t", "1/16t"] {
        assert_eq!(
            preview(
                json!([{"id": "modify.quantize_notes", "params": {"seq": 1, "lanes": "1", "grid": grid}}])
            ),
            Ok(()),
            "{grid}"
        );
    }
    let grids: Vec<&str> = registry::GRIDS.iter().map(|(g, _)| *g).collect();
    assert_eq!(grids, ["1/4", "1/8", "1/16", "1/32", "1/8t", "1/16t"]);
    let ticks: Vec<i64> = registry::GRIDS.iter().map(|(_, t)| *t).collect();
    assert_eq!(ticks, [15360, 7680, 3840, 1920, 5120, 2560]);
    for (op, amount) in [
        ("set", 1),
        ("set", 127),
        ("add", -126),
        ("add", 126),
        ("add", 1),
        ("scale", 10),
        ("scale", 400),
    ] {
        assert_eq!(
            preview(
                json!([{"id": "modify.velocity_notes", "params": {"seq": 1, "lanes": "1", "op": op, "amount": amount}}])
            ),
            Ok(()),
            "{op} {amount}"
        );
    }
    for semitones in [-48, -1, 1, 48] {
        assert_eq!(
            preview(
                json!([{"id": "modify.transpose_notes", "params": {"seq": 1, "lanes": "1", "semitones": semitones}}])
            ),
            Ok(()),
            "{semitones}"
        );
    }
    let ids = (1..=64)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(
        preview(
            json!([{"id": "modify.transpose_notes", "params": {"seq": 1, "lanes": ids, "semitones": 12}}])
        ),
        Ok(())
    );
}

/// Each of `params` is `invalid_params` for `id`, both run and previewed.
fn all_invalid(id: &str, cases: &[Value]) {
    for params in cases {
        assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::InvalidParams,
        );
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::InvalidParams,
            "{id} {params}: {}",
            e.message
        );
    }
}

/// `base` with `key` set to `value` (or removed, for null).
fn with(base: &Value, key: &str, value: Value) -> Value {
    let mut v = base.clone();
    let o = v.as_object_mut().unwrap();
    if value.is_null() {
        o.remove(key);
    } else {
        o.insert(key.into(), value);
    }
    v
}

#[test]
fn note_chores_refuse_hostile_input() {
    let quantize = json!({"seq": 1, "lanes": "1", "grid": "1/16"});
    let transpose = json!({"seq": 1, "lanes": "1", "semitones": 2});
    let velocity = json!({"seq": 1, "lanes": "1", "op": "set", "amount": 64});
    let many = (1..=65)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let mv = json!({"seq": 1, "lanes": "1", "ticks": 240});
    let length = json!({"seq": 1, "lanes": "1", "op": "set", "amount": 480});
    let humanize = json!({"seq": 1, "lanes": "1", "timing_ticks": 20, "velocity": 5});
    let thin = json!({"seq": 1, "lanes": "1"});
    for (id, base) in [
        ("modify.quantize_notes", &quantize),
        ("modify.transpose_notes", &transpose),
        ("modify.velocity_notes", &velocity),
        ("modify.move_notes", &mv),
        ("modify.length_notes", &length),
        ("modify.humanize_notes", &humanize),
        ("modify.thin_notes", &thin),
    ] {
        let mut cases = vec![];
        for lanes in [
            Value::Null,
            json!(""),
            json!("1,1"),
            json!("0"),
            json!("a"),
            json!("1,,2"),
            json!("-1"),
            json!("+1"),
            json!("1.5"),
            json!(3),
            json!(["1"]),
            json!("99999999999999999999999"),
            json!(many),
            json!("1".repeat(70_000)),
            json!("1,\0"),
        ] {
            cases.push(with(base, "lanes", lanes));
        }
        cases.extend([
            with(base, "seq", Value::Null),
            with(base, "seq", json!(-1)),
            with(base, "seq", json!("1")),
            with(base, "start", json!(10)),
            with(&with(base, "start", json!(10)), "end", json!(10)),
            with(&with(base, "start", json!(10)), "end", json!(5)),
            with(base, "end", json!(10)),
            with(&with(base, "start", json!(-1)), "end", json!(10)),
            with(base, "extra", json!(1)),
        ]);
        all_invalid(id, &cases);
    }
    all_invalid(
        "modify.quantize_notes",
        &[
            with(&quantize, "grid", json!("1/5")),
            with(&quantize, "grid", Value::Null),
            with(&quantize, "grid", json!(16)),
            with(&quantize, "strength", json!(0)),
            with(&quantize, "strength", json!(101)),
            with(&quantize, "strength", json!("50")),
        ],
    );
    all_invalid(
        "modify.transpose_notes",
        &[
            with(&transpose, "semitones", json!(0)),
            with(&transpose, "semitones", json!(49)),
            with(&transpose, "semitones", json!(-49)),
            with(&transpose, "semitones", Value::Null),
            with(&transpose, "semitones", json!(1.5)),
        ],
    );
    all_invalid(
        "modify.quantize_notes",
        &[
            with(&quantize, "groove", json!("a,b")),
            with(&quantize, "groove", json!("")),
            with(&quantize, "groove", json!("99999")),
            with(&quantize, "groove", json!(5)),
        ],
    );
    all_invalid(
        "modify.move_notes",
        &[
            with(&mv, "ticks", json!(0)),
            with(&mv, "ticks", Value::Null),
            with(&mv, "ticks", json!(i64::MAX)),
        ],
    );
    all_invalid(
        "modify.length_notes",
        &[
            with(&length, "op", json!("x")),
            with(&length, "amount", json!(0)),
            with(&length, "amount", Value::Null),
            with(&with(&length, "op", json!("scale")), "amount", json!(9)),
            with(&with(&length, "op", json!("legato")), "amount", json!(5)),
        ],
    );
    all_invalid(
        "modify.humanize_notes",
        &[
            with(&humanize, "timing_ticks", json!(15361)),
            with(&humanize, "velocity", json!(128)),
            with(
                &with(&humanize, "timing_ticks", json!(0)),
                "velocity",
                json!(0),
            ),
            with(&humanize, "seed", json!(-1)),
        ],
    );
    all_invalid(
        "modify.thin_notes",
        &[
            with(&thin, "keep_every", json!(0)),
            with(&thin, "keep_every", json!(1)),
            with(&thin, "keep_every", json!(65)),
        ],
    );
    all_invalid(
        "modify.velocity_notes",
        &[
            with(&velocity, "limit", json!("40,90")),
            with(&with(&velocity, "op", Value::Null), "limit", json!("90,40")),
            with(&with(&velocity, "op", Value::Null), "limit", json!("0,90")),
            with(&with(&velocity, "op", Value::Null), "compress", json!("40")),
            with(&with(&velocity, "op", Value::Null), "release", json!("yes")),
        ],
    );
    let op = |o: &str, a: i64| with(&with(&velocity, "op", json!(o)), "amount", json!(a));
    all_invalid(
        "modify.velocity_notes",
        &[
            op("set", 0),
            op("set", 128),
            op("add", 0),
            op("add", 127),
            op("add", -127),
            op("scale", 9),
            op("scale", 401),
            with(&velocity, "op", json!("multiply")),
            with(&velocity, "op", Value::Null),
            with(&velocity, "amount", Value::Null),
            with(&velocity, "amount", json!(i64::MAX)),
        ],
    );
    // The message names the rule broken.
    for (lanes, rule) in [
        ("1,1", "twice"),
        ("0", "1"),
        ("a", "not an ID"),
        ("", "1 to 64"),
    ] {
        let m = assert_code(
            "command.run",
            run(
                "modify.transpose_notes",
                with(&transpose, "lanes", json!(lanes)),
            ),
            ErrorCode::InvalidParams,
        );
        assert!(m.contains("lanes"), "{lanes:?}: {m}");
        assert!(m.contains(rule), "{lanes:?}: {m}");
    }
    let m = assert_code(
        "command.run",
        run(
            "modify.transpose_notes",
            with(&transpose, "lanes", json!(many)),
        ),
        ErrorCode::InvalidParams,
    );
    assert!(m.contains("64"), "{m}");
}

#[test]
fn id_lists_parse() {
    use co_producer::id_list;
    assert_eq!(id_list("1,2,3"), Ok(vec![1, 2, 3]));
    assert_eq!(id_list("7"), Ok(vec![7]));
    assert_eq!(id_list(" 4 , 2"), Ok(vec![4, 2]));
    let ids = (1..=64)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(id_list(&ids).unwrap().len(), 64);
    for bad in [
        "",
        " ",
        "1,1",
        "0",
        "a",
        "1,",
        ",1",
        "1,,2",
        "-1",
        "+1",
        "1 2",
        "1.0",
        "0x1",
        "99999999999999999999999",
        "\u{0661}",
    ] {
        assert!(id_list(bad).is_err(), "{bad:?}");
    }
    assert!(id_list(&format!("{ids},65")).is_err());
    assert!(id_list(&"1,".repeat(70_000)).is_err());
}

#[test]
fn marker_commands_refuse_hostile_input() {
    use core_control::request::MAX_MARKER_NAME;
    assert_eq!(MAX_MARKER_NAME, 64);
    let add = json!({"seq": 1, "tick": 0, "name": "Verse"});
    let rename = json!({"seq": 1, "index": 1, "name": "Verse"});
    let remove = json!({"seq": 1, "index": 1});
    assert_eq!(
        gate(
            "command.run",
            run("marker.add", with(&add, "name", json!("x".repeat(64))))
        ),
        Ok(())
    );
    assert_eq!(
        gate(
            "command.run",
            run("marker.add", with(&add, "name", json!("  Bridge 2 ")))
        ),
        Ok(())
    );
    let names = [
        json!(""),
        json!("   "),
        json!("x".repeat(65)),
        json!("x".repeat(70_000)),
        json!("a\0b"),
        json!("a\nb"),
        json!("a\u{202E}b"),
        json!("a\u{2028}b"),
        json!("a\u{200F}b"),
        json!(5),
        Value::Null,
    ];
    for (id, base) in [("marker.add", &add), ("marker.rename", &rename)] {
        let mut cases: Vec<Value> = names
            .iter()
            .map(|n| with(base, "name", n.clone()))
            .collect();
        cases.extend([
            with(base, "seq", json!(-1)),
            with(base, "seq", Value::Null),
            with(base, "extra", json!(true)),
        ]);
        if id == "marker.add" {
            cases.extend([
                with(base, "tick", json!(-1)),
                with(base, "tick", Value::Null),
                with(base, "tick", json!("0")),
                with(base, "index", json!(1)),
            ]);
        } else {
            cases.extend([
                with(base, "index", json!(0)),
                with(base, "index", Value::Null),
                with(base, "tick", json!(0)),
            ]);
        }
        // marker.add is class add: its refusals come from validation alone.
        for params in &cases {
            assert_code(
                "command.run",
                run(id, params.clone()),
                ErrorCode::InvalidParams,
            );
        }
        if id == "marker.rename" {
            all_invalid(id, &cases);
        }
    }
    all_invalid(
        "marker.remove",
        &[
            with(&remove, "index", json!(0)),
            with(&remove, "index", json!(-1)),
            with(&remove, "index", Value::Null),
            with(&remove, "seq", Value::Null),
            with(&remove, "name", json!("x")),
            with(&remove, "index", json!("1")),
        ],
    );
    // The stored name is trimmed.
    match validate(&req(
        "command.run",
        run("marker.add", with(&add, "name", json!("  Bridge  "))),
    ))
    .unwrap()
    {
        core_control::Command::CommandRun { args, .. } => {
            assert!(
                args.contains(&("name".to_string(), ArgValue::Text("Bridge".into()))),
                "{args:?}"
            );
        }
        other => panic!("{other:?}"),
    }
}

fn chore_export(params: Value) -> Result<(), ControlError> {
    gate("co_producer.export", params)
}

#[test]
fn export_refuses_hostile_input() {
    for (params, sentence) in [
        (
            json!({"what": "selection"}),
            Some("Bounce a selection with export_folder and file_bounce."),
        ),
        (json!({"what": "video"}), None),
        (json!({}), None),
        (json!({"strips": "1"}), None),
        (json!({"what": 3}), None),
        (json!({"what": "Stems"}), None),
        (
            json!({"what": "dawproject", "strips": "1,2"}),
            Some("strips is only for stems and other_daw."),
        ),
        (
            json!({"what": "mix", "strips": "1"}),
            Some("strips is only for stems and other_daw."),
        ),
        (json!({"what": "stems", "strips": "1,1"}), None),
        (json!({"what": "stems", "strips": "0"}), None),
        (json!({"what": "stems", "strips": ""}), None),
        (json!({"what": "stems", "strips": "a"}), None),
        (json!({"what": "stems", "strips": [1, 2]}), None),
        (
            json!({"what": "stems", "strips": "1,".repeat(35_000)}),
            None,
        ),
        (
            json!({"what": "stems", "parent": format!("/{}", "x".repeat(70_000))}),
            None,
        ),
        (json!({"what": "stems", "parent": "/tmp/a\0b"}), None),
        (json!({"what": "stems", "parent": ""}), None),
        (json!({"what": "stems", "parent": 5}), None),
        (json!({"what": "stems", "extra": 1}), None),
        (json!({"what": "stems", "window": 0}), None),
    ] {
        let m = assert_code(
            "co_producer.export",
            params.clone(),
            ErrorCode::InvalidParams,
        );
        if let Some(s) = sentence {
            assert!(m.contains(s), "{params}: {m}");
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let plain = dir.join("Exports");
    std::fs::create_dir(&plain).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, b"x").unwrap();
    let link = dir.join("link");
    if !support::test_symlink(&plain, &link) {
        eprintln!("{}", support::NO_SYMLINK);
        return;
    }
    let package = dir.join("X.vizdaw");
    std::fs::create_dir_all(package.join("Media")).unwrap();
    let s = |p: &Path| p.to_str().unwrap().to_string();
    for (parent, reason) in [
        ("Exports".to_string(), "absolute"),
        (s(&dir.join("Exports").join("..").join("Exports")), "`..`"),
        (s(&file), "not a folder"),
        (s(&link), "is a link"),
        (s(&package.join("Media")), "inside a project package"),
        (s(&package), "inside a project package"),
    ] {
        let e = chore_export(json!({"what": "stems", "parent": parent})).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotAllowed, "{parent}: {}", e.message);
        assert!(e.message.contains(&parent), "{parent}: {}", e.message);
        assert!(e.message.contains(reason), "{parent}: {}", e.message);
    }
    for params in [
        json!({"what": "stems", "parent": s(&plain)}),
        json!({"what": "stems"}),
        json!({"what": "stems", "strips": "2,3"}),
        json!({"what": "other_daw", "strips": "1", "parent": s(&plain), "window": 2}),
        json!({"what": "mix"}),
        json!({"what": "midi"}),
        json!({"what": "dawproject"}),
        json!({"what": "aaf"}),
        json!({"what": "other_daw"}),
    ] {
        assert_eq!(chore_export(params.clone()), Ok(()), "{params}");
    }
}

#[test]
fn export_only_on_the_co_producer_socket() {
    use core_control::client::{CallError, Client};
    use core_control::server::{Config, Server};
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let dev = Server::start(&sock, Config::default()).unwrap();
    let mut c = Client::connect(&sock).unwrap();
    match c.call(
        "co_producer.export",
        json!({"what": "stems"}),
        std::time::Duration::from_secs(20),
    ) {
        Err(CallError::Reply(e)) => {
            assert_eq!(e.code, ErrorCode::NotAllowed, "{e}");
            assert!(e.message.contains("only on the Co-Producer socket"), "{e}");
        }
        other => panic!("{other:?}"),
    }
    assert!(dev.next_call().is_none(), "the app never sees it");
}

#[test]
fn midi_clips_for_several_tracks_go_into_a_folder() {
    let lanes = |l: &str| vec![("lanes".to_string(), ArgValue::Text(l.into()))];
    assert_eq!(
        output("file.export_midi_clip", &lanes("3")),
        Some(Output::NewFile(&["midi2"]))
    );
    assert_eq!(
        output("file.export_midi_clip", &lanes("3,4")),
        Some(Output::IntoFolder)
    );
    assert_eq!(
        output("file.export_midi_clip", &[]),
        Some(Output::IntoFolder)
    );
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("Clips");
    std::fs::create_dir(&folder).unwrap();
    let file = tmp.path().join("a.midi2");
    std::fs::write(&file, b"x").unwrap();
    let path = |p: &Path| p.to_str().unwrap().to_string();
    assert_eq!(
        gate(
            "command.run",
            run(
                "file.export_midi_clip",
                json!({"path": path(&folder), "lanes": "3,4"})
            )
        ),
        Ok(())
    );
    assert_eq!(
        gate(
            "command.run",
            run("file.export_midi_clip", json!({"path": path(&folder)}))
        ),
        Ok(())
    );
    for params in [
        json!({"path": path(&file), "lanes": "3,4"}),
        json!({"path": path(&file), "lanes": "3"}),
        json!({"path": path(&folder), "lanes": "3"}),
    ] {
        assert_code(
            "command.run",
            run("file.export_midi_clip", params),
            ErrorCode::NotAllowed,
        );
    }
    assert_eq!(
        gate(
            "command.run",
            run(
                "file.export_midi_clip",
                json!({"path": path(&tmp.path().join("new.midi2")), "lanes": "3"})
            )
        ),
        Ok(())
    );
}

/// Plan 8d Ruling 1: the twelve mixer edits, each with valid params.
fn mixer_edits() -> Vec<(&'static str, Value)> {
    vec![
        ("mixer.set_strip", json!({"strip": 2, "gain_db": "-6"})),
        ("mixer.set_output", json!({"strip": 2, "bus": 3})),
        ("mixer.add_send", json!({"strip": 2, "bus": 3})),
        (
            "mixer.set_send",
            json!({"strip": 2, "index": 1, "level_db": "-3"}),
        ),
        ("mixer.remove_send", json!({"strip": 2, "index": 1})),
        ("mixer.add_insert", json!({"strip": 2, "plugin": "multi-q"})),
        ("mixer.remove_insert", json!({"slot": 4})),
        ("mixer.move_insert", json!({"slot": 4, "index": 1})),
        ("mixer.set_bypass", json!({"slot": 4, "bypass": true})),
        (
            "mixer.set_eq",
            json!({"strip": 2, "plugin": "clap:vizdaw.test.eq"}),
        ),
        (
            "mixer.set_param",
            json!({"slot": 4, "param": 0, "value": "0.5"}),
        ),
        ("mixer.remove_bus", json!({"strip": 3})),
        ("mixer.set_sidechain", json!({"slot": 4, "source": "2"})),
        (
            "mixer.replace_insert",
            json!({"slot": 4, "plugin": "multi-q"}),
        ),
        (
            "automation.set_mode",
            json!({"strips": "2,3", "mode": "touch"}),
        ),
        // Plugin-suite Task 6.
        (
            "mixer.load_preset",
            json!({"slot": 4, "preset": "Drum Smash"}),
        ),
    ]
}

#[test]
fn mixer_commands_have_their_class() {
    // Plugin-suite Task 6 adds mixer.load_preset.
    assert_eq!(registry::MIXER_IDS.len(), 18);
    assert_eq!(registry::PLUGIN_REF_MAX, 512);
    let edits = mixer_edits();
    let ids: Vec<&str> = edits.iter().map(|(id, _)| *id).collect();
    let mut all = ids.clone();
    all.extend(["track.set_instrument", "track.new_plugin_instrument"]);
    assert_eq!(registry::MIXER_IDS, &all[..]);
    for id in registry::MIXER_IDS {
        let c = registry::find(id).unwrap_or_else(|| panic!("{id} is not registered"));
        let want = match *id {
            "mixer.remove_send" | "mixer.remove_insert" | "mixer.remove_bus" => Class::Remove,
            "track.new_plugin_instrument" => Class::Add,
            _ => Class::Change,
        };
        assert_eq!(c.class, want, "{id}");
        assert!(!c.menu_item, "{id} is key-only");
        assert!(c.document, "{id} acts on a document");
        assert_eq!(c.shortcut, None, "{id}");
        let menu = if id.starts_with("track.") {
            "Track"
        } else {
            "Mixer"
        };
        assert_eq!(c.menu, menu, "{id}");
    }
    for (id, title) in [
        ("mixer.set_strip", "Set Strip"),
        ("mixer.set_output", "Set Strip Output"),
        ("mixer.add_send", "Add Send"),
        ("mixer.set_send", "Set Send"),
        ("mixer.remove_send", "Remove Send"),
        ("mixer.add_insert", "Add Insert"),
        ("mixer.remove_insert", "Remove Insert"),
        ("mixer.move_insert", "Move Insert"),
        ("mixer.set_bypass", "Bypass Insert"),
        ("mixer.set_eq", "Set EQ"),
        ("mixer.set_param", "Set Plug-in Parameter"),
        ("mixer.remove_bus", "Remove Bus"),
        ("mixer.set_sidechain", "Set Sidechain"),
        ("mixer.replace_insert", "Replace Insert"),
        ("automation.set_mode", "Set Automation Mode"),
        ("mixer.load_preset", "Load Preset"),
        ("track.set_instrument", "Set Track Instrument"),
        (
            "track.new_plugin_instrument",
            "New Plug-in Instrument Track",
        ),
    ] {
        assert_eq!(registry::find(id).unwrap().title, title, "{id}");
    }
    let list = co_producer::list_json();
    let commands = list["commands"].as_array().unwrap();
    let listed = |id: &str| {
        commands
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not listed"))
            .clone()
    };
    for id in registry::MIXER_IDS {
        let c = listed(id);
        let previewable = *id != "track.new_plugin_instrument";
        assert_eq!(c["previewable"], json!(previewable), "{id}");
        assert_eq!(PREVIEWABLE.contains(id), previewable, "{id}");
    }
    assert_eq!(listed("track.new_plugin_instrument")["class"], "add");
    let bus = listed("mixer.new_bus");
    assert_eq!(bus["previewable"], json!(true));
    let spec = registry::find("mixer.new_bus").unwrap();
    assert_eq!(effective_class(spec, &[]), Class::Add);
    assert_eq!(
        effective_class(spec, &[("strip".into(), ArgValue::Int(2))]),
        Class::Change
    );
}

/// `track.set_instrument` (stems import): a change the composer says yes
/// to, whose plan always names its track and its instrument.
#[test]
fn set_instrument_is_a_previewable_change() {
    const ID: &str = "track.set_instrument";
    let c = registry::find(ID).unwrap();
    assert_eq!(c.class, Class::Change);
    assert_eq!((c.menu, c.title), ("Track", "Set Track Instrument"));
    assert!(!c.menu_item && c.document);
    assert_eq!(c.shortcut, None);
    assert!(PREVIEWABLE.contains(&ID));
    let names: Vec<(&str, bool)> = c.params.iter().map(|p| (p.name, p.required)).collect();
    assert_eq!(names, [("seq", true), ("lane", true), ("plugin", true)]);
    let help = |id: &str| {
        let params = registry::find(id).unwrap().params;
        params.iter().find(|p| p.name == "plugin").unwrap().help
    };
    assert_eq!(help(ID), help("track.new_plugin_instrument"));
    // A song's first sequence and track are 0.
    for plugin in [
        "built-in-synth",
        "clap:vizdaw.test.synth4",
        "au:aumu/Test/Viz",
    ] {
        let params = json!({"seq": 0, "lane": 0, "plugin": plugin});
        let m = assert_code(
            "command.run",
            run(ID, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(
            m,
            "track.set_instrument changes your work: preview it with co_producer.preview and apply it with the composer's yes."
        );
        assert_eq!(
            preview(json!([{"id": ID, "params": params}])),
            Ok(()),
            "{plugin}"
        );
    }
    let base = json!({"seq": 1, "lane": 2, "plugin": "built-in-synth"});
    let mut cases = Vec::new();
    for name in ["seq", "lane", "plugin"] {
        cases.push(with(&base, name, Value::Null));
    }
    for name in ["seq", "lane"] {
        for bad in [json!(-1), json!("2"), json!(2.5), json!(u64::MAX)] {
            cases.push(with(&base, name, bad));
        }
    }
    for bad in ["", "clap:", "Built-in Synth", "clap:a\u{202E}b"] {
        cases.push(with(&base, "plugin", json!(bad)));
    }
    cases.push(with(&base, "mute", json!(false)));
    all_invalid(ID, &cases);
}

#[test]
fn mixer_changes_only_through_a_preview() {
    let direct = |id: &str| {
        format!(
            "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
        )
    };
    let mut edits = mixer_edits();
    edits.push(("mixer.new_bus", json!({"strip": 2})));
    edits.push(("mixer.new_bus", json!({"strip": 2, "name": "Drums"})));
    for (id, params) in &edits {
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(m, direct(id));
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id} {params}"
        );
    }
    // One plan holding all of them.
    let plan: Vec<Value> = edits
        .iter()
        .map(|(id, params)| json!({"id": id, "params": params}))
        .collect();
    assert_eq!(preview(Value::Array(plan.clone())), Ok(()));
    assert_eq!(
        gate(
            "co_producer.apply",
            json!({"token": "0123456789abcdef0123456789abcdef", "commands": plan})
        ),
        Ok(())
    );
    // The adds run directly.
    for (id, params) in [
        (
            "track.new_plugin_instrument",
            json!({"plugin": "clap:vizdaw.test.synth4"}),
        ),
        (
            "track.new_plugin_instrument",
            json!({"plugin": "built-in-synth", "seq": 1, "after": 2}),
        ),
        ("mixer.new_bus", json!({"name": "Drums"})),
        ("mixer.new_bus", json!({})),
    ] {
        assert_eq!(gate("command.run", run(id, params.clone())), Ok(()), "{id}");
    }
    // An add needs no preview: a free bus and a new instrument track.
    for (id, params) in [
        ("mixer.new_bus", json!({"name": "Drums"})),
        (
            "track.new_plugin_instrument",
            json!({"plugin": "clap:vizdaw.test.synth4"}),
        ),
    ] {
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotAllowed, "{id}: {}", e.message);
        assert_eq!(
            e.message,
            format!("{id} needs no preview: run it with command.run.")
        );
    }
}

#[test]
fn mixer_commands_refuse_hostile_input() {
    let long = "1".repeat(70_000);
    let big = json!(1u64 << 53);
    let edits = mixer_edits();
    // A missing, negative, text or too-large target, or strip zero (a
    // song's first plug-in is slot 0). `automation.set_mode` names strips
    // in a list, so it has its own cases below.
    for (id, base) in edits.iter().filter(|(id, _)| *id != "automation.set_mode") {
        let target = if base.get("strip").is_some() {
            "strip"
        } else {
            "slot"
        };
        let mut cases = vec![with(base, target, Value::Null)];
        if target == "strip" {
            cases.push(with(base, target, json!(0)));
        }
        for bad in [json!(-1), json!("2"), big.clone(), json!(2.5)] {
            cases.push(with(base, target, bad));
        }
        cases.push(with(base, "extra", json!(1)));
        all_invalid(id, &cases);
    }
    // Gap slice Task 16: the sidechain's source is a strip ID or `none`;
    // the mode is one of six; the strips are given.
    let sidechain = json!({"slot": 4, "source": "2"});
    all_invalid(
        "mixer.set_sidechain",
        &[
            with(&sidechain, "source", json!("abc")),
            with(&sidechain, "source", json!("-1")),
            with(&sidechain, "source", json!("")),
            with(&sidechain, "source", json!(2)),
            with(&sidechain, "source", Value::Null),
        ],
    );
    let mode = json!({"strips": "2,3", "mode": "touch"});
    all_invalid(
        "automation.set_mode",
        &[
            with(&mode, "mode", json!("x")),
            with(&mode, "mode", Value::Null),
            with(&mode, "strips", Value::Null),
            with(&mode, "extra", json!(1)),
        ],
    );
    // `none` removes an EQ, and is not a plug-in anywhere else.
    assert_eq!(
        preview(json!([{"id": "mixer.set_eq", "params": {"strip": 2, "plugin": "none"}}])),
        Ok(())
    );
    all_invalid("mixer.add_insert", &[json!({"strip": 2, "plugin": "none"})]);
    all_invalid(
        "mixer.replace_insert",
        &[json!({"slot": 4, "plugin": "none"})],
    );
    // Strip, slot and index at 2^53 - 1 still pass the registry.
    let top = json!((1u64 << 53) - 1);
    assert_eq!(
        preview(json!([{"id": "mixer.remove_insert", "params": {"slot": top}}])),
        Ok(())
    );
    let strip = json!({"strip": 2});
    let mut gains = vec![
        strip.clone(),
        with(&strip, "pan", json!(101)),
        with(&strip, "pan", json!(-101)),
        with(&strip, "pan", json!("10")),
        with(&strip, "mute", json!("true")),
        with(&strip, "gain_db", json!(-6)),
    ];
    for bad in [
        "13",
        "-145",
        "1e3",
        "NaN",
        "inf",
        "+1",
        "0x10",
        "1,5",
        "",
        " 1",
        "1.",
        ".5",
        "-",
        "1234567",
        "1.1234567",
        "١",
    ] {
        gains.push(with(&strip, "gain_db", json!(bad)));
    }
    gains.push(with(&strip, "gain_db", json!(long)));
    gains.push(with(&strip, "gain_db", json!("-6\u{0}")));
    all_invalid("mixer.set_strip", &gains);
    // Each of the four alone, and the ends of both ranges, pass.
    for params in [
        json!({"strip": 2, "gain_db": "-144"}),
        json!({"strip": 2, "gain_db": "12"}),
        json!({"strip": 2, "gain_db": "-0.5"}),
        json!({"strip": 2, "pan": -100}),
        json!({"strip": 2, "pan": 100}),
        json!({"strip": 2, "mute": false}),
        json!({"strip": 2, "solo": true}),
    ] {
        assert_eq!(
            preview(json!([{"id": "mixer.set_strip", "params": params}])),
            Ok(()),
            "{params}"
        );
    }
    all_invalid(
        "mixer.set_output",
        &[
            json!({"strip": 2}),
            json!({"strip": 2, "bus": "master"}),
            json!({"strip": 2, "bus": 0}),
            json!({"strip": 2, "bus": true}),
        ],
    );
    assert_eq!(
        preview(json!([{"id": "mixer.set_output", "params": {"strip": 2, "bus": null}}])),
        Ok(()),
        "null is master"
    );
    all_invalid(
        "mixer.add_send",
        &[
            json!({"strip": 2}),
            json!({"strip": 2, "bus": 0}),
            json!({"strip": 2, "bus": null}),
            json!({"strip": 2, "bus": 3, "level_db": "13"}),
            json!({"strip": 2, "bus": 3, "level_db": "NaN"}),
            json!({"strip": 2, "bus": 3, "pre_fader": 1}),
        ],
    );
    all_invalid(
        "mixer.set_send",
        &[
            json!({"strip": 2, "index": 1}),
            json!({"strip": 2, "index": 0, "enabled": true}),
            json!({"strip": 2, "index": -1, "enabled": true}),
            json!({"strip": 2, "enabled": true}),
            json!({"strip": 2, "index": 1, "level_db": "1e3"}),
        ],
    );
    for params in [
        json!({"strip": 2, "index": 1, "enabled": false}),
        json!({"strip": 2, "index": 1, "pre_fader": true}),
    ] {
        assert_eq!(
            preview(json!([{"id": "mixer.set_send", "params": params}])),
            Ok(()),
            "{params}"
        );
    }
    all_invalid(
        "mixer.remove_send",
        &[json!({"strip": 2}), json!({"strip": 2, "index": 0})],
    );
    all_invalid(
        "mixer.move_insert",
        &[json!({"slot": 4}), json!({"slot": 4, "index": 0})],
    );
    all_invalid(
        "mixer.add_insert",
        &[json!({"strip": 2, "plugin": "multi-q", "index": 0})],
    );
    all_invalid(
        "mixer.set_bypass",
        &[json!({"slot": 4}), json!({"slot": 4, "bypass": "yes"})],
    );
    // Plug-in references (Ruling 3's shape).
    let bad_refs = [
        json!(""),
        json!("clap:"),
        json!("au:"),
        json!("vst:x"),
        json!("multi-q\u{0}"),
        json!("au:a\u{202E}b"),
        json!("clap:a\nb"),
        json!("Multi-Q"),
        json!(" multi-q"),
        json!(format!("clap:{}", "x".repeat(508))),
        json!("x".repeat(70_000)),
        json!(7),
    ];
    assert_eq!(format!("clap:{}", "x".repeat(508)).chars().count(), 513);
    for (id, base) in [
        ("mixer.add_insert", json!({"strip": 2, "plugin": "multi-q"})),
        ("mixer.set_eq", json!({"strip": 2, "plugin": "multi-q"})),
        (
            "track.new_plugin_instrument",
            json!({"plugin": "built-in-synth"}),
        ),
    ] {
        let mut cases: Vec<Value> = bad_refs
            .iter()
            .map(|r| with(&base, "plugin", r.clone()))
            .collect();
        cases.push(with(&base, "plugin", Value::Null));
        for (case, label) in cases.iter().zip(0..) {
            let e = validate(&req("command.run", run(id, case.clone()))).unwrap_err();
            assert_eq!(
                e.code,
                ErrorCode::InvalidParams,
                "{id} #{label}: {}",
                e.message
            );
        }
    }
    for (id, base) in [
        ("mixer.add_insert", json!({"strip": 2})),
        ("mixer.set_eq", json!({"strip": 2})),
    ] {
        for good in [
            "multi-q",
            "clap:vizdaw.test.eq",
            "au:aufx/Test/Viz",
            &format!("clap:{}", "x".repeat(507)),
        ] {
            assert_eq!(
                preview(json!([{"id": id, "params": with(&base, "plugin", json!(good))}])),
                Ok(()),
                "{id} {good}"
            );
        }
        // The Built-in Synth is an instrument, never an insert or the EQ.
        all_invalid(id, &[with(&base, "plugin", json!("built-in-synth"))]);
    }
    for good in [
        "multi-q",
        "built-in-synth",
        "clap:vizdaw.test.synth4",
        "au:aumu/Test/Viz",
    ] {
        assert_eq!(
            gate(
                "command.run",
                run("track.new_plugin_instrument", json!({"plugin": good}))
            ),
            Ok(()),
            "{good}"
        );
    }
    // A plug-in parameter.
    all_invalid(
        "mixer.set_param",
        &[
            json!({"slot": 4, "param": 0, "value": "NaN"}),
            json!({"slot": 4, "param": 0, "value": "1e3"}),
            json!({"slot": 4, "param": 0, "value": 0.5}),
            json!({"slot": 4, "param": 0}),
            json!({"slot": 4, "value": "0.5"}),
            json!({"slot": 4, "param": -1, "value": "0.5"}),
            json!({"slot": 4, "param": "0", "value": "0.5"}),
            json!({"slot": 4, "param": 1u64 << 32, "value": "0.5"}),
        ],
    );
    assert_eq!(
        preview(
            json!([{"id": "mixer.set_param", "params": {"slot": 4, "param": 12, "value": "-999999.5"}}])
        ),
        Ok(())
    );
    // track.new_plugin_instrument's own params.
    let e = validate(&req(
        "command.run",
        run("track.new_plugin_instrument", json!({})),
    ))
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams, "{}", e.message);
    // An unknown param on any of them.
    for id in registry::MIXER_IDS {
        let e = validate(&req("command.run", run(id, json!({"colour": "red"})))).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id}: {}", e.message);
    }
    for (id, base) in &edits {
        let e = validate(&req("command.run", run(id, with(base, "window", json!(1))))).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id}: {}", e.message);
    }
}

#[test]
fn plugin_calls_only_on_the_co_producer_socket() {
    use core_control::client::{CallError, Client};
    use core_control::server::{Config, Server};
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let dev = Server::start(&sock, Config::default()).unwrap();
    let mut c = Client::connect(&sock).unwrap();
    for (cmd, params) in [
        ("co_producer.plugins", json!({})),
        ("co_producer.plugins", json!({"kind": "effect"})),
        ("co_producer.params", json!({"slot": 4})),
    ] {
        match c.call(cmd, params, std::time::Duration::from_secs(20)) {
            Err(CallError::Reply(e)) => {
                assert_eq!(e.code, ErrorCode::NotAllowed, "{cmd}: {e}");
                assert!(e.message.contains("only on the Co-Producer socket"), "{e}");
            }
            other => panic!("{cmd}: {other:?}"),
        }
    }
    assert!(dev.next_call().is_none(), "the app never sees them");
    // The gate admits both, with no request open: they only read.
    for (cmd, params) in [
        ("co_producer.plugins", json!({})),
        ("co_producer.plugins", json!({"kind": "instrument"})),
        ("co_producer.plugins", json!({"kind": "effect"})),
        ("co_producer.params", json!({"slot": 4})),
        ("co_producer.params", json!({"slot": 4, "window": "key"})),
    ] {
        assert_eq!(gate(cmd, params.clone()), Ok(()), "{cmd} {params}");
        assert!(
            validate(&req(cmd, params)).unwrap().is_co_producer(),
            "{cmd}"
        );
    }
}

/// A song's first plug-in is slot 0 (`Counters::plugin` starts at 0):
/// every slot verb takes it (slice 10a e2e).
#[test]
fn slot_zero_is_a_slot() {
    for (cmd, params) in [
        ("co_producer.params", json!({"slot": 0})),
        (
            "command.run",
            json!({"id": "mixer.remove_insert", "params": {"slot": 0}}),
        ),
        (
            "command.run",
            json!({"id": "mixer.move_insert", "params": {"slot": 0, "index": 1}}),
        ),
        (
            "command.run",
            json!({"id": "mixer.set_bypass", "params": {"slot": 0, "bypass": true}}),
        ),
        (
            "command.run",
            json!({"id": "mixer.set_param", "params": {"slot": 0, "param": 0, "value": "1"}}),
        ),
    ] {
        validate(&req(cmd, params.clone()))
            .unwrap_or_else(|e| panic!("{cmd} {params}: {}", e.message));
    }
}

#[test]
fn plugin_calls_refuse_hostile_input() {
    for (cmd, params) in [
        ("co_producer.plugins", json!({"kind": "synth"})),
        ("co_producer.plugins", json!({"kind": "Effect"})),
        ("co_producer.plugins", json!({"kind": 1})),
        ("co_producer.plugins", json!({"kind": "effect\u{0}"})),
        ("co_producer.plugins", json!({"kind": "x".repeat(70_000)})),
        ("co_producer.plugins", json!({"extra": 1})),
        ("co_producer.plugins", json!({"window": 1})),
        ("co_producer.params", json!({})),
        ("co_producer.params", json!({"slot": -1})),
        ("co_producer.params", json!({"slot": "a"})),
        ("co_producer.params", json!({"slot": "4"})),
        ("co_producer.params", json!({"slot": 1u64 << 53})),
        ("co_producer.params", json!({"slot": 4, "window": 0})),
        ("co_producer.params", json!({"slot": 4, "extra": 1})),
    ] {
        let e = validate(&req(cmd, params.clone())).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::InvalidParams,
            "{cmd} {params}: {}",
            e.message
        );
    }
}

/// A valid `automation.write`: a fade over bar 1 to 2 on strip 3.
fn fade() -> Value {
    json!({"seq": 1, "target": "fader:3", "start": 0, "end": 61440, "points": "0:0 61440:-144"})
}

#[test]
fn creative_commands_have_their_class() {
    assert_eq!(
        registry::CREATIVE_IDS,
        &[
            "automation.write",
            "automation.set_shape",
            "automation.thin"
        ]
    );
    let c = registry::find("automation.write").unwrap();
    assert_eq!(c.class, Class::Change);
    assert_eq!(c.title, "Write Automation");
    assert_eq!(c.menu, "Mixer");
    assert!(!c.menu_item, "key-only");
    assert!(c.document);
    assert_eq!(c.shortcut, None);
    assert!(PREVIEWABLE.contains(&"automation.write"));
    assert_eq!(
        PREVIEWABLE.len(),
        162,
        "own presets add mixer.rename_preset and mixer.delete_preset; Bounce in Place adds its two commands, of a track and of regions; the looper adds its eight changes, and the branches of its three presses, two clears and To Track; 8e adds automation.write; automation-curves Task 12b adds automation.set_shape; Task 6b adds the three release-fixes changes; groups-vcas-transport Task 7 adds the fourteen group and VCA commands; stems-import Task 8 adds track.set_instrument; slice s88 Task 10 adds the loop range's set and clear; Task 10b adds Insert Tempo Change and Insert Meter Change; gap slice Task 6 adds track.set_flags, mixer.rename_strip, lane.set_destination, lane.set_play_quantize and lane.set_play_shift; gap slice Task 7 adds region.set_gain, region.rename, region.move, region.trim, region.split, region.delete and region.set_fades; gap slice Task 8 adds midi.write_notes, midi.delete_notes, midi.move_notes, midi.set_notes, midi.write_controller and file.import_midi onto a track; gap slice Task 9 adds modify.move_notes, modify.length_notes, modify.humanize_notes and modify.thin_notes; gap slice Task 10 adds sequence.rename, sequence.delete, sequence.set_comment and sequence.set_key_slot; gap slice Task 11 adds transport.set_tempo, transport.set_meter, transport.remove_tempo, transport.remove_meter and marker.move; gap slice Task 12 adds drum.add_row, drum.rename_row, drum.split_row, drum.remove_row, track.choose_take, track.rename_take and track.delete_take; gap slice Task 13 adds lane.set_input, lane.set_monitor, lane.set_input_fx, lane.set_mpe, lane.track_synth, destination.set_return_latency, destination.set_midi_mix, destination.set_mpe, destination.add_midi and destination.edit_midi; gap slice Task 14 adds region.remove_fades, region.crossfade, region.remove_crossfade, sequence.make_reference, sequence.set_reference, sequence.make_private_copy, sequence.flatten and sequence.re_point; gap slice Task 15 adds media.rename by media, media.remove, file.set_song_info and transport.set_click; gap slice Task 16 adds mixer.set_sidechain, mixer.replace_insert and automation.set_mode; gap slice Task 17 adds the own branches media.convert, media.relink, file.project_settings, region.normalize, plugins.set_enabled, surface.add, surface.remove and surface.unlearn, and the layout branches transport.set_overdub, transport.set_punch, locator.set and locator.clear; MIDI effects Task 8a adds lane.set_fx_acts_on; midi-regions Task 12 adds edit.split_at_playhead; midi-regions Task 17 adds region.mute and region.create; Task 18 adds region.loop; Task 19 adds region.join; plugin-suite Task 6 adds mixer.load_preset; step sequencer Task 7 adds the eleven pattern edits and pattern.create"
    );
    let list = co_producer::list_json();
    let listed = list["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "automation.write")
        .expect("listed")
        .clone();
    assert_eq!(listed["previewable"], json!(true));
    assert_eq!(listed["class"], "change");
}

#[test]
fn creative_changes_only_through_a_preview() {
    let m = assert_code(
        "command.run",
        run("automation.write", fade()),
        ErrorCode::NotAllowed,
    );
    assert_eq!(
        m,
        "automation.write changes your work: preview it with co_producer.preview and apply it with the composer's yes."
    );
    let plan = json!([{"id": "automation.write", "params": fade()}]);
    assert_eq!(preview(plan.clone()), Ok(()));
    assert_eq!(
        gate(
            "co_producer.apply",
            json!({"token": "0123456789abcdef0123456789abcdef", "commands": plan})
        ),
        Ok(())
    );
    // A new song's first sequence is 0.
    let main = json!([{"id": "automation.write", "params": with(&fade(), "seq", json!(0))}]);
    assert_eq!(preview(main), Ok(()));
    // Every target form, and an empty list that clears the range.
    for target in [
        "fader:3",
        "pan:3",
        "mute:3",
        "solo:3",
        "send:3:1",
        "param:9:4",
    ] {
        let p = with(&with(&fade(), "target", json!(target)), "points", json!(""));
        assert_eq!(
            preview(json!([{"id": "automation.write", "params": p}])),
            Ok(()),
            "{target}"
        );
    }
}

#[test]
fn automation_write_shape_arg() {
    let ok = |shape: Option<&str>| {
        let p = match shape {
            Some(n) => with(&fade(), "shape", json!(n)),
            None => fade(),
        };
        preview(json!([{"id": "automation.write", "params": p}]))
    };
    assert_eq!(ok(None), Ok(()));
    for name in ["straight", "hold", "ease_in", "ease_out", "s_curve"] {
        assert_eq!(ok(Some(name)), Ok(()), "{name}");
    }
    let e = ok(Some("wobbly")).unwrap_err();
    assert!(
        e.message
            .contains("`shape` must be straight, hold, ease_in, ease_out or s_curve"),
        "{}",
        e.message
    );
}

#[test]
fn creative_commands_refuse_hostile_input() {
    let base = fade();
    let mut cases = vec![];
    for seq in [
        Value::Null,
        json!(-1),
        json!("2"),
        json!(1u64 << 53),
        json!(1.5),
    ] {
        cases.push(with(&base, "seq", seq));
    }
    for (key, value) in [
        ("end", json!(0)),
        ("end", Value::Null),
        ("start", Value::Null),
        ("start", json!(-1)),
        ("start", json!("0")),
        ("target", json!("fader:x")),
        ("target", json!("vel:1")),
        ("target", json!("fader:")),
        ("target", json!("fader:3:1")),
        ("target", json!("send:3")),
        ("target", json!("send:3:0")),
        ("target", json!("param:9")),
        ("target", json!("fader:-3")),
        ("target", json!("fader: 3")),
        ("target", json!("fader:3\u{0}")),
        ("target", json!("")),
        ("target", json!(3)),
        ("target", Value::Null),
        ("target", json!("1".repeat(70_000))),
        ("target", json!(format!("fader:{}", "1".repeat(70)))),
        ("points", Value::Null),
        ("points", json!(1)),
        ("points", json!("1".repeat(32_769))),
        ("points", json!("0:1e3")),
        ("points", json!("61441:0")),
        ("points", json!("0:0 0:1")),
        ("extra", json!(1)),
    ] {
        cases.push(with(&base, key, value));
    }
    // `end` equal to `start`, and before it.
    cases.push(json!({"seq": 1, "target": "fader:3", "start": 3840, "end": 3840, "points": ""}));
    cases.push(json!({"seq": 1, "target": "fader:3", "start": 3840, "end": 0, "points": ""}));
    all_invalid("automation.write", &cases);
    // A point list near its byte limit, but of too many points.
    let many: Vec<String> = (0..=1024).map(|i| format!("{i}:0")).collect();
    all_invalid(
        "automation.write",
        &[with(
            &with(&base, "points", json!(many.join(" "))),
            "end",
            json!(2000),
        )],
    );
    // 1024 points of long values fit the list's 32 768 bytes.
    let full: Vec<String> = (0..1024)
        .map(|i| format!("{}:-123456.123456", i * 60))
        .collect();
    let text = full.join(" ");
    assert!(text.len() > 4096 && text.len() <= registry::LIST_TEXT_MAX);
    assert_eq!(
        preview(json!([{"id": "automation.write", "params": with(&base, "points", json!(text))}])),
        Ok(())
    );
}

#[test]
fn starter_and_reads_only_on_the_co_producer_socket() {
    use core_control::client::{CallError, Client};
    use core_control::server::{Config, Server};
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let dev = Server::start(&sock, Config::default()).unwrap();
    let mut c = Client::connect(&sock).unwrap();
    let starter = json!({"spec": {"title": "Demo", "tempo": "120", "meter": "4/4",
        "tracks": [{"name": "Keys", "kind": "instrument"}]}});
    let calls = [
        ("co_producer.starter", starter),
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 2, "start": 0, "end": 61440}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": "fader:3", "start": 0, "end": 61440}),
        ),
    ];
    for (cmd, params) in &calls {
        match c.call(cmd, params.clone(), std::time::Duration::from_secs(20)) {
            Err(CallError::Reply(e)) => {
                assert_eq!(e.code, ErrorCode::NotAllowed, "{cmd}: {e}");
                assert!(e.message.contains("only on the Co-Producer socket"), "{e}");
            }
            other => panic!("{cmd}: {other:?}"),
        }
    }
    assert!(dev.next_call().is_none(), "the app never sees them");
    // The gate admits each with no request open.
    let mut admitted = calls.to_vec();
    admitted.extend([
        ("co_producer.midi_notes", json!({"seq": 1, "lane": 2})),
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 2, "window": "key"}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": "param:9:4", "start": 0, "end": 1, "window": 3}),
        ),
        // A new song's first sequence and track are 0.
        ("co_producer.midi_notes", json!({"seq": 0, "lane": 0})),
        (
            "co_producer.automation",
            json!({"seq": 0, "target": "fader:0", "start": 0, "end": 1}),
        ),
    ]);
    for (cmd, params) in admitted {
        assert_eq!(gate(cmd, params.clone()), Ok(()), "{cmd} {params}");
        assert!(
            validate(&req(cmd, params)).unwrap().is_co_producer(),
            "{cmd}"
        );
    }
    // The gate checks the whole spec, so the app never sees a bad one.
    let e = refused(
        "co_producer.starter",
        json!({"spec": {"title": "Demo", "tempo": "120", "meter": "4/3",
            "tracks": [{"name": "Keys", "kind": "instrument"}]}}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{}", e.message);
    let e = refused(
        "co_producer.starter",
        json!({"spec": {"title": "Demo", "tempo": "120", "meter": "4/4", "extra": 1,
            "tracks": [{"name": "Keys", "kind": "instrument"}]}}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(
        e.message
            .ends_with("Unknown key extra in the starter project."),
        "{}",
        e.message
    );
    for params in [
        json!({}),
        json!({"spec": "x"}),
        json!({"spec": []}),
        json!({"spec": {"title": "Demo"}, "window": 1}),
        json!({"spec": {}, "extra": 1}),
    ] {
        let e = refused("co_producer.starter", params.clone());
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}: {}", e.message);
    }
}

#[test]
fn reads_refuse_hostile_input() {
    let long = "1".repeat(70_000);
    for (cmd, params) in [
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 2, "start": 0}),
        ),
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 2, "end": 10}),
        ),
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 2, "start": 10, "end": 10}),
        ),
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 2, "start": 10, "end": 5}),
        ),
        ("co_producer.midi_notes", json!({"lane": 2})),
        ("co_producer.midi_notes", json!({"seq": 1})),
        ("co_producer.midi_notes", json!({"seq": -1, "lane": 2})),
        ("co_producer.midi_notes", json!({"seq": 1, "lane": -1})),
        ("co_producer.midi_notes", json!({"seq": "2", "lane": 2})),
        ("co_producer.midi_notes", json!({"seq": 1, "lane": "2"})),
        (
            "co_producer.midi_notes",
            json!({"seq": 1u64 << 53, "lane": 2}),
        ),
        ("co_producer.midi_notes", json!({"seq": "1", "lane": 2})),
        ("co_producer.midi_notes", json!({"seq": 1, "lane": -2})),
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 1u64 << 53}),
        ),
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 2, "extra": 1}),
        ),
        (
            "co_producer.midi_notes",
            json!({"seq": 1, "lane": 2, "window": long}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "start": 0, "end": 10}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": "fader:3", "start": 10, "end": 10}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": "fader:3", "start": 10, "end": 0}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": "fader:3", "start": 0}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": "fader:3", "start": 0, "end": 10, "extra": 1}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": "vel:1", "start": 0, "end": 10}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": long, "start": 0, "end": 10}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1, "target": "fader:3\u{0}", "start": 0, "end": 10}),
        ),
        (
            "co_producer.automation",
            json!({"seq": -1, "target": "fader:3", "start": 0, "end": 10}),
        ),
        (
            "co_producer.automation",
            json!({"seq": "2", "target": "fader:3", "start": 0, "end": 10}),
        ),
        (
            "co_producer.automation",
            json!({"seq": 1u64 << 53, "target": "fader:3", "start": 0, "end": 10}),
        ),
        (
            "co_producer.automation",
            json!({"target": "fader:3", "start": 0, "end": 10}),
        ),
    ] {
        let e = validate(&req(cmd, params.clone())).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::InvalidParams,
            "{cmd} {params}: {}",
            e.message
        );
    }
}

/// Plan 8e Task 6b: the release-fixes changes, each with valid explicit
/// targets.
fn fixes_changes() -> Vec<(&'static str, Value)> {
    vec![
        (
            "region.set_fade_shape",
            json!({"seq": 1, "lane": 2, "event": 3, "fade": "in", "shape": "s_curve"}),
        ),
        ("destination.set_sound", json!({"dest": 4, "sound": "pad"})),
        ("lane.set_output", json!({"seq": 1, "lane": 2, "output": 5})),
        (
            "lane.set_output",
            json!({"seq": 0, "lane": 0, "output": null}),
        ),
    ]
}

#[test]
fn fixes_commands_have_their_class() {
    for id in [
        "region.set_fade_shape",
        "destination.set_sound",
        "lane.set_output",
    ] {
        let c = registry::find(id).unwrap();
        assert_eq!(c.class, Class::Change, "{id}");
        assert!(PREVIEWABLE.contains(&id), "{id}");
    }
    // App-wide, as 8a Ruling 5's refused list: the channel's touches are
    // not the song's.
    let c = registry::find("automation.release_all").unwrap();
    assert_eq!(c.class, Class::Refused);
    assert!(!PREVIEWABLE.contains(&"automation.release_all"));
    let m = assert_code(
        "command.run",
        run("automation.release_all", json!({})),
        ErrorCode::NotAllowed,
    );
    assert_eq!(m, "Co-Producer cannot run automation.release_all.");
    let e = preview(json!([{"id": "automation.release_all", "params": {}}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert_eq!(e.message, "Co-Producer cannot run automation.release_all.");
    let list = co_producer::list_json();
    let commands = list["commands"].as_array().unwrap();
    assert!(commands.iter().all(|c| c["id"] != "automation.release_all"));
    for id in [
        "region.set_fade_shape",
        "destination.set_sound",
        "lane.set_output",
    ] {
        let c = commands.iter().find(|c| c["id"] == id).unwrap();
        assert_eq!(c["previewable"], json!(true), "{id}");
        assert_eq!(c["class"], "change", "{id}");
    }
}

#[test]
fn fixes_changes_only_through_a_preview() {
    for (id, params) in fixes_changes() {
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(
            m,
            format!(
                "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
            )
        );
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id} {params}"
        );
    }
    let plan: Vec<Value> = fixes_changes()
        .into_iter()
        .map(|(id, params)| json!({"id": id, "params": params}))
        .collect();
    assert_eq!(preview(Value::Array(plan.clone())), Ok(()));
    assert_eq!(
        gate(
            "co_producer.apply",
            json!({"token": "0123456789abcdef0123456789abcdef", "commands": plan})
        ),
        Ok(())
    );
    // A plan names its targets: the selection is the composer's, not
    // Co-Producer's.
    for (id, params, want) in [
        (
            "region.set_fade_shape",
            json!({"fade": "in", "shape": "linear"}),
            "region.set_fade_shape: name the region's `seq`, `lane` and `event`",
        ),
        (
            "region.set_fade_shape",
            json!({"seq": 1, "fade": "in", "shape": "linear"}),
            "region.set_fade_shape: name the region's `seq`, `lane` and `event`",
        ),
        (
            "lane.set_output",
            json!({"output": 3}),
            "lane.set_output: name the track's `seq` and `lane`",
        ),
        (
            "lane.set_output",
            json!({"lane": 2, "output": 3}),
            "lane.set_output: name the track's `seq` and `lane`",
        ),
    ] {
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id} {params}");
        assert!(e.message.contains(want), "{id} {params}: {}", e.message);
    }
}

#[test]
fn fixes_commands_refuse_hostile_input() {
    let long = json!("x".repeat(70_000));
    let fade = json!({"seq": 1, "lane": 2, "event": 3, "fade": "in", "shape": "s_curve"});
    let mut cases = vec![];
    for (key, value) in [
        ("fade", Value::Null),
        ("shape", Value::Null),
        ("fade", json!("middle")),
        ("fade", json!("In")),
        ("fade", json!(1)),
        ("fade", json!("in\u{0}")),
        ("shape", json!("cubic")),
        ("shape", json!("s_curve\u{0}")),
        ("shape", long.clone()),
        ("event", json!(-1)),
        ("event", json!("3")),
        ("event", json!(1u64 << 63)),
        ("seq", json!(1.5)),
        ("lane", json!(true)),
        ("extra", json!(1)),
    ] {
        cases.push(with(&fade, key, value));
    }
    all_invalid("region.set_fade_shape", &cases);
    let sound = json!({"dest": 4, "sound": "pad"});
    let mut cases = vec![];
    for (key, value) in [
        ("dest", Value::Null),
        ("sound", Value::Null),
        ("dest", json!("4")),
        ("dest", json!(-1)),
        ("dest", json!(1u64 << 63)),
        ("sound", json!("Pad")),
        ("sound", json!("kazoo")),
        ("sound", json!("pad\u{0}")),
        ("sound", json!(3)),
        ("sound", long.clone()),
        ("extra", json!(1)),
    ] {
        cases.push(with(&sound, key, value));
    }
    all_invalid("destination.set_sound", &cases);
    let output = json!({"seq": 1, "lane": 2, "output": 5});
    let mut cases = vec![];
    for (key, value) in [
        ("output", Value::Null),
        ("output", json!("5")),
        ("output", json!(-1)),
        ("output", json!(true)),
        ("output", json!(1e30)),
        ("output", json!("a\u{0}b")),
        ("output", long.clone()),
        ("seq", json!(-1)),
        ("lane", json!("2")),
        ("bus", json!(1)),
    ] {
        cases.push(with(&output, key, value));
    }
    all_invalid("lane.set_output", &cases);
    // A strip, a slot or a bus is not a destination or an output: the
    // wrong key is refused, as any unknown key.
    all_invalid(
        "destination.set_sound",
        &[json!({"strip": 4, "sound": "pad"})],
    );
    all_invalid(
        "lane.set_output",
        &[json!({"seq": 1, "lane": 2, "strip": 5})],
    );
}

/// Plan 8f Task 1: sends `cmd` on `stream` and answers it from `server`;
/// returns the call the app saw.
fn app_sees(
    server: &core_control::server::Server,
    stream: &mut core_control::transport::Stream,
    cmd: &str,
    params: Value,
) -> core_control::server::Call {
    use std::io::{BufRead, BufReader, Write};
    let line = core_control::protocol::request_line(&RequestId::Num(1), cmd, &params);
    stream.write_all(format!("{line}\n").as_bytes()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let call = loop {
        if let Some(c) = server.next_call() {
            break c;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{cmd} {params} never reached the app"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert!(server.reply(call.token, Ok(json!({}))));
    let mut reply = String::new();
    BufReader::new(stream.try_clone().unwrap())
        .read_line(&mut reply)
        .unwrap();
    assert!(reply.contains("\"ok\":true"), "{reply}");
    call
}

/// Plan 8f Ruling 1: only the composer turns counting on or off, or
/// deletes the records.
#[test]
fn time_settings_are_never_co_producers() {
    use core_control::client::{CallError, Client};
    use core_control::server::{Config, Role, Server};
    use core_control::transport::Stream;
    assert_eq!(registry::METRICS_SETTING, "settings.co_producer_metrics");
    assert_eq!(
        registry::DELETE_TIME_RECORDS,
        "settings.delete_time_records"
    );
    let cases = [
        (registry::METRICS_SETTING, json!({"on": true})),
        (registry::DELETE_TIME_RECORDS, json!({})),
    ];
    for (id, _) in &cases {
        let spec = registry::find(id).unwrap_or_else(|| panic!("{id} is not registered"));
        assert_eq!(spec.class, Class::Refused, "{id}");
        assert_eq!(effective_class(spec, &[]), Class::Refused, "{id}");
    }
    let list = co_producer::list_json();
    let listed = list["commands"].as_array().unwrap();
    for (id, _) in &cases {
        assert!(listed.iter().all(|c| c["id"] != *id), "{id} is listed");
    }
    for (id, params) in &cases {
        assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
    }
    // Through the Co-Producer socket itself: the app never sees them.
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let server = Server::start(
        &sock,
        Config {
            role: Role::CoProducer,
            ..Config::default()
        },
    )
    .unwrap();
    let mut c = Client::connect(&sock).unwrap();
    for (id, params) in &cases {
        match c.call(
            "command.run",
            run(id, params.clone()),
            std::time::Duration::from_secs(20),
        ) {
            Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::NotAllowed, "{id}: {e}"),
            other => panic!("{id}: {other:?}"),
        }
    }
    assert!(server.next_call().is_none(), "the app never sees them");
    drop(server);
    // On the developer socket both reach the app.
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let dev = Server::start(&sock, Config::default()).unwrap();
    let mut s = Stream::connect(&sock).unwrap();
    for (id, params) in &cases {
        let call = app_sees(&dev, &mut s, "command.run", run(id, params.clone()));
        match call.command {
            core_control::Command::CommandRun { id: got, .. } => assert_eq!(got, *id),
            other => panic!("{id}: {other:?}"),
        }
    }
}

/// Plan 8f Ruling 6: the read is the Co-Producer socket's alone.
#[test]
fn metrics_reads_only_on_the_co_producer_socket() {
    use core_control::client::{CallError, Client};
    use core_control::server::{Config, Server};
    let d = private_tmp();
    let sock = d.path().join("ctl").join("s.sock");
    let dev = Server::start(&sock, Config::default()).unwrap();
    let mut c = Client::connect(&sock).unwrap();
    for params in [json!({}), json!({"days": 7})] {
        match c.call(
            "co_producer.metrics",
            params.clone(),
            std::time::Duration::from_secs(20),
        ) {
            Err(CallError::Reply(e)) => {
                assert_eq!(e.code, ErrorCode::NotAllowed, "{params}: {e}");
                assert!(e.message.contains("only on the Co-Producer socket"), "{e}");
            }
            other => panic!("{params}: {other:?}"),
        }
    }
    assert!(dev.next_call().is_none(), "the app never sees it");
    // The gate admits it with no request open: it only reads.
    for params in [
        json!({}),
        json!({"days": 7, "window": 3}),
        json!({"days": 1}),
        json!({"days": 3650}),
        json!({"window": "key"}),
        json!({"window": "main"}),
    ] {
        assert_eq!(
            gate("co_producer.metrics", params.clone()),
            Ok(()),
            "{params}"
        );
        assert!(
            validate(&req("co_producer.metrics", params))
                .unwrap()
                .is_co_producer()
        );
    }
}

/// Plan 8f Task 1: every hostile `co_producer.metrics` is `invalid_params`.
#[test]
fn metrics_read_refuses_hostile_input() {
    use core_control::request::METRICS_DAYS_MAX;
    assert_eq!(METRICS_DAYS_MAX, 3650);
    let long = json!("x".repeat(70_000));
    let mut cases = vec![];
    for days in [
        json!(0),
        json!(3651),
        json!(-1),
        json!("7"),
        json!(7.5),
        Value::Null,
        json!(1u64 << 53),
        json!(true),
        json!([7]),
        json!("7\u{0}"),
        long.clone(),
    ] {
        cases.push(json!({ "days": days }));
    }
    for window in [
        json!("Key"),
        json!("3"),
        json!(0),
        json!(-1),
        json!(1.5),
        json!(true),
        json!("key\u{0}"),
        json!(1u64 << 63),
        long.clone(),
    ] {
        cases.push(json!({ "window": window }));
    }
    cases.push(json!({"extra": 1}));
    cases.push(json!({"days": 7, "song": "x"}));
    for params in cases {
        let e = refused("co_producer.metrics", params.clone());
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}: {}", e.message);
    }
}

// ---- groups-vcas-transport Task 7: groups and VCAs (Ruling 10). ----

/// The twelve group and VCA changes and removes, with valid params.
fn group_changes() -> Vec<(&'static str, Value)> {
    vec![
        ("mixer.rename_group", json!({"group": 1, "name": "Kit"})),
        (
            "mixer.set_group_colour",
            json!({"group": 1, "colour": "blue"}),
        ),
        ("mixer.add_to_group", json!({"group": 1, "strips": "2,3"})),
        (
            "mixer.remove_from_group",
            json!({"group": 1, "strips": "2"}),
        ),
        ("mixer.set_group_links", json!({"group": 1, "mute": false})),
        ("mixer.delete_group", json!({"group": 1})),
        ("mixer.rename_vca", json!({"vca": 1, "name": "Kit"})),
        ("mixer.set_vca_colour", json!({"vca": 1, "colour": "teal"})),
        ("mixer.assign_vca", json!({"vca": 1, "strips": "2"})),
        ("mixer.unassign_vca", json!({"vca": 1, "strips": "2"})),
        ("mixer.set_vca", json!({"vca": 1, "gain_db": "-3"})),
        ("mixer.delete_vca", json!({"vca": 1})),
    ]
}

#[test]
fn empty_groups_and_vcas_are_adds() {
    let direct = |id: &str| {
        format!(
            "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
        )
    };
    let list = co_producer::list_json();
    let commands = list["commands"].as_array().unwrap();
    for id in ["mixer.new_group", "mixer.new_vca"] {
        let spec = registry::find(id).unwrap();
        assert_eq!(spec.class, Class::Add, "{id}");
        assert_eq!(effective_class(spec, &[]), Class::Add, "{id}");
        assert_eq!(
            effective_class(spec, &[("name".into(), ArgValue::Text("Kit".into()))]),
            Class::Add,
            "{id}"
        );
        assert_eq!(
            effective_class(spec, &[("strips".into(), ArgValue::Text("2".into()))]),
            Class::Change,
            "{id}"
        );
        // Empty, it runs directly.
        for params in [
            json!({}),
            json!({"name": "Kit"}),
            json!({"name": "Kit", "colour": "red"}),
        ] {
            assert_eq!(
                gate("command.run", run(id, params.clone())),
                Ok(()),
                "{id} {params}"
            );
            // An add needs no preview.
            let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
            assert_eq!(e.code, ErrorCode::NotAllowed, "{id}: {}", e.message);
            assert_eq!(
                e.message,
                format!("{id} needs no preview: run it with command.run.")
            );
        }
        // With `strips` it changes the composer's strips.
        for params in [
            json!({"strips": "2"}),
            json!({"strips": "2,3", "name": "Kit"}),
        ] {
            let m = assert_code(
                "command.run",
                run(id, params.clone()),
                ErrorCode::NotAllowed,
            );
            assert_eq!(m, direct(id), "{params}");
            assert_eq!(
                preview(json!([{"id": id, "params": params}])),
                Ok(()),
                "{id} {params}"
            );
        }
        // Listed as an add, previewable for its `strips` form.
        let c = commands.iter().find(|c| c["id"] == id).unwrap();
        assert_eq!(c["class"], "add", "{id}");
        assert_eq!(c["previewable"], json!(true), "{id}");
    }
    // A plan holding both, with strips, then a VCA move.
    let plan = json!([
        {"id": "mixer.new_group", "params": {"strips": "2,3"}},
        {"id": "mixer.new_vca", "params": {"strips": "2", "name": "Kit"}},
        {"id": "mixer.set_vca", "params": {"vca": 1, "gain_db": "-3"}},
    ]);
    assert_eq!(preview(plan.clone()), Ok(()));
    assert_eq!(
        gate(
            "co_producer.apply",
            json!({"token": "0123456789abcdef0123456789abcdef", "commands": plan})
        ),
        Ok(())
    );
    // Hostile `strips` is refused before the gate's class.
    for bad in [json!(""), json!("0"), json!("2,2"), json!("x"), json!(2)] {
        let e = refused("command.run", run("mixer.new_vca", json!({"strips": bad})));
        assert_eq!(e.code, ErrorCode::InvalidParams, "{bad}: {}", e.message);
    }
}

#[test]
fn group_and_vca_changes_only_through_a_preview() {
    let direct = |id: &str| {
        format!(
            "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
        )
    };
    let changes = group_changes();
    let ids: Vec<&str> = changes.iter().map(|(id, _)| *id).collect();
    let want: Vec<&str> = registry::GROUP_IDS
        .iter()
        .copied()
        .filter(|id| !["mixer.new_group", "mixer.new_vca"].contains(id))
        .collect();
    assert_eq!(ids, want, "the twelve change and remove ids");
    let list = co_producer::list_json();
    let commands = list["commands"].as_array().unwrap();
    for (id, params) in &changes {
        assert!(PREVIEWABLE.contains(id), "{id}");
        let c = commands.iter().find(|c| c["id"] == *id).unwrap();
        assert_eq!(c["previewable"], json!(true), "{id}");
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(m, direct(id));
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id} {params}"
        );
    }
    let plan: Vec<Value> = changes
        .iter()
        .map(|(id, params)| json!({"id": id, "params": params}))
        .collect();
    assert_eq!(preview(Value::Array(plan.clone())), Ok(()));
    assert_eq!(
        gate(
            "co_producer.apply",
            json!({"token": "0123456789abcdef0123456789abcdef", "commands": plan})
        ),
        Ok(())
    );
}

/// A VCA's fader is a target of every automation command and of the read,
/// spelt `vca:<id>`; a malformed one gets the grammar's own sentence.
#[test]
fn a_vcas_fader_is_an_automation_target() {
    let range = json!({"seq": 1, "target": "vca:1", "start": 0, "end": 61440});
    let with = |name: &str, value: &str| {
        let mut p = range.clone();
        p[name] = json!(value);
        p
    };
    for (id, params) in [
        ("automation.write", with("points", "0:0")),
        ("automation.set_shape", with("shape", "hold")),
        ("automation.thin", with("amount", "low")),
    ] {
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id}"
        );
    }
    assert_eq!(gate("co_producer.automation", range.clone()), Ok(()));
    for odd in ["vca:", "vca:x", "vca:1:2", "VCA:1"] {
        let m = registry::automation_target(odd).unwrap_err();
        assert!(m.starts_with("must be fader:"), "{odd}: {m}");
        assert!(m.contains("vca:<vca>"), "{odd}: {m}");
    }
}

/// Slice s88 Task 10: the loop range's set and clear preview, each naming
/// its sequence; Set Loop to Selection is the composer's alone.
#[test]
fn loop_range_commands_preview_with_a_sequence() {
    const SET: &str = "transport.set_loop_range";
    const CLEAR: &str = "transport.clear_loop_range";
    for (id, class, title, menu_item) in [
        (SET, Class::Change, "Set Loop Range", false),
        (CLEAR, Class::Remove, "Clear Loop Range", true),
        (
            "transport.loop_to_selection",
            Class::Refused,
            "Set Loop to Selection",
            true,
        ),
    ] {
        let c = registry::find(id).unwrap();
        assert_eq!((c.class, c.menu, c.title), (class, "Transport", title));
        assert_eq!(c.menu_item, menu_item, "{id}");
        assert!(c.document, "{id}");
        assert_eq!(c.shortcut, None, "{id}");
    }
    // Right after Loop, in this order.
    let ids: Vec<&str> = COMMANDS.iter().map(|c| c.id).collect();
    let at = ids.iter().position(|i| *i == "transport.loop").unwrap();
    assert_eq!(
        ids[at + 1..at + 4],
        [SET, CLEAR, "transport.loop_to_selection"]
    );
    let names = |id: &str| -> Vec<(&str, bool)> {
        registry::find(id)
            .unwrap()
            .params
            .iter()
            .map(|p| (p.name, p.required))
            .collect()
    };
    assert_eq!(names(SET), [("seq", false), ("start", true), ("end", true)]);
    assert_eq!(names(CLEAR), [("seq", false)]);
    assert!(names("transport.loop_to_selection").is_empty());

    for id in [SET, CLEAR] {
        assert!(PREVIEWABLE.contains(&id), "{id}");
    }
    assert!(!PREVIEWABLE.contains(&"transport.loop_to_selection"));
    let set = json!({"seq": 0, "start": 2 * 61_440, "end": 4 * 61_440});
    let clear = json!({"seq": 0});
    for (id, params) in [(SET, set.clone()), (CLEAR, clear.clone())] {
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id}"
        );
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(
            m,
            format!(
                "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
            )
        );
    }
    // Without `seq` a plan could land on whichever sequence is shown.
    for (id, params) in [
        (SET, json!({"start": 0, "end": 61_440})),
        (CLEAR, json!({})),
    ] {
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id}: {}", e.message);
        assert_eq!(e.message, format!("{id}: name the sequence's `seq`"));
    }
    let m = assert_code(
        "command.run",
        json!({"id": "transport.loop_to_selection"}),
        ErrorCode::NotAllowed,
    );
    assert_eq!(m, "Co-Producer cannot run transport.loop_to_selection.");
    let e = preview(json!([{"id": "transport.loop_to_selection"}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert_eq!(
        e.message,
        "Co-Producer cannot run transport.loop_to_selection."
    );
    // Hostile ends are refused before the app sees them.
    let mut cases = Vec::new();
    for name in ["start", "end"] {
        cases.push(with(&set, name, Value::Null));
        for bad in [json!(-1), json!("0"), json!(2.5), json!((1_i64 << 40) + 1)] {
            cases.push(with(&set, name, bad));
        }
    }
    for bad in [json!(-1), json!("0"), json!(u64::MAX)] {
        cases.push(with(&set, "seq", bad.clone()));
        all_invalid(CLEAR, &[with(&clear, "seq", bad)]);
    }
    cases.push(with(&set, "on", json!(true)));
    all_invalid(SET, &cases);
    all_invalid(CLEAR, &[with(&clear, "start", json!(0))]);
}

/// Slice s88 Task 10b: Insert Tempo Change and Insert Meter Change
/// preview, each naming its sequence and its tick; the BPM and the meter
/// are checked on both sockets.
#[test]
fn insert_commands_preview_with_a_sequence_and_a_tick() {
    const TEMPO: &str = "transport.insert_tempo";
    const METER: &str = "transport.insert_meter";
    for (id, title, value) in [
        (TEMPO, "Insert Tempo Change", "bpm"),
        (METER, "Insert Meter Change", "meter"),
    ] {
        let c = registry::find(id).unwrap();
        assert_eq!(
            (c.class, c.menu, c.title),
            (Class::Change, "Transport", title)
        );
        assert!(c.menu_item && c.document, "{id}");
        assert_eq!(c.shortcut, None, "{id}");
        let names: Vec<(&str, bool)> = c.params.iter().map(|p| (p.name, p.required)).collect();
        let mut want = vec![("seq", false), ("tick", false), (value, false)];
        if id == TEMPO {
            want.push(("shape", false));
        }
        assert_eq!(names, want);
        assert!(PREVIEWABLE.contains(&id), "{id}");
    }
    // Right after Clear Loop Range's group, in this order.
    let ids: Vec<&str> = COMMANDS.iter().map(|c| c.id).collect();
    let at = ids
        .iter()
        .position(|i| *i == "transport.loop_to_selection")
        .unwrap();
    assert_eq!(ids[at + 1..at + 3], [TEMPO, METER]);

    let tempo = json!({"seq": 0, "tick": 2 * 61_440, "bpm": "90"});
    let meter = json!({"seq": 0, "tick": 2 * 61_440 + 100, "meter": "3/4"});
    for (id, params) in [(TEMPO, &tempo), (METER, &meter)] {
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id}"
        );
        // The value is the Co-Producer's to give, or the one in force.
        let (key, _) = params
            .as_object()
            .unwrap()
            .iter()
            .find(|(k, _)| *k != "seq" && *k != "tick")
            .unwrap();
        assert_eq!(
            preview(json!([{"id": id, "params": with(params, key, Value::Null)}])),
            Ok(()),
            "{id} without `{key}`"
        );
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert_eq!(
            m,
            format!(
                "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
            )
        );
        // A plan holds explicit targets.
        for missing in ["seq", "tick"] {
            let e = preview(json!([{"id": id, "params": with(params, missing, Value::Null)}]))
                .unwrap_err();
            assert_eq!(e.code, ErrorCode::InvalidParams, "{id}: {}", e.message);
            assert_eq!(
                e.message,
                format!("{id}: name the sequence's `seq` and the `tick`")
            );
        }
    }
    // The BPM and the meter, refused on both sockets, naming the parameter.
    for (id, params, key, bad) in [
        (TEMPO, &tempo, "bpm", "abc"),
        (TEMPO, &tempo, "bpm", "4"),
        (TEMPO, &tempo, "bpm", "1000"),
        (METER, &meter, "meter", "5/5"),
        (METER, &meter, "meter", "x"),
    ] {
        let params = with(params, key, json!(bad));
        let e = validate(&req("command.run", run(id, params.clone()))).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::InvalidParams,
            "{id} {bad}: {}",
            e.message
        );
        assert!(
            e.message.contains(&format!("`{key}`")),
            "{id} {bad}: {}",
            e.message
        );
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::InvalidParams,
            "{id} {bad}: {}",
            e.message
        );
        assert!(
            e.message.contains(&format!("`{key}`")),
            "{id} {bad}: {}",
            e.message
        );
    }
    // A decimal BPM and the edges of the range are good.
    for bpm in ["5", "999", "133.5"] {
        assert_eq!(
            preview(json!([{"id": TEMPO, "params": with(&tempo, "bpm", json!(bpm))}])),
            Ok(()),
            "{bpm}"
        );
    }
    // Hostile ticks and sequences are refused before the app sees them.
    for (id, params) in [(TEMPO, &tempo), (METER, &meter)] {
        let mut cases = Vec::new();
        for bad in [json!(-1), json!("0"), json!(2.5), json!((1_i64 << 40) + 1)] {
            cases.push(with(params, "tick", bad));
        }
        for bad in [json!(-1), json!("0"), json!(u64::MAX)] {
            cases.push(with(params, "seq", bad));
        }
        cases.push(with(params, "on", json!(true)));
        cases.push(with(params, "name", json!("x")));
        all_invalid(id, &cases);
    }
}

/// Windows: `/` and `\` are both separators, so either spelling is in
/// normal form; a trailing separator, a `.` part or a doubled separator is
/// not.
#[cfg(windows)]
#[test]
fn windows_paths_are_normal_with_either_separator() {
    use core_control::co_producer::is_normal;
    for p in ["C:\\a\\b", "C:/a/b", "C:\\a/b"] {
        assert!(is_normal(Path::new(p)), "{p}");
    }
    for p in ["C:\\a\\", "C:/a/", "C:\\a\\.", "C:\\a\\\\b", "C:/a//b"] {
        assert!(!is_normal(Path::new(p)), "{p}");
    }
}

/// A valid `automation.set_shape`: the fade's range and target, one shape.
fn set_shape() -> Value {
    json!({"seq": 1, "target": "fader:3", "start": 0, "end": 61440, "shape": "s_curve"})
}

/// `automation.set_shape` is creative: it reaches Co-Producer only through
/// a preview and the composer's yes, as `automation.write` does.
#[test]
fn set_shape_goes_through_a_preview() {
    let c = registry::find("automation.set_shape").unwrap();
    assert_eq!(c.class, Class::Change);
    assert_eq!(c.title, "Set Curve Shape");
    assert!(!c.menu_item, "key-only");
    assert!(registry::CREATIVE_IDS.contains(&"automation.set_shape"));
    assert!(PREVIEWABLE.contains(&"automation.set_shape"));
    let m = assert_code(
        "command.run",
        run("automation.set_shape", set_shape()),
        ErrorCode::NotAllowed,
    );
    assert_eq!(
        m,
        "automation.set_shape changes your work: preview it with co_producer.preview and apply it with the composer's yes."
    );
    let plan = json!([{"id": "automation.set_shape", "params": set_shape()}]);
    assert_eq!(preview(plan.clone()), Ok(()));
    assert_eq!(
        gate(
            "co_producer.apply",
            json!({"token": "0123456789abcdef0123456789abcdef", "commands": plan})
        ),
        Ok(())
    );
    for name in ["straight", "hold", "ease_in", "ease_out", "s_curve"] {
        let p = with(&set_shape(), "shape", json!(name));
        assert_eq!(
            preview(json!([{"id": "automation.set_shape", "params": p}])),
            Ok(()),
            "{name}"
        );
    }
    for target in ["pan:3", "mute:3", "solo:3", "send:3:1", "param:9:4"] {
        let p = with(&set_shape(), "target", json!(target));
        assert_eq!(
            preview(json!([{"id": "automation.set_shape", "params": p}])),
            Ok(()),
            "{target}"
        );
    }
    // The shape is required and checked; so are the range and the target.
    let wobbly = with(&set_shape(), "shape", json!("wobbly"));
    let e = preview(json!([{"id": "automation.set_shape", "params": wobbly}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(
        e.message
            .contains("`shape` must be straight, hold, ease_in, ease_out or s_curve"),
        "{}",
        e.message
    );
    all_invalid(
        "automation.set_shape",
        &[
            with(&set_shape(), "shape", Value::Null),
            with(&set_shape(), "start", Value::Null),
            with(&set_shape(), "end", json!(0)),
            with(&set_shape(), "target", json!("velocity:3")),
            with(&set_shape(), "target", json!("vca:x")),
            with(&set_shape(), "points", json!("0:0")),
        ],
    );
}

/// Insert Tempo Change's `shape` goes through the same preview.
#[test]
fn insert_tempo_shape_goes_through_a_preview() {
    let tempo = json!({"seq": 0, "tick": 61_440, "bpm": "90", "shape": "ease_out"});
    let plan = json!([{"id": "transport.insert_tempo", "params": tempo}]);
    assert_eq!(preview(plan.clone()), Ok(()));
    assert_code(
        "command.run",
        run("transport.insert_tempo", tempo.clone()),
        ErrorCode::NotAllowed,
    );
    for name in ["straight", "hold", "ease_in", "ease_out", "s_curve"] {
        let p = with(&tempo, "shape", json!(name));
        assert_eq!(
            preview(json!([{"id": "transport.insert_tempo", "params": p}])),
            Ok(()),
            "{name}"
        );
    }
    all_invalid(
        "transport.insert_tempo",
        &[
            with(&tempo, "shape", json!("wobbly")),
            with(&tempo, "shape", json!(3)),
        ],
    );
    // A meter change has no segment to shape.
    all_invalid(
        "transport.insert_meter",
        &[json!({"seq": 0, "tick": 61_440, "meter": "3/4", "shape": "hold"})],
    );
}

/// The two lane toggles run with `command.run` and no preview: they only
/// change what the arrange window shows. Nothing else in `ui.*` gets that.
#[test]
fn lane_toggles_run_without_a_preview() {
    let ok = |id: &str, params: Value| {
        assert_eq!(
            gate("command.run", run(id, params.clone())),
            Ok(()),
            "{id} {params}"
        );
    };
    ok("ui.tempo_lane", json!({}));
    ok("ui.tempo_lane", json!({"on": true}));
    ok("ui.tempo_lane", json!({"on": false}));
    ok("ui.tempo_lane", json!({"height": 120}));
    ok("ui.track_height", json!({"track": 4, "height": 120}));
    let lane = json!({"track": 4, "target": "fader:3"});
    ok("ui.automation_lane", lane.clone());
    ok("ui.automation_lane", with(&lane, "on", json!(true)));
    ok("ui.automation_lane", with(&lane, "on", json!(false)));
    ok("ui.automation_lane", with(&lane, "height", json!(120)));
    for target in [
        "pan:3",
        "mute:3",
        "solo:3",
        "send:3:1",
        "param:9:4",
        "vca:2",
    ] {
        ok("ui.automation_lane", with(&lane, "target", json!(target)));
    }
    // Checked like every call: bad params are refused, not run.
    for (id, params) in [
        ("ui.tempo_lane", json!({"on": "yes"})),
        ("ui.tempo_lane", json!({"track": 1})),
        ("ui.tempo_lane", json!({"height": 20})),
        ("ui.track_height", json!({"track": 4})),
        ("ui.track_height", json!({"height": 100})),
        ("ui.track_height", json!({"track": 4, "height": 401})),
        ("ui.automation_lane", with(&lane, "target", Value::Null)),
        ("ui.automation_lane", with(&lane, "track", Value::Null)),
        (
            "ui.automation_lane",
            with(&lane, "target", json!("velocity:3")),
        ),
        (
            "ui.automation_lane",
            with(&lane, "target", json!("fader:x")),
        ),
        ("ui.automation_lane", with(&lane, "target", json!("vca:x"))),
        ("ui.automation_lane", with(&lane, "track", json!(-1))),
        ("ui.automation_lane", with(&lane, "height", json!(20))),
        ("ui.automation_lane", with(&lane, "height", json!(401))),
    ] {
        assert_code("command.run", run(id, params), ErrorCode::InvalidParams);
    }
    // They need no preview, and a plan has no place for them.
    for (id, params) in [
        ("ui.tempo_lane", json!({"on": true})),
        ("ui.automation_lane", lane.clone()),
    ] {
        assert!(!PREVIEWABLE.contains(&id), "{id}");
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotAllowed, "{id}");
        assert_eq!(registry::find(id).unwrap().class, Class::Read);
    }
    // Every other ui.* command stays refused: only these two lanes and the
    // two view switches (read for Co-Producer) are let through.
    let open: Vec<&str> = COMMANDS
        .iter()
        .filter(|c| c.id.starts_with("ui.") && effective_class(c, &[]) != Class::Refused)
        .map(|c| c.id)
        .collect();
    assert_eq!(
        open,
        [
            "ui.view_arrange",
            "ui.view_mix",
            "ui.tempo_lane",
            "ui.automation_lane",
            "ui.track_height"
        ]
    );
    for id in ["ui.toggle_left", "ui.toggle_right"] {
        assert_code("command.run", run(id, json!({})), ErrorCode::NotAllowed);
    }
}

/// Gap slice Task 17: every change or remove command is translated,
/// branched or excluded, exactly one of them; nothing is left for later.
#[test]
fn nothing_is_pending() {
    use core_control::co_producer::{OWN_BRANCHES, TRANSLATED, excluded_reason};
    for c in COMMANDS {
        let k = [c.class, effective_class(c, &[])];
        if !k.iter().any(|k| matches!(k, Class::Change | Class::Remove)) {
            continue;
        }
        let homes = [
            TRANSLATED.contains(&c.id),
            OWN_BRANCHES.contains(&c.id),
            excluded_reason(c.id).is_some(),
        ];
        assert_eq!(homes.iter().filter(|h| **h).count(), 1, "{}", c.id);
    }
    for id in OWN_BRANCHES {
        assert!(registry::find(id).is_some(), "{id} is not registered");
        assert!(!TRANSLATED.contains(id), "{id}");
        assert!(excluded_reason(id).is_none(), "{id}");
    }
}

#[test]
fn the_exclusion_list_names_real_commands_with_reasons() {
    for (id, why) in co_producer::EXCLUDED {
        assert!(registry::find(id).is_some(), "{id}");
        assert!(why.len() >= 12, "{id}: give a reason");
        assert!(!co_producer::TRANSLATED.contains(id), "{id}");
    }
}

#[test]
fn previewable_is_the_table_and_the_branches() {
    let mut want: Vec<&str> = co_producer::TRANSLATED.to_vec();
    want.extend(co_producer::OWN_BRANCHES);
    assert_eq!(*PREVIEWABLE, want);
}

#[test]
fn b2_is_lifted() {
    let f = |id| registry::find(id).unwrap();
    assert_eq!(effective_class(f("track.duplicate"), &[]), Class::Add);
    assert_eq!(effective_class(f("file.import_midi"), &[]), Class::Add);
    assert_eq!(
        effective_class(f("file.import_midi"), &[("lane".into(), ArgValue::Int(2))]),
        Class::Change
    );
    // Taking the file's tempo into the open sequence changes it.
    let midi = f("file.import_midi");
    let flag = |n: &str, v| (n.to_string(), ArgValue::Flag(v));
    // Gap slice Task 17: it changes the song's tempo map from a file, so
    // Co-Producer never runs it.
    assert_eq!(
        effective_class(midi, &[flag("use_tempo", true)]),
        Class::Refused
    );
    assert_eq!(
        effective_class(midi, &[flag("use_tempo", true), flag("new_project", true)]),
        Class::Add
    );
    assert_eq!(
        effective_class(midi, &[flag("use_tempo", false)]),
        Class::Add
    );
    // A DAWproject merge is refused; the new-project form is an add.
    let dp = f("file.import_dawproject");
    let t = |n: &str, v: &str| (n.to_string(), ArgValue::Text(v.into()));
    assert_eq!(effective_class(dp, &[t("mode", "new")]), Class::Add);
    for a in [
        t("mode", "merge"),
        t("project", "/tmp/a.vizdaw"),
        t("snapshot", "3"),
    ] {
        assert_eq!(
            effective_class(dp, std::slice::from_ref(&a)),
            Class::Refused
        );
    }
    let m = assert_code(
        "command.run",
        run(
            "file.import_dawproject",
            json!({"path": "/tmp/a.dawproject", "mode": "merge"}),
        ),
        ErrorCode::NotAllowed,
    );
    assert!(m.contains("cannot run file.import_dawproject"), "{m}");
}

#[test]
fn co_producer_only_classes_leave_the_registry_alone() {
    for (id, want) in [
        ("ui.view_mix", Class::Read),
        ("window.song_notes", Class::Read),
        ("editors.close_detail", Class::Read),
        ("file.import_stems", Class::Add),
        ("file.import_aaf", Class::Add),
        ("surface.add", Class::Change),
        ("surface.learn", Class::Change),
        ("surface.inject", Class::Refused),
        ("file.open", Class::Refused),
    ] {
        let spec = registry::find(id).unwrap();
        assert_eq!(effective_class(spec, &[]), want, "{id}");
        if want != Class::Refused {
            assert_eq!(spec.class, Class::Refused, "{id}: the registry class stays");
        }
    }
}

/// Gap slice Task 19 (M1, M2, M5, M6): `selection.set`, `sequence.show`
/// and `media.users` are reads; `plugins.rescan` stays refused in the
/// registry and is a read for Co-Producer only (spec §12 C5). Each is let
/// through `command.run` on the Co-Producer socket with its arguments; a
/// bad argument is refused before the app sees it, naming the parameter.
#[test]
fn the_new_reads_are_let_through() {
    let rescan = registry::find("plugins.rescan").unwrap();
    assert_eq!(rescan.class, Class::Refused);
    assert_eq!(effective_class(rescan, &[]), Class::Read);
    for id in ["selection.set", "sequence.show", "media.users"] {
        assert_eq!(registry::find(id).unwrap().class, Class::Read, "{id}");
        assert!(!PREVIEWABLE.contains(&id), "{id}");
    }
    for (id, params) in [
        ("selection.set", json!({"seq": 0})),
        (
            "selection.set",
            json!({"seq": 1, "lanes": "0, 4", "start": 0, "end": 15360, "events": "7,9"}),
        ),
        ("sequence.show", json!({"seq": 0})),
        ("media.users", json!({"media": 3})),
        ("plugins.rescan", json!({"scope": "new"})),
        ("plugins.rescan", json!({"scope": "all"})),
    ] {
        assert_eq!(
            gate("command.run", run(id, params.clone())),
            Ok(()),
            "{id} {params}"
        );
    }
    let many = (1..=257)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    for (id, params, name) in [
        ("selection.set", json!({}), "seq"),
        ("selection.set", json!({"seq": -1}), "seq"),
        ("selection.set", json!({"seq": 1, "lanes": ""}), "lanes"),
        ("selection.set", json!({"seq": 1, "lanes": "1,1"}), "lanes"),
        ("selection.set", json!({"seq": 1, "lanes": "x"}), "lanes"),
        ("selection.set", json!({"seq": 1, "events": many}), "events"),
        ("selection.set", json!({"seq": 1, "events": "-3"}), "events"),
        ("selection.set", json!({"seq": 1, "start": 5}), "start"),
        (
            "selection.set",
            json!({"seq": 1, "start": 5, "end": 5}),
            "end",
        ),
        ("sequence.show", json!({}), "seq"),
        ("sequence.show", json!({"seq": "1"}), "seq"),
        ("media.users", json!({"media": -1}), "media"),
        ("plugins.rescan", json!({}), "scope"),
        ("plugins.rescan", json!({"scope": "everything"}), "scope"),
    ] {
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::InvalidParams,
        );
        assert!(m.contains(name), "{id} {params}: {m}");
    }
}

/// MIDI regions Task 17: `region.mute` and `region.create` are changes
/// Co-Producer previews, each naming its targets; `region.trim` takes
/// ticks or frames, neither required by the registry (the translator
/// checks the pair for the region's kind).
#[test]
fn region_mute_and_create_name_their_targets() {
    for id in ["region.mute", "region.create"] {
        let c = registry::find(id).unwrap();
        assert_eq!(c.class, Class::Change, "{id}");
        assert!(PREVIEWABLE.contains(&id), "{id}");
        assert!(co_producer::TRANSLATED.contains(&id), "{id}");
    }
    let m = assert_code(
        "command.run",
        run("region.mute", json!({"event": 4, "mute": true})),
        ErrorCode::NotAllowed,
    );
    assert!(m.contains("preview it with co_producer.preview"), "{m}");
    assert_eq!(
        preview(json!([{"id": "region.mute", "params": {"event": 4, "mute": true}}])),
        Ok(())
    );
    assert_eq!(
        preview(json!([{"id": "region.create",
            "params": {"seq": 1, "lane": 2, "bar": 3, "bars": 2, "name": "Verse"}}])),
        Ok(())
    );
    assert_eq!(
        preview(json!([{"id": "region.trim",
            "params": {"event": 4, "tick": 0, "length_ticks": 15360}}])),
        Ok(())
    );
    // The registry requires every target, before the gate's rows.
    for (id, params, want) in [
        ("region.mute", json!({"mute": true}), "missing `event`"),
        (
            "region.create",
            json!({"seq": 1, "bar": 3}),
            "missing `lane`",
        ),
        (
            "region.create",
            json!({"seq": 1, "lane": 2}),
            "missing `bar`",
        ),
    ] {
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id} {params}");
        assert!(e.message.contains(want), "{id} {params}: {}", e.message);
    }
    // The registry's own bounds.
    for params in [
        json!({"seq": 1, "lane": 2, "bar": 0}),
        json!({"seq": 1, "lane": 2, "bar": 3, "bars": 0}),
        json!({"seq": 1, "lane": 2, "bar": 3, "bars": 65}),
    ] {
        let e = preview(json!([{"id": "region.create", "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
    }
}

/// MIDI regions Task 18: `region.loop` is a change Co-Producer previews,
/// naming its region, with the menu's choices.
#[test]
fn region_loop_names_its_target() {
    let c = registry::find("region.loop").unwrap();
    assert_eq!(c.class, Class::Change);
    assert!(!c.menu_item, "key-only");
    assert!(PREVIEWABLE.contains(&"region.loop"));
    assert!(co_producer::TRANSLATED.contains(&"region.loop"));
    assert_eq!(registry::REGION_LOOPS.len(), 17, "off, 2 to 16, until_next");
    let m = assert_code(
        "command.run",
        run("region.loop", json!({"event": 4, "loop": "4"})),
        ErrorCode::NotAllowed,
    );
    assert!(m.contains("preview it with co_producer.preview"), "{m}");
    for choice in ["off", "2", "16", "until_next"] {
        assert_eq!(
            preview(json!([{"id": "region.loop", "params": {"event": 4, "loop": choice}}])),
            Ok(()),
            "{choice}"
        );
    }
    for (params, want) in [
        (json!({"loop": "4"}), "missing `event`"),
        (json!({"event": 4}), "missing `loop`"),
    ] {
        let e = preview(json!([{"id": "region.loop", "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
        assert!(e.message.contains(want), "{params}: {}", e.message);
    }
    for choice in ["1", "17", "0", "fill", "until next"] {
        let e = preview(json!([{"id": "region.loop", "params": {"event": 4, "loop": choice}}]))
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{choice}");
    }
}

/// MIDI regions Task 19: `region.join` is a change Co-Producer previews,
/// naming its regions; Edit > Join acts on the selection, so Co-Producer
/// never previews it.
#[test]
fn region_join_names_its_targets() {
    let c = registry::find("region.join").unwrap();
    assert_eq!(c.class, Class::Change);
    assert!(!c.menu_item, "key-only");
    assert!(PREVIEWABLE.contains(&"region.join"));
    assert!(co_producer::TRANSLATED.contains(&"region.join"));
    let edit = registry::find("edit.join").unwrap();
    assert_eq!(
        (edit.class, edit.title, edit.shortcut),
        (Class::Change, "Join", None)
    );
    assert!(edit.menu_item);
    assert!(!PREVIEWABLE.contains(&"edit.join"));
    assert!(co_producer::excluded_reason("edit.join").is_some());
    let m = assert_code(
        "command.run",
        run("region.join", json!({"events": "4,5"})),
        ErrorCode::NotAllowed,
    );
    assert!(m.contains("preview it with co_producer.preview"), "{m}");
    assert_eq!(
        preview(json!([{"id": "region.join", "params": {"events": "4,5"}}])),
        Ok(())
    );
    let e = preview(json!([{"id": "region.join", "params": {}}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(e.message.contains("`events`"), "{}", e.message);
}

/// Help slice Task 5: `manual.search` only reads the embedded manual, so
/// the gate admits it whether or not a request is open (`admit` holds no
/// request state), and a hostile call is still `invalid_params`.
#[test]
fn the_gate_admits_manual_search() {
    for params in [
        json!({"query": "split"}),
        json!({"query": "", "limit": 1}),
        json!({"query": "mixer window", "limit": 50}),
    ] {
        assert_eq!(gate("manual.search", params.clone()), Ok(()), "{params}");
        let c = validate(&req("manual.search", params)).unwrap();
        assert!(!c.is_co_producer() && !c.is_local());
        // With a request open (begin was validated first): the same.
        let _ = validate(&req("co_producer.begin", json!({"name": "x"}))).unwrap();
        assert_eq!(admit(&c), Ok(()));
    }
    assert_eq!(
        refused("manual.search", json!({"query": "x", "extra": 1})).code,
        ErrorCode::InvalidParams
    );
}

/// Plugin-suite Task 7: `builtin:<id>` is a plug-in reference (a
/// built-in effect; the app refuses one as an instrument); `builtin:`
/// alone is not, and the effect message lists the shape.
#[test]
fn plugin_ref_accepts_builtin_references() {
    use core_control::registry::plugin_ref;
    for instrument in [false, true] {
        assert_eq!(plugin_ref("builtin:reverb", instrument), Ok(()));
        assert!(plugin_ref("builtin:", instrument).is_err());
    }
    let why = plugin_ref("builtin:", false).unwrap_err();
    assert!(why.contains("builtin:<id>"), "{why}");
    let why = plugin_ref("reverb", false).unwrap_err();
    assert!(why.contains("builtin:<id>"), "{why}");
    // Through the gate: a planned insert of a built-in validates.
    let mixer = |plugin: &str| json!([{"id": "mixer.add_insert", "params": {"strip": 2, "plugin": plugin}}]);
    assert_eq!(preview(mixer("builtin:compressor")), Ok(()));
    all_invalid(
        "mixer.add_insert",
        &[json!({"strip": 2, "plugin": "builtin:"})],
    );
    // The help of every command that takes an effect names the shape.
    for (id, param) in [
        ("mixer.add_insert", "plugin"),
        ("mixer.set_eq", "plugin"),
        ("mixer.replace_insert", "plugin"),
    ] {
        let c = registry::find(id).unwrap();
        let p = c.params.iter().find(|p| p.name == param).unwrap();
        assert!(p.help.contains("builtin:<id>"), "{id}: {}", p.help);
    }
    // Plugin-suite Task 9: the default EQ names Channel EQ's reference.
    let c = registry::find("plugins.default_eq").unwrap();
    assert!(
        c.params[0]
            .help
            .starts_with("builtin:channel-eq (the default), multi-q, "),
        "{}",
        c.params[0].help
    );
}

/// Looper plan Task 10: pressing records or plays and clearing deletes, so
/// both need the composer's yes; and Co-Producer names the looper and the
/// loop, not whichever was pressed last.
#[test]
fn co_producer_asks_before_recording_or_clearing() {
    for (id, params) in [
        ("looper.loop_1", json!({"slot": 3})),
        ("looper.loop_2", json!({"slot": 3})),
        ("looper.stop", json!({"slot": 3})),
        ("looper.clear", json!({"slot": 3, "loop": 1})),
        ("looper.clear_all", json!({"slot": 3})),
        ("looper.undo_layer", json!({"slot": 3, "loop": 1})),
        ("looper.redo_layer", json!({"slot": 3, "loop": 1})),
        ("looper.reverse", json!({"slot": 3, "loop": 2})),
        ("looper.half", json!({"slot": 3, "loop": 2})),
        (
            "looper.set_length",
            json!({"slot": 3, "loop": 1, "unit": "bars", "count": 4}),
        ),
        (
            "looper.set_level",
            json!({"slot": 3, "loop": 1, "db": "-3.5"}),
        ),
        (
            "looper.set_option",
            json!({"slot": 3, "option": "with_song", "value": "off"}),
        ),
        (
            "looper.set_output",
            json!({"slot": 3, "loop": 1, "to": "bus", "bus": 5}),
        ),
    ] {
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert!(m.contains("preview it"), "{id}: {m}");
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id}"
        );
        for name in ["slot", "loop"] {
            let mut p = params.clone();
            if p.as_object_mut().unwrap().remove(name).is_some() {
                let e = preview(json!([{"id": id, "params": p}])).unwrap_err();
                assert_eq!(e.code, ErrorCode::InvalidParams, "{id}: {}", e.message);
                assert!(e.message.contains(name), "{id}: {}", e.message);
            }
        }
    }
    // Sending to a track adds one: no yes is needed.
    let to_track = json!({"slot": 3, "loop": 1, "split": true});
    assert_eq!(
        gate("command.run", run("looper.to_track", to_track.clone())),
        Ok(())
    );
    // It may be previewed, to say how many copies come and where.
    let plan = |p: &Value| preview(json!([{"id": "looper.to_track", "params": p}]));
    assert_eq!(plan(&to_track), Ok(()));
    let e = plan(&json!({"slot": 3})).unwrap_err();
    assert!(e.message.contains("loop"), "{}", e.message);
}

const BOUNCES: [&str; 2] = ["track.bounce_in_place", "region.bounce_in_place"];

/// Never what the composer has selected.
#[test]
fn bounce_in_place_needs_its_targets() {
    let [track, region] = BOUNCES;
    for (id, params) in [
        (track, json!({"seq": 1, "lane": 2})),
        (track, json!({"seq": 1, "lanes": "2,3"})),
        (track, json!({"seq": 1, "lane": 2, "without_missing": true})),
        (region, json!({"seq": 1, "events": "5, 6"})),
    ] {
        let plan = json!([{"id": id, "params": params}]);
        assert_eq!(preview(plan), Ok(()), "{id} {params}");
    }
    for (id, params, names) in [
        (track, json!({}), "`lanes`"),
        (track, json!({"seq": 1}), "`lanes`"),
        (track, json!({"lane": 2}), "`seq`"),
        (track, json!({"lanes": "2"}), "`seq`"),
        (
            track,
            json!({"seq": 1, "lane": 2, "lanes": "3"}),
            "not both",
        ),
        (track, json!({"seq": 1, "lanes": "2,2"}), "twice"),
        (track, json!({"seq": 1, "lanes": ""}), "`lanes`"),
        (region, json!({}), "`events`"),
        (region, json!({"seq": 1}), "`events`"),
        (region, json!({"events": "5"}), "`seq`"),
        (region, json!({"seq": 1, "events": "x"}), "`events`"),
    ] {
        let e = preview(json!([{"id": id, "params": params}])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id} {params}");
        assert!(e.message.contains(names), "{id} {params}: {}", e.message);
    }
}

/// Its track comes long after the plan has run, so nothing may follow it, in
/// the preview or in the apply.
#[test]
fn a_bounce_is_last_in_its_plan() {
    let track = json!({"id": BOUNCES[0], "params": {"seq": 1, "lane": 2}});
    let region = json!({"id": BOUNCES[1], "params": {"seq": 1, "events": "5"}});
    let delete = |lane: u64| json!({"id": "track.delete", "params": {"seq": 1, "lane": lane}});
    let apply = |plan: &Value| {
        let token = "c".repeat(32);
        gate(
            "co_producer.apply",
            json!({"token": token, "commands": plan}),
        )
    };
    for plan in [
        json!([delete(3), track]),
        json!([delete(3), delete(4), region]),
    ] {
        assert_eq!(preview(plan.clone()), Ok(()), "{plan}");
        assert_eq!(apply(&plan), Ok(()), "{plan}");
    }
    let last = "Put the bounce last. Delete or change the track in a new request, once the new \
                track is there.";
    let one = "One bounce at a time: name several tracks in its `lanes`, or several regions in \
               its `events`.";
    for (plan, why) in [
        (json!([track, delete(2)]), last),
        (json!([track, delete(3)]), last),
        (json!([region, {"id": "file.save"}]), last),
        (json!([track, region]), one),
    ] {
        assert_eq!(preview(plan.clone()).unwrap_err().message, why, "{plan}");
        assert_eq!(apply(&plan).unwrap_err().message, why, "{plan}");
    }
    let (_dir, mid, _) = import_files();
    // Nor may it follow what is still at work when it starts.
    for (before, title) in [
        (
            json!({"id": "region.normalize", "params": {"events": "5", "peak_db": "-1"}}),
            "Normalize",
        ),
        (
            json!({"id": "media.convert", "params": {"media": 5}}),
            "Convert Media to Project Format",
        ),
        (
            json!({"id": "media.relink", "params": {"media": 5, "path": mid}}),
            "Relink Media",
        ),
        (
            json!({"id": "file.project_settings", "params": {"rate": "44100"}}),
            "Project Settings",
        ),
        (
            json!({"id": "file.import_midi", "params": {"path": mid, "seq": 1, "lane": 2, "tick": 0}}),
            "Import MIDI File",
        ),
        (
            json!({"id": "looper.to_track", "params": {"slot": 4, "loop": 1}}),
            "Loop to Track",
        ),
    ] {
        assert_eq!(preview(json!([before])), Ok(()), "{before}");
        let why =
            format!("{title} goes on after its request. Bounce in a new request, once it is done.");
        for plan in [json!([before, track]), json!([before, delete(3), region])] {
            assert_eq!(preview(plan.clone()).unwrap_err().message, why, "{plan}");
            assert_eq!(apply(&plan).unwrap_err().message, why, "{plan}");
        }
    }
    for id in BOUNCES {
        let help = registry::find(id).unwrap().help;
        assert!(help.contains("last in a plan"), "{help}");
        assert!(help.contains("in a request before it"), "{help}");
    }
}

/// It mutes the composer's track, so it runs only with a yes.
#[test]
fn it_asks_as_a_change() {
    for (id, params) in [
        (BOUNCES[0], json!({"seq": 1, "lane": 2})),
        (BOUNCES[1], json!({"seq": 1, "events": "5"})),
    ] {
        let spec = registry::find(id).unwrap();
        assert_eq!(effective_class(spec, &[]), Class::Change, "{id}");
        assert!(co_producer::OWN_BRANCHES.contains(&id), "{id}");
        let m = assert_code("command.run", run(id, params), ErrorCode::NotAllowed);
        assert!(m.contains("preview it"), "{id}: {m}");
    }
}

#[test]
fn looper_values_are_checked() {
    let bad = |id: &str, params: Value| {
        let m = assert_code("command.run", run(id, params), ErrorCode::InvalidParams);
        assert!(!m.is_empty());
    };
    bad("looper.loop_1", json!({"slot": -1}));
    bad("looper.loop_1", json!({"loop": 1}));
    bad("looper.clear_all", json!({"slot": 3, "loop": 1}));
    bad("looper.reverse", json!({"loop": 0}));
    bad("looper.reverse", json!({"loop": 3}));
    bad("looper.set_length", json!({"unit": "bars", "count": 33}));
    bad("looper.set_length", json!({"unit": "bars", "count": -1}));
    bad("looper.set_length", json!({"unit": "hours", "count": 1}));
    bad("looper.set_length", json!({"count": 1}));
    for db in ["12.1", "-144.1", "loud", "NaN", ""] {
        bad("looper.set_level", json!({"db": db}));
    }
    bad("looper.set_level", json!({}));
    for (option, value) in [
        ("take_turns", "fade"),
        ("with_song", "now"),
        ("stop_at", "on"),
        ("speed", "on"),
        ("stop_at", "later"),
    ] {
        bad(
            "looper.set_option",
            json!({"option": option, "value": value}),
        );
    }
    for value in ["now", "loop_end", "fade"] {
        let v = json!({"id": "looper.set_option", "params": {"option": "stop_at", "value": value}});
        assert!(validate(&req("command.run", v)).is_ok(), "{value}");
    }
}

/// Looper plan Tasks 10 and 15: the looper's commands show in any song, and
/// where its loopers are when it has some.
#[test]
fn looper_commands_show_and_the_songs_loopers() {
    let ids = |list: &Value| -> Vec<String> {
        let all = list["commands"].as_array().unwrap().iter();
        all.map(|c| c["id"].as_str().unwrap().to_owned())
            .filter(|id| id.starts_with("looper."))
            .collect()
    };
    let without = co_producer::list_json();
    assert_eq!(ids(&without), looper::IDS);
    assert!(without.get("loopers").is_none());
    let state = json!({"slot": 3, "strip": "Gtr", "loops": []});
    let with = co_producer::list_json_with(std::slice::from_ref(&state), false);
    assert_eq!(ids(&with), looper::IDS);
    assert_eq!(with["loopers"], json!([state]));
    let press = with["commands"].as_array().unwrap().iter();
    let press = press.clone().find(|c| c["id"] == "looper.loop_1").unwrap();
    assert_eq!(press["class"], "change", "it asks");
}

/// Hiding and locking tracks: until the app offers them, Co-Producer is not
/// told of them and cannot ask for them. The switch is `track_flags::OFFERED`.
#[test]
fn hiding_and_locking_wait_for_the_switch() {
    let list = co_producer::list_json();
    let commands = list["commands"].as_array().unwrap();
    for id in track_flags::IDS {
        let listed = commands.iter().any(|c| c["id"] == *id);
        assert_eq!(listed, track_flags::OFFERED, "{id}");
        assert_eq!(
            co_producer::excluded_reason(id),
            Some("acts on the selected tracks: use track.set_flags"),
            "{id}"
        );
        // The developer's list has them all.
        let all = registry::list_json();
        let all = all["commands"].as_array().unwrap();
        assert!(all.iter().any(|c| c["id"] == *id), "{id}");
    }
    let flags = commands.iter().find(|c| c["id"] == "track.set_flags");
    let params = flags.unwrap()["params"].as_array().unwrap();
    let names: Vec<_> = params.iter().map(|p| p["name"].as_str().unwrap()).collect();
    let all = ["seq", "lane", "mute", "solo", "hidden", "locked"];
    let shown = if track_flags::OFFERED { 6 } else { 4 };
    assert_eq!(names, all[..shown]);
    let set = |name: &str| {
        let mut params = json!({"seq": 1, "lane": 2});
        params[name] = json!(true);
        let commands = json!([{"id": "track.set_flags", "params": params}]);
        let c = validate(&req("co_producer.preview", json!({ "commands": commands })))?;
        co_producer::admit_from_socket(&c)
    };
    assert_eq!(set("mute"), Ok(()));
    for name in track_flags::PARAMS {
        let r = set(name);
        if track_flags::OFFERED {
            assert_eq!(r, Ok(()));
        } else {
            let e = r.unwrap_err();
            assert_eq!(e.code, ErrorCode::InvalidParams);
            assert_eq!(
                e.message,
                format!("track.set_flags: `{name}` is not a parameter")
            );
        }
    }
}

/// Step sequencer Task 7: the text of a row's steps, both ways.
#[test]
fn the_steps_text_reads_and_writes() {
    let text = "100 . 80x3 .";
    let steps = pattern::parse_steps(text).unwrap();
    assert_eq!(steps, [(100, 1), (0, 1), (80, 3), (0, 1)]);
    assert_eq!(pattern::steps_text(&steps), text);
    // Spaces are free, and x1 is one hit.
    assert_eq!(
        pattern::parse_steps("  1x1   127x8 ").unwrap(),
        [(1, 1), (127, 8)]
    );
    for (text, entry) in [
        ("100 x", "entry 2 (\"x\")"),
        ("128", "entry 1 (\"128\")"),
        ("0", "entry 1 (\"0\")"),
        ("100x9", "entry 1 (\"100x9\")"),
        ("100x0", "entry 1 (\"100x0\")"),
        (". +5", "entry 2 (\"+5\")"),
        ("100x3x3", "entry 1 (\"100x3x3\")"),
        ("100,100", "entry 1 (\"100,100\")"),
    ] {
        let e = pattern::parse_steps(text).unwrap_err();
        assert!(e.contains(entry), "{text}: {e}");
    }
    let full = vec!["."; 64].join(" ");
    assert_eq!(pattern::parse_steps(&full).unwrap().len(), 64);
    let e = pattern::parse_steps(&format!("{full} 90")).unwrap_err();
    assert!(e.contains("entry 65 (\"90\")") && e.contains("64"), "{e}");
    assert!(pattern::parse_steps(" ").is_err());
    // The command refuses it before it reaches the app.
    let bad = json!({"region": 3, "row": 1, "steps": "100 x"});
    let m = assert_code(
        "co_producer.preview",
        json!({"commands": [{"id": "pattern.set_steps", "params": bad}]}),
        ErrorCode::InvalidParams,
    );
    assert!(m.contains("`steps`: entry 2 (\"x\")"), "{m}");
}

/// Co-Producer asks before every pattern edit, and names the region and
/// the row: a row's ID is unique in its pattern only.
#[test]
fn pattern_edits_name_their_region_and_row() {
    let new = json!({"track": 2, "tick": 0, "length": 61440, "name": "Beat"});
    for (id, params) in [
        ("pattern.create", new),
        (
            "pattern.set_steps",
            json!({"region": 3, "row": 1, "steps": "100 ."}),
        ),
        (
            "pattern.set_row",
            json!({"region": 3, "row": 1, "mute": true}),
        ),
        ("pattern.add_row", json!({"region": 3})),
        ("pattern.remove_row", json!({"region": 3, "row": 1})),
        ("pattern.row_up", json!({"region": 3, "row": 1})),
        ("pattern.row_down", json!({"region": 3, "row": 1})),
        ("pattern.spread", json!({"region": 3, "row": 1, "hits": 5})),
        ("pattern.turn", json!({"region": 3, "row": 1, "by": -1})),
        ("pattern.set_swing", json!({"region": 3, "swing": 58})),
        ("pattern.to_notes", json!({"region": 3})),
        ("pattern.from_notes", json!({"region": 3})),
    ] {
        let m = assert_code(
            "command.run",
            run(id, params.clone()),
            ErrorCode::NotAllowed,
        );
        assert!(m.contains("preview it"), "{id}: {m}");
        assert_eq!(
            preview(json!([{"id": id, "params": params}])),
            Ok(()),
            "{id}"
        );
        for name in ["region", "row", "track", "tick", "length"] {
            let mut p = params.clone();
            if p.as_object_mut().unwrap().remove(name).is_some() {
                let e = preview(json!([{"id": id, "params": p}])).unwrap_err();
                assert_eq!(e.code, ErrorCode::InvalidParams, "{id}: {}", e.message);
                assert!(e.message.contains(&format!("`{name}`")), "{}", e.message);
            }
        }
    }
    // The read runs without a preview, its target named too.
    let get = |params| gate("command.run", run("pattern.get", params));
    assert_eq!(get(json!({"region": 3})), Ok(()));
    let m = assert_code(
        "command.run",
        run("pattern.get", json!({})),
        ErrorCode::InvalidParams,
    );
    assert!(m.contains("`region`"), "{m}");
}

#[test]
fn pattern_values_are_checked() {
    let bad = |id: &str, more: Value| {
        let mut params = json!({"region": 3, "row": 1});
        for (k, v) in more.as_object().unwrap() {
            params[k] = v.clone();
        }
        let m = assert_code("command.run", run(id, params), ErrorCode::InvalidParams);
        assert!(!m.is_empty());
    };
    bad("pattern.set_row", json!({}));
    for more in [
        json!({"note": 128}),
        json!({"steps": 0}),
        json!({"steps": 65}),
        json!({"size": "1/64"}),
        json!({"hit_length": 0}),
        json!({"hit_length": 101}),
        json!({"mute": "yes"}),
    ] {
        bad("pattern.set_row", more);
    }
    bad("pattern.spread", json!({}));
    bad("pattern.spread", json!({"hits": 65}));
    bad("pattern.turn", json!({}));
    bad("pattern.turn", json!({"by": 65}));
    for swing in [49, 76] {
        let m = assert_code(
            "command.run",
            run("pattern.set_swing", json!({"region": 3, "swing": swing})),
            ErrorCode::InvalidParams,
        );
        assert!(m.contains("swing"), "{m}");
    }
}

/// With patterns not offered, their commands show only where the song has
/// one.
#[test]
fn pattern_commands_show_only_beside_a_pattern() {
    let ids = |list: &Value| -> Vec<String> {
        let all = list["commands"].as_array().unwrap().iter();
        all.map(|c| c["id"].as_str().unwrap().to_owned())
            .filter(|id| id.starts_with("pattern."))
            .collect()
    };
    let without = co_producer::list_json();
    assert_eq!(ids(&without).is_empty(), !pattern::OFFERED);
    let looper = json!({"slot": 3, "strip": "Gtr", "loops": []});
    let beside = co_producer::list_json_with(&[looper], false);
    assert_eq!(ids(&beside).is_empty(), !pattern::OFFERED);
    let with = co_producer::list_json_with(&[], true);
    // Not the ones on the Step Editor's selection, which it cannot see.
    let all = pattern::IDS.iter().copied();
    let offered: Vec<&str> = all
        .filter(|id| !pattern::SELECTED_IDS.contains(id))
        .collect();
    assert_eq!(ids(&with), offered);
    let opens = |list: &Value| {
        let mut all = list["commands"].as_array().unwrap().iter();
        all.any(|c| c["id"] == "editors.step_editor")
    };
    assert_eq!((opens(&without), opens(&with)), (pattern::OFFERED, true));
    assert!(with.get("loopers").is_none());
    let listed = with["commands"].as_array().unwrap().iter();
    let listed: Vec<&str> = listed.filter_map(|c| c["id"].as_str()).collect();
    assert!(listed.contains(&"looper.stop"));
    let registered = COMMANDS.iter().map(|c| c.id);
    let registered: Vec<&str> = registered.filter(|id| id.starts_with("pattern.")).collect();
    assert_eq!(registered, pattern::IDS);
    assert_eq!(pattern::is_hidden("pattern.get", false), !pattern::OFFERED);
    assert!(!pattern::is_hidden("pattern.get", true));
    assert!(!pattern::is_hidden("midi.write_notes", false));
}

#[test]
fn every_preset_command_has_its_class() {
    for (id, title, class) in [
        ("mixer.load_preset", "Load Preset", Class::Change),
        ("mixer.save_preset", "Save Preset", Class::Add),
        ("mixer.rename_preset", "Rename Preset", Class::Change),
        ("mixer.delete_preset", "Delete Preset", Class::Remove),
        (
            "plugins.show_presets_folder",
            "Show Presets Folder",
            Class::Read,
        ),
    ] {
        let c = registry::find(id).unwrap_or_else(|| panic!("{id} is not registered"));
        assert_eq!((c.title, c.class), (title, class), "{id}");
        assert_eq!(effective_class(c, &[]), class, "{id}");
        assert!(!c.menu_item && c.shortcut.is_none(), "{id} is key-only");
        assert_eq!(c.document, id.starts_with("mixer."), "{id}");
        let changes = matches!(class, Class::Change | Class::Remove);
        assert_eq!(PREVIEWABLE.contains(&id), changes, "{id}");
    }
    assert!(co_producer::excluded_reason("plugins.show_presets_folder").is_some());
    // What Undo does not take back is said where Co-Producer reads it.
    let save = registry::find("mixer.save_preset").unwrap();
    assert!(save.help.contains("stays"), "{}", save.help);
    let list = co_producer::list_json();
    let listed = list["commands"].as_array().unwrap();
    let listed = listed.iter().find(|c| c["id"] == "mixer.save_preset");
    assert_eq!(listed.unwrap()["help"], save.help);
}

#[test]
fn co_producer_never_replaces_a_preset() {
    let save = |replace| json!({"slot": 4, "name": "Bass", "replace": replace});
    assert_eq!(
        gate("command.run", run("mixer.save_preset", save(false))),
        Ok(())
    );
    let m = assert_code(
        "command.run",
        run("mixer.save_preset", save(true)),
        ErrorCode::NotAllowed,
    );
    assert_eq!(m, "Co-Producer never replaces a file.");
    // Rename, delete and load go through the preview.
    for (id, params) in [
        ("mixer.load_preset", json!({"slot": 4, "preset": "Bass"})),
        (
            "mixer.rename_preset",
            json!({"slot": 4, "preset": "Bass", "name": "Bass 2"}),
        ),
        ("mixer.delete_preset", json!({"slot": 4, "preset": "Bass"})),
    ] {
        let m = assert_code("command.run", run(id, params), ErrorCode::NotAllowed);
        assert!(m.contains("co_producer.preview"), "{m}");
    }
}
