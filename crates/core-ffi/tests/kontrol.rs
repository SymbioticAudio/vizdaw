//! The Kontrol S-Series MK3 in the core (plan 5f-4 Tasks 1, 4, 5; spec
//! §8.4). The fake port transport only: no CoreMIDI client is created.

mod common;

use core_surface::kontrol::sysex;
use std::sync::{Mutex, MutexGuard};
use vizdaw_ffi::surfaces::{
    SurfaceKindRow as Kind, debug_add_ports, debug_advance, debug_reset, debug_sent,
    debug_support_file, kontrol_ports, surface_add, surface_list, surface_remove, surfaces_load,
    surfaces_state,
};

static SERIAL: Mutex<()> = Mutex::new(());

pub fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_fake_input(None);
    vizdaw_ffi::host::reset_host();
    debug_reset();
    let _ = std::fs::remove_file(debug_support_file());
    g
}

const DAW: &str = "KONTROL S88 MK3 DAW";
const MAIN: &str = "KONTROL S88 MK3 Main";
/// The host's hello and the keyboard's answer: protocol version 4.
const V4: [u8; 3] = [0xBF, 0x01, 0x04];

/// A Kontrol on the DAW port, focused on `s`, answered and fed once.
fn kontrol(s: &vizdaw_ffi::Session) -> u32 {
    let id = surface_add(Kind::KontrolMk3, DAW.into(), DAW.into(), None).unwrap();
    s.focus_surfaces().unwrap();
    s.inject_surface(id, V4.to_vec()).unwrap();
    debug_advance(30);
    s.idle().unwrap();
    id
}

fn row(id: u32) -> vizdaw_ffi::surfaces::SurfaceRow {
    surface_list().into_iter().find(|r| r.id == id).unwrap()
}

fn song(s: &vizdaw_ffi::Session) -> u64 {
    s.snapshot()
        .unwrap()
        .sequences
        .iter()
        .find(|r| r.name == "Song")
        .unwrap()
        .id
}

#[test]
fn a_kontrol_is_added_greeted_and_identified() {
    let _g = serial();
    let id = surface_add(Kind::KontrolMk3, DAW.into(), DAW.into(), None).unwrap();
    assert_eq!(debug_sent(DAW), vec![V4.to_vec()], "the hello asks for 4");
    assert!(row(id).connected && !row(id).online);
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    s.inject_surface(id, V4.to_vec()).unwrap();
    assert!(row(id).online);
    debug_advance(30);
    s.idle().unwrap();
    let sent = debug_sent(DAW);
    assert_eq!(
        sent.first(),
        Some(&sysex(0x07, 1, 0, b"Generic")),
        "{sent:?}"
    );
    let saved = std::fs::read_to_string(debug_support_file()).unwrap();
    assert!(saved.contains("\"kontrol_mk3\""), "{saved}");
}

#[test]
fn a_kontrol_takes_position_0_only() {
    let _g = serial();
    for position in [1, 2] {
        let e = surface_add(Kind::KontrolMk3, DAW.into(), DAW.into(), Some(position)).unwrap_err();
        assert!(e.to_string().contains("bank of its own"), "{position}: {e}");
    }
    let k = surface_add(Kind::KontrolMk3, DAW.into(), DAW.into(), Some(0)).unwrap();
    let s49 = "KONTROL S49 MK3 DAW";
    let k2 = surface_add(Kind::KontrolMk3, s49.into(), s49.into(), None).unwrap();
    surface_add(Kind::Mcu, "M In".into(), "M Out".into(), None).unwrap();
    assert_eq!((row(k).position, row(k2).position), (0, 0));
}

#[test]
fn a_wrong_protocol_version_is_named_in_the_problems() {
    let _g = serial();
    let id = surface_add(Kind::KontrolMk3, DAW.into(), DAW.into(), None).unwrap();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    s.inject_surface(id, vec![0xBF, 0x01, 0x02]).unwrap();
    assert!(!row(id).online);
    let problems = surfaces_state().problems;
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with(&format!("surface {id}: ")) && p.contains("version 2")),
        "{problems:?}"
    );
    let before = row(id).ignored;
    let mut cut = sysex(0x48, 0, 0, b"x");
    cut.pop();
    s.inject_surface(id, cut).unwrap();
    s.inject_surface(id, vec![0x90, 0x3C, 0x7F]).unwrap();
    assert_eq!(row(id).ignored, before + 2, "a cut SysEx and a note");
}

#[test]
fn the_daw_port_is_the_surfaces_and_the_main_port_the_lanes() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    assert!(
        s.inject_midi(DAW.into(), vec![0x90, 0x3C, 0x64]).unwrap(),
        "the surface takes its port's traffic"
    );
    assert!(
        s.inject_midi(DAW.into(), vec![0xBF, 0x50, 0x01]).unwrap(),
        "knobs too"
    );
    // The session holds the engine (pre-flight M3): the keys reach it, and
    // the surface hears none of them. Without the engine this assertion
    // could not fail.
    s.play(song(&s)).unwrap();
    let before = row(id).ignored;
    assert!(
        s.inject_midi(MAIN.into(), vec![0x90, 0x3C, 0x64]).unwrap(),
        "the keys port is a keyboard like any other: the engine takes it"
    );
    assert!(s.inject_midi(MAIN.into(), vec![0x80, 0x3C, 0x00]).unwrap());
    assert_eq!(row(id).ignored, before, "the surface heard nothing of them");
    s.stop().unwrap();
}

#[test]
fn kontrol_ports_lists_only_daw_ports() {
    let _g = serial();
    debug_add_ports(vec![
        DAW.into(),
        MAIN.into(),
        "KONTROL S88 MK3 MIDI 2.0".into(),
        "Native Instruments - KONTROL S61 MK3 - DAW".into(),
        "IAC Bus 1".into(),
    ]);
    let p = kontrol_ports();
    assert_eq!(
        p.sources,
        vec![
            DAW.to_string(),
            "Native Instruments - KONTROL S61 MK3 - DAW".to_string()
        ]
    );
    assert_eq!(p.destinations, p.sources);
    assert!(
        vizdaw_ffi::surfaces::surface_ports()
            .sources
            .contains(&MAIN.to_string())
    );
}

#[test]
fn removing_a_kontrol_and_quitting_say_goodbye() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    let _ = debug_sent(DAW);
    surface_remove(id).unwrap();
    assert_eq!(debug_sent(DAW).last(), Some(&vec![0xBF, 0x02, 0x00]));
    let id = kontrol(&s);
    let _ = debug_sent(DAW);
    vizdaw_ffi::shutdown().unwrap();
    assert_eq!(
        debug_sent(DAW).last(),
        Some(&vec![0xBF, 0x02, 0x00]),
        "quitting lets it go"
    );
    assert!(!row(id).online);
    // Pre-flight M2: the registry has quit; no hello pulls it back.
    debug_advance(2_100);
    let _ = s.idle();
    assert!(
        debug_sent(DAW).is_empty(),
        "nothing is sent after the goodbye"
    );
}

/// Controller ruling K-0, pre-flight C1: an entry of a kind this build does
/// not know is kept verbatim, not driven, and keeps its ID and ports; the
/// rest of the file loads, and nothing is set aside.
#[test]
fn a_surfaces_file_with_an_unknown_kind_keeps_the_rest() {
    let _g = serial();
    let f = debug_support_file();
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let future = serde_json::json!({
        "id": 3, "kind": "future_box", "input": "X", "output": "X", "position": 0, "extra": true
    });
    let text = serde_json::json!({
        "version": 1,
        "surfaces": [
            {"id": 0, "kind": "mcu", "input": "M In", "output": "M Out", "position": 0},
            future.clone(),
        ],
        "commands": [],
    });
    std::fs::write(&f, text.to_string()).unwrap();
    for pass in 0..2 {
        surfaces_load().unwrap();
        let list: Vec<_> = surface_list().into_iter().map(|r| (r.id, r.kind)).collect();
        assert_eq!(
            list,
            vec![(0, Kind::Mcu)],
            "pass {pass}: the MCU only is driven"
        );
        assert!(
            !f.with_extension("json.bad").exists(),
            "nothing is set aside"
        );
        let problems = surfaces_state().problems;
        assert!(
            problems.iter().any(|p| p.starts_with("surface 3: ")
                && p.contains("future_box")
                && p.contains("newer VizDAW")),
            "{problems:?}"
        );
    }
    let e = surface_add(Kind::Hui, "X".into(), "H Out".into(), None).unwrap_err();
    assert!(
        e.to_string().contains("surface 3"),
        "its ports stay its own: {e}"
    );
    let hui = surface_add(Kind::Hui, "H In".into(), "H Out".into(), None).unwrap();
    assert_eq!(hui, 1, "the lowest free ID; 3 stays the kept entry's");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
    let ids: Vec<u64> = saved["surfaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, vec![0, 1, 3], "in ID order");
    let kept = saved["surfaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == 3)
        .unwrap();
    assert_eq!(kept, &future, "written back as it was");
    surfaces_load().unwrap();
    assert_eq!(surface_list().len(), 2, "read back: the MCU and the HUI");
    assert!(
        surface_remove(3).is_err(),
        "not listed, so not removable here"
    );
}

fn synth(s: &vizdaw_ffi::Session) -> (u64, usize) {
    let m = s.mixer().unwrap();
    let i = m
        .strips
        .iter()
        .position(|x| x.name == "Built-in Synth")
        .unwrap();
    (m.strips[i].id, i)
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

/// Feedback is due: 30 ms on, one idle.
fn feed(s: &vizdaw_ffi::Session) -> Vec<Vec<u8>> {
    debug_advance(30);
    s.idle().unwrap();
    debug_sent(DAW)
}

#[track_caller]
fn has(sent: &[Vec<u8>], m: &[u8]) {
    assert!(sent.iter().any(|x| x == m), "{m:02x?} not in {sent:02x?}");
}

/// Inserts `plugins` (CLAP test ids and names) on the synth, plays until
/// they run, focuses a Kontrol in Plug-in mode on the synth: (session,
/// kontrol, synth, slot ids in chain order).
fn plugin_mode(
    plugins: &[(&str, &str)],
) -> (std::sync::Arc<vizdaw_ffi::Session>, u32, u64, Vec<u64>) {
    plugin_mode_with_eq(None, plugins)
}

/// `plugin_mode`, with `eq` (a CLAP test id and name) in the synth's EQ
/// slot first (plan 7b Ruling 7). The slot ids are the inserts'.
fn plugin_mode_with_eq(
    eq: Option<(&str, &str)>,
    plugins: &[(&str, &str)],
) -> (std::sync::Arc<vizdaw_ffi::Session>, u32, u64, Vec<u64>) {
    use vizdaw_ffi::{PluginFormatTag, PluginRefRow, SlotStatus};
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let (synth, _) = synth(&s);
    let row = |id: &str, name: &str| PluginRefRow {
        format: PluginFormatTag::Clap,
        id: id.into(),
        name: name.into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    };
    if let Some((id, name)) = eq {
        s.set_eq(synth, Some(row(id, name))).unwrap();
    }
    for (id, name) in plugins {
        s.add_insert(synth, None, row(id, name)).unwrap();
    }
    s.play(song(&s)).unwrap();
    wait_until("the plugins to run", || {
        s.idle().unwrap();
        s.plugin_slots()
            .unwrap()
            .iter()
            .all(|x| x.status == SlotStatus::Live)
    });
    let slots = s
        .mixer()
        .unwrap()
        .strips
        .into_iter()
        .find(|x| x.id == synth)
        .unwrap()
        .inserts
        .into_iter()
        .map(|x| x.id)
        .collect();
    let id = kontrol(&s);
    s.set_surface_selection(vec![synth]).unwrap();
    s.inject_surface(id, vec![0xBF, 0x05, 0x01]).unwrap();
    (s, id, synth, slots)
}

#[test]
fn a_volume_knob_ride_is_one_set_fader_step() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let (synth, k) = synth(&s);
    let id = kontrol(&s);
    let before = s.mixer().unwrap().strips[k].gain_db;
    s.inject_surface(id, vec![0xBF, 0x50 + k as u8, 0x05])
        .unwrap();
    assert_eq!(
        s.automation_state().unwrap().touched,
        vec![vizdaw_ffi::AutomationTargetRow::StripFader { strip: synth }]
    );
    debug_advance(600);
    s.idle().unwrap();
    assert!(
        s.automation_state().unwrap().touched.is_empty(),
        "released half a second after the last turn"
    );
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Set Fader")
    );
    assert!(s.mixer().unwrap().strips[k].gain_db > before);
}

/// Pre-flight I1 (Ruling 4): a knob held when the surface is removed is
/// released once, before the goodbye, which neither forgets nor answers it.
#[test]
fn removing_a_kontrol_while_a_knob_is_held_releases_it_once() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let (synth, k) = synth(&s);
    let id = kontrol(&s);
    s.inject_surface(id, vec![0xBF, 0x50 + k as u8, 0x05])
        .unwrap();
    assert_eq!(
        s.automation_state().unwrap().touched,
        vec![vizdaw_ffi::AutomationTargetRow::StripFader { strip: synth }]
    );
    let _ = debug_sent(DAW);
    surface_remove(id).unwrap();
    assert_eq!(
        debug_sent(DAW).last(),
        Some(&vec![0xBF, 0x02, 0x00]),
        "it is let go of"
    );
    s.idle().unwrap();
    assert!(
        s.automation_state().unwrap().touched.is_empty(),
        "released at the removal, not left held"
    );
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Set Fader")
    );
    debug_advance(600);
    s.idle().unwrap();
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Set Fader"),
        "released once"
    );
}

/// Ruling 4 (owner, 2026-11-03): a keyboard switched out of DAW mode (its
/// goodbye) is asked again 2 s later and, once it answers, gets its name
/// and the full state through the core.
#[test]
fn a_keyboard_switched_out_of_daw_mode_is_pulled_back_with_a_full_refresh() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    let first = s.mixer().unwrap().strips[0].name.clone();
    s.inject_surface(id, vec![0xBF, 0x02, 0x00]).unwrap();
    assert!(!row(id).online);
    let _ = debug_sent(DAW);
    debug_advance(2_000);
    s.idle().unwrap();
    assert!(
        debug_sent(DAW).contains(&V4.to_vec()),
        "VizDAW asks again: it pulls the keyboard back"
    );
    s.inject_surface(id, V4.to_vec()).unwrap();
    assert!(row(id).online);
    let sent = feed(&s);
    assert_eq!(
        sent.first(),
        Some(&sysex(0x07, 1, 0, b"Generic")),
        "{sent:02x?}"
    );
    has(
        &sent,
        &sysex(0x48, 0, 0, &core_surface::kontrol::ascii(&first)),
    );
}

#[test]
fn kontrol_buttons_become_events_for_the_app() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let (synth, k) = synth(&s);
    let id = kontrol(&s);
    let _ = s.take_surface_events().unwrap();
    let bytes = [
        vec![0xBF, 0x10, 0x01, 0xBF, 0x11, 0x01, 0xBF, 0x14, 0x01],
        sysex(0x42, 1, k as u8, &[]),
    ]
    .concat();
    s.inject_surface(id, bytes).unwrap();
    use vizdaw_ffi::surfaces::SurfaceEventRow as E;
    let c = |id: &str| E::Command {
        id: id.into(),
        programmatic: true,
        host_time_ns: None,
    };
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![
            c("transport.play"),
            c("transport.return_to_start"),
            c("transport.play"),
            c("transport.stop"),
            E::Select { strip: synth },
        ]
    );
}

#[test]
fn track_navigation_moves_the_kontrols_own_bank_with_the_selection() {
    use vizdaw_ffi::surfaces::SurfaceEventRow as E;
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    for i in 0..12 {
        s.add_bus(format!("Extra {i}")).unwrap();
    }
    let mcu = surface_add(Kind::Mcu, "M In".into(), "M Out".into(), None).unwrap();
    let id = kontrol(&s);
    let strips = s.mixer().unwrap().strips;
    s.set_surface_selection(vec![strips[7].id]).unwrap();
    let _ = feed(&s);
    let _ = s.take_surface_events().unwrap();
    s.inject_surface(id, vec![0xBF, 0x30, 0x01]).unwrap();
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![E::Select {
            strip: strips[8].id
        }]
    );
    let sent = feed(&s);
    let name = core_surface::kontrol::ascii(&strips[1].name);
    has(&sent, &sysex(0x48, 0, 0, &name));
    s.inject_surface(mcu, vec![0x90, 0x18, 0x7F]).unwrap();
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![E::Select {
            strip: strips[0].id
        }],
        "the MCU group keeps its bank"
    );
}

#[test]
fn the_kontrol_sees_kinds_colours_tempo_and_solo() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    // The demo's bank shows one strip: a bus gives the solo another slot.
    s.add_bus("Extra".into()).unwrap();
    let (_, k) = synth(&s);
    let slot = k as u8;
    let id = kontrol(&s);
    let sent = debug_sent(DAW);
    has(&sent, &sysex(0x40, 2, slot, &[]));
    has(&sent, &sysex(0x4B, 0, slot, b"#3C8CE6"));
    assert!(
        sent.iter()
            .any(|m| m.get(10) == Some(&0x19) && m.len() == 19),
        "the tempo"
    );
    s.inject_surface(id, sysex(0x44, 1, slot, &[])).unwrap();
    let sent = feed(&s);
    has(&sent, &sysex(0x44, 1, slot, &[]));
    let other = if k == 0 { 1u8 } else { 0 };
    has(&sent, &sysex(0x4A, 1, other, &[]));
}

#[test]
fn kontrol_meters_are_counted_not_listed() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    let st = s.surface_state().unwrap();
    let f = st.feedback.iter().find(|f| f.surface == id).unwrap();
    assert!(f.meters_sent >= 1);
    let ni = "f0 00 21 09 00 00 44 43 01 00";
    let vu = "f0 00 21 09 00 00 44 43 01 00 49";
    assert!(
        f.messages.iter().all(|m| !m.starts_with(vu)),
        "{:?}",
        f.messages
    );
    // The log keeps the last 64; a full refresh holds fewer than 64 CCs.
    assert!(
        f.messages.iter().any(|m| m.starts_with(ni)),
        "SysEx is listed"
    );
}

#[test]
fn plugin_mode_pages_through_the_chain_and_a_knob_moves_the_parameter() {
    let _g = serial();
    let (s, id, _, slots) = plugin_mode(&[
        ("vizdaw.test.gain", "Test Gain"),
        ("vizdaw.test.bank", "Test Bank"),
    ]);
    // Pre-flight M15: the mode switch made the unit due at once; no time
    // passed since the Mixer-mode feedback.
    let sent = debug_sent(DAW);
    has(&sent, &sysex(0x71, 0, 0, b"Test Gain\0Test Bank\0\0"));
    has(&sent, &sysex(0x72, 0, 0, b"Gain"));
    has(&sent, &sysex(0x74, 1, 0, &[]));
    s.inject_surface(id, sysex(0x70, 0, 1, &[])).unwrap();
    let sent = feed(&s);
    has(&sent, &sysex(0x70, 0, 1, &[]));
    has(&sent, &sysex(0x74, 3, 0, &[]));
    has(&sent, &sysex(0x72, 0, 0, b"Bank"));
    s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    let sent = feed(&s);
    has(&sent, &sysex(0x74, 3, 1, &[]));
    has(&sent, &sysex(0x75, 0, 0, b"Page 2"));
    let bank = slots[1];
    let value = |s: &vizdaw_ffi::Session| {
        s.params(bank)
            .unwrap()
            .into_iter()
            .find(|p| p.id == 108)
            .unwrap()
            .value
    };
    let before = value(&s);
    s.inject_surface(id, vec![0xBF, 0x70, 0x10]).unwrap();
    s.stop().unwrap();
    assert!(
        value(&s) > before,
        "knob 1 of page 2 moved the ninth parameter"
    );
}

/// Plan 7b B2 review M1: the EQ shows on the plug-in page, first in the
/// chain, before the inserts.
#[test]
fn the_plugin_page_shows_the_eq_first() {
    let _g = serial();
    let (s, _, _, _) = plugin_mode_with_eq(
        Some(("vizdaw.test.gain", "Test Gain")),
        &[("vizdaw.test.bank", "Test Bank")],
    );
    let sent = debug_sent(DAW);
    has(&sent, &sysex(0x71, 0, 0, b"Test Gain\0Test Bank\0\0"));
    has(&sent, &sysex(0x72, 0, 0, b"Gain"));
    s.stop().unwrap();
}

#[test]
fn the_plugin_page_starts_over_when_the_selection_changes() {
    let _g = serial();
    let (s, id, synth, _) = plugin_mode(&[("vizdaw.test.bank", "Test Bank")]);
    s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    has(&feed(&s), &sysex(0x74, 3, 1, &[]));
    let bus = s
        .mixer()
        .unwrap()
        .strips
        .iter()
        .find(|x| x.id != synth)
        .unwrap()
        .id;
    s.set_surface_selection(vec![bus]).unwrap();
    has(&feed(&s), &sysex(0x71, 0, 0, b"\0"));
    s.set_surface_selection(vec![synth]).unwrap();
    has(&feed(&s), &sysex(0x74, 3, 0, &[]));
    s.stop().unwrap();
}

#[test]
fn chain_and_page_buttons_with_nothing_to_show_are_counted() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    s.inject_surface(id, vec![0xBF, 0x05, 0x01]).unwrap();
    has(&feed(&s), &sysex(0x71, 0, 0, b"\0"));
    let before = row(id).ignored;
    s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    assert_eq!(
        row(id).ignored,
        before + 1,
        "no selected strip: no page to turn"
    );
}

#[test]
fn preset_buttons_step_the_focused_plugins_presets() {
    use vizdaw_ffi::plugins::{debug_current_preset, debug_set_presets};
    let _g = serial();
    let (s, id, _, slots) = plugin_mode(&[("vizdaw.test.gain", "Test Gain")]);
    let slot = slots[0];
    debug_set_presets(
        slot,
        vec!["Init".into(), "Warm".into(), "Bright".into()],
        None,
    );
    s.inject_surface(id, vec![0xBF, 0x36, 0x01]).unwrap();
    assert_eq!(
        debug_current_preset(slot),
        Some(0),
        "from none, Next loads the first"
    );
    has(&feed(&s), &sysex(0x76, 0, 0, b"Init"));
    let before = row(id).ignored;
    s.inject_surface(id, [0xBF, 0x36, 0x01].repeat(3)).unwrap();
    assert_eq!(debug_current_preset(slot), Some(2), "no wrap past the last");
    assert_eq!(
        row(id).ignored,
        before,
        "Next at the last preset is a no-op, not a fault"
    );
    s.inject_surface(id, vec![0xBF, 0x36, 0x7F]).unwrap();
    assert_eq!(debug_current_preset(slot), Some(1));
    let sent = feed(&s);
    has(&sent, &sysex(0x76, 0, 0, b"Warm"));
    has(&sent, &[0xBF, 0x36, 0x03]);
    debug_set_presets(slot, vec!["A".into(), "B".into()], None);
    s.inject_surface(id, vec![0xBF, 0x36, 0x7F]).unwrap();
    assert_eq!(
        debug_current_preset(slot),
        Some(1),
        "from none, Previous loads the last"
    );
    s.stop().unwrap();
}

/// The user's own presets are in the app only (own presets Task 5).
#[test]
fn a_controllers_preset_buttons_still_step_the_factory_ones() {
    use vizdaw_ffi::plugins::{debug_current_preset, debug_set_presets};
    use vizdaw_ffi::{CurrentPreset, PresetFrom};
    let _g = serial();
    let (s, id, _, slots) = plugin_mode(&[("vizdaw.test.gain", "Test Gain")]);
    let slot = slots[0];
    // The support folder of a test is a temporary one.
    let trash = tempfile::tempdir().unwrap();
    s.debug_set_trash_dir(Some(trash.path().to_string_lossy().into_owned()));
    let done = s.preset_save(slot, "Alone".into(), None).unwrap().run();
    s.preset_finish(done).unwrap();
    let shown = || s.plugin_presets(slot).unwrap().current;
    let alone = CurrentPreset {
        from: PresetFrom::Yours,
        name: "Alone".into(),
    };
    assert_eq!(shown(), Some(alone));
    debug_set_presets(slot, vec!["Init".into(), "Warm".into()], None);
    s.inject_surface(id, vec![0xBF, 0x36, 0x01]).unwrap();
    assert_eq!(debug_current_preset(slot), Some(0));
    has(&feed(&s), &sysex(0x76, 0, 0, b"Init"));
    s.inject_surface(id, [0xBF, 0x36, 0x01].repeat(3)).unwrap();
    assert_eq!(debug_current_preset(slot), Some(1), "no step to Alone");
    s.stop().unwrap();
}

#[test]
fn a_preset_load_refreshes_the_parameters_and_is_no_undo_step() {
    use vizdaw_ffi::plugins::debug_set_presets;
    let _g = serial();
    let (s, id, _, slots) = plugin_mode(&[("vizdaw.test.gain", "Test Gain")]);
    let _ = s.idle().unwrap();
    let undo = s.snapshot().unwrap().undo_label;
    debug_set_presets(slots[0], vec!["Init".into()], None);
    s.inject_surface(id, vec![0xBF, 0x36, 0x01]).unwrap();
    let news = s.idle().unwrap();
    assert!(news.params_changed.contains(&slots[0]), "{news:?}");
    let snap = s.snapshot().unwrap();
    assert_eq!(snap.undo_label, undo, "not an undo step");
    assert!(
        news.snapshot.is_some(),
        "the title hears Edited (doc_changed)"
    );
    s.stop().unwrap();
}

/// Plan b018 Rulings 6 and 7 (pre-flight F1): VizDAW's own preset load
/// from the keyboard is no undo step, but the plug-in's new state is
/// folded into the song at once, as a save does, so nothing stale is
/// written back over it: the slot's overlay is emptied (no parameter is
/// automated here) and the song is edited.
#[test]
fn a_surface_preset_load_is_no_undo_step_and_keeps_the_new_values() {
    use vizdaw_ffi::ParamValue;
    use vizdaw_ffi::plugins::debug_set_presets;
    let _g = serial();
    let (s, id, _, slots) = plugin_mode(&[("vizdaw.test.gain", "Test Gain")]);
    let slot = slots[0];
    // An overlay value from before the preset.
    s.commit_params(slot, vec![ParamValue { id: 0, value: 0.5 }])
        .unwrap();
    wait_until("the plug-in to hold 0.5", || {
        s.idle().unwrap();
        (s.debug_plugin_param(slot, 0).unwrap() - 0.5).abs() < 1e-6
    });
    let overlay = |s: &vizdaw_ffi::Session| {
        let doc = core_model::file::from_json(&s.debug_document_json()).unwrap();
        doc.plugin_slot(core_model::ids::PluginInstanceId(slot))
            .unwrap()
            .params
            .clone()
    };
    assert!(!overlay(&s).is_empty(), "the overlay holds Gain");
    let undo = s.snapshot().unwrap().undo_label;
    debug_set_presets(slot, vec!["Init".into(), "Warm".into()], None);
    s.inject_surface(id, vec![0xBF, 0x36, 0x01]).unwrap();
    let news = s.idle().unwrap();
    assert_eq!(s.snapshot().unwrap().undo_label, undo, "not an undo step");
    assert!(news.snapshot.is_some(), "the title hears Edited");
    assert!(s.has_unsaved_changes().unwrap());
    assert!(
        overlay(&s).is_empty(),
        "the new state is folded in: {:?}",
        overlay(&s)
    );
    s.stop().unwrap();
}

#[test]
fn a_plugin_without_presets_ignores_the_preset_buttons() {
    let _g = serial();
    let (s, id, _, _) = plugin_mode(&[("vizdaw.test.gain", "Test Gain")]);
    // Pre-flight M15: the mode switch in `plugin_mode` sent the page at once.
    let sent = debug_sent(DAW);
    has(&sent, &[0xBF, 0x36, 0x00]);
    has(&sent, &sysex(0x76, 0, 0, b""));
    let before = row(id).ignored;
    s.inject_surface(id, vec![0xBF, 0x36, 0x01, 0xBF, 0x36, 0x7F])
        .unwrap();
    assert_eq!(row(id).ignored, before, "nothing to step is not a fault");
    s.stop().unwrap();
}

/// Ruling 15 (owner, 2026-11-03): the keyboard's tempo control and Tap
/// change VizDAW's tempo at the playhead; a turn and a tap series are one
/// "Set Tempo" step each, and the screen shows VizDAW's tempo after.
#[test]
fn the_keyboards_tempo_and_tap_change_vizdaws_one_step_per_gesture() {
    use core_surface::kontrol::tempo_bytes;
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    let seq = song(&s);
    let bpm = |s: &vizdaw_ffi::Session| s.sequence_info(seq).unwrap().tempo[0].bpm;
    let start = bpm(&s);
    let label = s.snapshot().unwrap().undo_label;
    let msg = |t: f64| sysex(0x19, 0, 0, &tempo_bytes(t).unwrap());
    // One turn: three messages at the same moment of the surfaces clock.
    for t in [start + 1.0, start + 2.0, 100.0] {
        s.inject_surface(id, msg(t)).unwrap();
    }
    assert!(
        (bpm(&s) - 100.0).abs() < 1e-3,
        "VizDAW plays the keyboard's tempo"
    );
    let snap = s.snapshot().unwrap();
    assert_eq!(snap.undo_label.as_deref(), Some("Set Tempo"));
    assert!(snap.dirty);
    debug_advance(30);
    assert!(
        s.idle().unwrap().snapshot.is_some(),
        "the app hears of the edit"
    );
    has(&debug_sent(DAW), &msg(100.0));
    s.undo().unwrap();
    assert!((bpm(&s) - start).abs() < 1e-3, "one turn is one undo step");
    assert_eq!(s.snapshot().unwrap().undo_label, label);
    // A tap series 400 ms apart is 150 BPM, one more step. The clock's
    // real-time part is stopped so the taps are exactly 400 ms apart
    // (`serial` restarts it).
    vizdaw_ffi::surfaces::debug_freeze_clock(true);
    for _ in 0..3 {
        s.inject_surface(id, vec![0xBF, 0x18, 0x01]).unwrap();
        debug_advance(400);
    }
    assert!((bpm(&s) - 150.0).abs() < 1e-3, "{}", bpm(&s));
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Set Tempo")
    );
    s.undo().unwrap();
    assert!((bpm(&s) - start).abs() < 1e-3, "the taps are one step");
    assert_eq!(row(id).ignored, 0);
    // Ruling 15's clamp (fold check M-3): the 35-bit length can carry about
    // 0.17 BPM or 6e9 BPM.
    debug_advance(600);
    s.inject_surface(id, sysex(0x19, 0, 0, &[0x01, 0, 0, 0, 0]))
        .unwrap();
    assert!((bpm(&s) - 999.0).abs() < 1e-3, "clamped to 999");
    s.inject_surface(id, sysex(0x19, 0, 0, &[0x7F; 5])).unwrap();
    assert!((bpm(&s) - 5.0).abs() < 1e-3, "clamped to 5");
    s.undo().unwrap();
    assert!((bpm(&s) - start).abs() < 1e-3, "one more step");
}

/// Ruling 15: while recording, the keyboard's tempo is refused and counted,
/// the pass keeps its tempo, and Tap is dark.
#[test]
fn the_keyboards_tempo_is_refused_while_recording() {
    use core_surface::kontrol::tempo_bytes;
    use vizdaw_ffi::{EditCommand, LaneEdit, LaneInputRow};
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    // Fold check M-5: retention's default is the platform Trash; this test
    // keeps `trash` alive to its end. If `record` refuses for lack of an
    // input, call `set_fake_input(Some(FakeInput::Signals))` before the
    // session is made, as `record.rs` does.
    let trash = tempfile::tempdir().unwrap();
    s.debug_set_trash_dir(Some(trash.path().join("Trash").display().to_string()));
    let id = kontrol(&s);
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
    wait_until("the pass", || s.record_state().unwrap().recording);
    let tempo = s.sequence_info(seq).unwrap().tempo[0].bpm;
    let before = row(id).ignored;
    s.inject_surface(id, sysex(0x19, 0, 0, &tempo_bytes(100.0).unwrap()))
        .unwrap();
    assert_eq!(row(id).ignored, before + 1, "refused and counted");
    assert_eq!(
        s.sequence_info(seq).unwrap().tempo[0].bpm,
        tempo,
        "the pass keeps its tempo"
    );
    has(&feed(&s), &[0xBF, 0x18, 0x00]);
    s.stop().unwrap();
    drop(trash);
}

/// Ruling 16 (owner, 2026-11-03): Count-in reaches the app as an event,
/// Automation as `automation.suspend`; their lights follow VizDAW's state.
#[test]
fn count_in_and_automation_reach_the_app_and_light_with_its_state() {
    use vizdaw_ffi::surfaces::SurfaceEventRow as E;
    let _g = serial();
    vizdaw_ffi::automation::set_automation_suspended(false);
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    let _ = s.take_surface_events().unwrap();
    s.inject_surface(id, vec![0xBF, 0x13, 0x01, 0xBF, 0x23, 0x01])
        .unwrap();
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![
            E::CountIn,
            E::Command {
                id: "automation.suspend".into(),
                programmatic: true,
                host_time_ns: None
            },
        ]
    );
    let _ = feed(&s);
    s.set_surface_count_in(true).unwrap();
    vizdaw_ffi::automation::set_automation_suspended(true);
    let sent = feed(&s);
    has(&sent, &[0xBF, 0x13, 0x01]);
    has(&sent, &[0xBF, 0x23, 0x01]);
    s.set_surface_count_in(false).unwrap();
    vizdaw_ffi::automation::set_automation_suspended(false);
    let sent = feed(&s);
    has(&sent, &[0xBF, 0x13, 0x00]);
    has(&sent, &[0xBF, 0x23, 0x00]);
    assert_eq!(row(id).ignored, 0);
}

/// Task 4 review m2 (controller ruling): on a fresh document, with no
/// transport position and no cursor sequence, the keyboard shows the tempo
/// of the sequence a play would start, and a turn edits that sequence
/// rather than being refused.
#[test]
fn a_tempo_turn_on_a_fresh_document_edits_the_tempo_it_shows() {
    use core_surface::kontrol::tempo_bytes;
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    let seq = song(&s);
    let bpm = |s: &vizdaw_ffi::Session| s.sequence_info(seq).unwrap().tempo[0].bpm;
    assert!((bpm(&s) - 120.0).abs() < 1e-3);
    let msg = |t: f64| sysex(0x19, 0, 0, &tempo_bytes(t).unwrap());
    has(&debug_sent(DAW), &msg(120.0));
    let before = row(id).ignored;
    s.inject_surface(id, msg(90.0)).unwrap();
    assert_eq!(row(id).ignored, before, "applied, not refused");
    assert!((bpm(&s) - 90.0).abs() < 1e-3, "{}", bpm(&s));
    has(&feed(&s), &msg(90.0));
}

/// Task 4 review m2: a cursor sequence that was deleted is passed over for
/// the sequence a play would start, for the tempo shown and the one edited.
#[test]
fn a_deleted_cursor_sequence_falls_back_for_the_tempo() {
    use core_surface::kontrol::tempo_bytes;
    use vizdaw_ffi::{EditCommand, SequenceEdit};
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    let seq = song(&s);
    s.edit(
        EditCommand::Sequence {
            edit: SequenceEdit::New { name: "B".into() },
        },
        None,
    )
    .unwrap();
    let b = s
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .find(|r| r.name == "B")
        .unwrap()
        .id;
    // Play B and stop: B is the cursor sequence.
    s.play(b).unwrap();
    s.stop().unwrap();
    s.edit(
        EditCommand::Sequence {
            edit: SequenceEdit::Delete {
                seq: b,
                delete_references: true,
            },
        },
        None,
    )
    .unwrap();
    let bpm = |s: &vizdaw_ffi::Session| s.sequence_info(seq).unwrap().tempo[0].bpm;
    let msg = |t: f64| sysex(0x19, 0, 0, &tempo_bytes(t).unwrap());
    s.inject_surface(id, msg(80.0)).unwrap();
    assert!((bpm(&s) - 80.0).abs() < 1e-3, "{}", bpm(&s));
    has(&feed(&s), &msg(80.0));
}

/// Final review I2: a unit's problem lines go when it comes online (the
/// firmware was updated and the keyboard answers 4).
#[test]
fn a_kontrol_that_comes_online_drops_its_problem_lines() {
    let _g = serial();
    let id = surface_add(Kind::KontrolMk3, DAW.into(), DAW.into(), None).unwrap();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    let mine = |p: &String| p.starts_with(&format!("surface {id}: "));
    s.inject_surface(id, vec![0xBF, 0x01, 0x03]).unwrap();
    assert!(surfaces_state().problems.iter().any(mine));
    s.inject_surface(id, V4.to_vec()).unwrap();
    assert!(row(id).online);
    let problems = surfaces_state().problems;
    assert!(!problems.iter().any(mine), "{problems:?}");
}

/// Final review I2: a removed unit's problem lines go with it, so a new
/// unit that reuses its ID does not show them.
#[test]
fn a_removed_kontrols_problem_lines_go_with_it() {
    let _g = serial();
    let id = surface_add(Kind::KontrolMk3, DAW.into(), DAW.into(), None).unwrap();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    s.inject_surface(id, vec![0xBF, 0x01, 0x03]).unwrap();
    surface_remove(id).unwrap();
    let mcu = surface_add(Kind::Mcu, "M In".into(), "M Out".into(), None).unwrap();
    assert_eq!(mcu, id, "the MCU reuses the ID");
    let problems = surfaces_state().problems;
    assert!(
        !problems
            .iter()
            .any(|p| p.starts_with(&format!("surface {id}: "))),
        "{problems:?}"
    );
}

/// Final review T4 m3 (Ruling 6): a page move past either end is a no-op
/// that is not counted; a chain button past the chain is counted.
#[test]
fn plugin_page_ends_are_no_ops_and_a_slot_past_the_chain_is_counted() {
    let _g = serial();
    let (s, id, _, _) = plugin_mode(&[("vizdaw.test.bank", "Test Bank")]);
    has(&debug_sent(DAW), &sysex(0x74, 3, 0, &[]));
    let before = row(id).ignored;
    // Test Bank has three pages.
    for _ in 0..3 {
        s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    }
    has(&feed(&s), &sysex(0x74, 3, 2, &[]));
    assert_eq!(row(id).ignored, before, "page +1 past the end: uncounted");
    for _ in 0..4 {
        s.inject_surface(id, vec![0xBF, 0x31, 0x7F]).unwrap();
    }
    has(&feed(&s), &sysex(0x74, 3, 0, &[]));
    assert_eq!(row(id).ignored, before, "page -1 before 0: uncounted");
    s.inject_surface(id, sysex(0x70, 0, 5, &[])).unwrap();
    assert_eq!(row(id).ignored, before + 1, "a slot past the chain");
    let sent = feed(&s);
    assert!(
        !sent.iter().any(|m| m == &sysex(0x70, 0, 5, &[])),
        "the slot stays: {sent:02x?}"
    );
    s.stop().unwrap();
}

/// Final review T7 m2 (Ruling 15): an edit between two turns splits the
/// gesture; a tempo turn during a Kontrol fader ride is refused and
/// counted.
#[test]
fn an_edit_splits_a_tempo_gesture_and_a_ride_refuses_the_tempo() {
    use core_surface::kontrol::tempo_bytes;
    use vizdaw_ffi::{EditCommand, LaneEdit};
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    let seq = song(&s);
    let bpm = |s: &vizdaw_ffi::Session| s.sequence_info(seq).unwrap().tempo[0].bpm;
    let start = bpm(&s);
    let msg = |t: f64| sysex(0x19, 0, 0, &tempo_bytes(t).unwrap());
    let chords = s
        .lanes(seq)
        .unwrap()
        .into_iter()
        .find(|l| l.name == "Chords")
        .unwrap()
        .id;
    s.inject_surface(id, msg(100.0)).unwrap();
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::SetFlags {
                seq,
                lane: chords,
                mute: Some(true),
                solo: None,
                arm: None,
            },
        },
        None,
    )
    .unwrap();
    s.inject_surface(id, msg(110.0)).unwrap();
    assert!((bpm(&s) - 110.0).abs() < 1e-3);
    s.undo().unwrap();
    assert!(
        (bpm(&s) - 100.0).abs() < 1e-3,
        "the second turn is a step of its own: {}",
        bpm(&s)
    );
    s.undo().unwrap();
    s.undo().unwrap();
    assert!((bpm(&s) - start).abs() < 1e-3, "{}", bpm(&s));
    // A fader ride holds a transaction: the tempo waits for its end.
    debug_advance(600);
    s.inject_surface(id, vec![0xBF, 0x50, 0x01]).unwrap();
    let before = row(id).ignored;
    s.inject_surface(id, msg(90.0)).unwrap();
    assert_eq!(row(id).ignored, before + 1, "refused and counted");
    assert!((bpm(&s) - start).abs() < 1e-3, "unchanged");
}

/// Final review T7 m5: two keyboards turning at once each get their own
/// step; one never amends into the other's.
#[test]
fn two_kontrols_turning_the_tempo_make_steps_of_their_own() {
    use core_surface::kontrol::tempo_bytes;
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let a = kontrol(&s);
    let s49 = "KONTROL S49 MK3 DAW";
    let b = surface_add(Kind::KontrolMk3, s49.into(), s49.into(), None).unwrap();
    s.inject_surface(b, V4.to_vec()).unwrap();
    let seq = song(&s);
    let bpm = |s: &vizdaw_ffi::Session| s.sequence_info(seq).unwrap().tempo[0].bpm;
    let msg = |t: f64| sysex(0x19, 0, 0, &tempo_bytes(t).unwrap());
    s.inject_surface(a, msg(100.0)).unwrap();
    s.inject_surface(b, msg(130.0)).unwrap();
    s.inject_surface(a, msg(101.0)).unwrap();
    assert!((bpm(&s) - 101.0).abs() < 1e-3);
    s.undo().unwrap();
    assert!(
        (bpm(&s) - 130.0).abs() < 1e-3,
        "A's second turn did not amend B's step: {}",
        bpm(&s)
    );
}

/// The refusal of the keyboard's other ports (slice s88 Task 2).
fn main_port_refusal(port: &str) -> String {
    format!(
        "“{port}” is not the keyboard’s “DAW” port: choose its “DAW” port for input and output. \
         Its “Main” port stays a MIDI keyboard for your tracks."
    )
}

/// The line a saved keyboard on its other port gets (slice s88 Task 2).
fn main_port_line(id: u32, port: &str) -> String {
    format!(
        "surface {id}: “{port}” is not the keyboard’s “DAW” port, so its keys reach no track: \
         remove this surface and add it again with its “DAW” port."
    )
}

/// Slice s88 Task 2: the keyboard's Main port carries its keys, so the
/// keyboard type refuses it on either side; other types take any port.
#[test]
fn the_main_port_is_refused_for_the_keyboard() {
    let _g = serial();
    for (input, output) in [(MAIN, DAW), (DAW, MAIN), (MAIN, MAIN)] {
        let e = surface_add(Kind::KontrolMk3, input.into(), output.into(), None).unwrap_err();
        match e {
            vizdaw_ffi::VizError::Model { message } => {
                assert_eq!(message, main_port_refusal(MAIN), "{input} / {output}");
            }
            other => panic!("{input} / {output}: {other:?}"),
        }
    }
    assert!(surface_list().is_empty());
    // Another MK3 unit of the same line is not the S-Series keyboard.
    let other = "KONTROL S4 MK3";
    let k = surface_add(Kind::KontrolMk3, other.into(), other.into(), None).unwrap();
    surface_remove(k).unwrap();
    let mcu = surface_add(Kind::Mcu, MAIN.into(), MAIN.into(), None).unwrap();
    assert_eq!(
        row(mcu).kind,
        Kind::Mcu,
        "only the keyboard type is checked"
    );
}

/// Writes a `surfaces.json` with an MCU on `M In`/`M Out` (ID 0) and a
/// keyboard on its Main port (ID 1), as an earlier build could save it.
fn write_main_port_file() -> std::path::PathBuf {
    let f = debug_support_file();
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let text = serde_json::json!({
        "version": 1,
        "surfaces": [
            {"id": 0, "kind": "mcu", "input": "M In", "output": "M Out", "position": 0},
            {"id": 1, "kind": "kontrol_mk3", "input": MAIN, "output": MAIN, "position": 0},
        ],
        "commands": [],
    });
    std::fs::write(&f, text.to_string()).unwrap();
    f
}

/// Slice s88 Task 2, Review Focus 1 (owner, Ruling 3): the owner's own file
/// loads; the keyboard on its Main port is listed but not driven, with a
/// line, and can be removed.
#[test]
fn a_saved_keyboard_on_its_main_port_loads_disabled_with_a_line() {
    let _g = serial();
    let f = write_main_port_file();
    surfaces_load().unwrap();
    let list = surface_list();
    let kinds: Vec<_> = list.iter().map(|r| (r.id, r.kind)).collect();
    assert_eq!(kinds, vec![(0, Kind::Mcu), (1, Kind::KontrolMk3)]);
    assert!(row(0).driven, "the MCU is driven");
    assert!(!row(1).driven, "the keyboard is not");
    assert!(
        !f.with_extension("json.bad").exists(),
        "nothing is set aside"
    );
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    for _ in 0..3 {
        debug_advance(1_000);
        s.idle().unwrap();
    }
    assert!(debug_sent(MAIN).is_empty(), "no hello, no feedback");
    match s.inject_surface(1, V4.to_vec()) {
        Err(vizdaw_ffi::VizError::Model { message }) => {
            assert_eq!(
                message, "surface 1 is not driven",
                "nothing is routed to it"
            );
        }
        other => panic!("nothing is routed to it: {other:?}"),
    }
    assert!(!row(1).online);
    let line = main_port_line(1, MAIN);
    let problems = surfaces_state().problems;
    assert!(problems.contains(&line), "{problems:?}");
    let saved = std::fs::read_to_string(&f).unwrap();
    assert!(saved.contains(MAIN), "kept as written: {saved}");
    surface_remove(1).unwrap();
    let problems = surfaces_state().problems;
    assert!(!problems.contains(&line), "{problems:?}");
}

/// Slice s88 Task 2, Review Focus 1: a keyboard loaded on its Main port
/// claims nothing, so its keys reach an armed track at once.
#[test]
fn a_disabled_keyboards_port_reaches_an_armed_track() {
    use vizdaw_ffi::{EditCommand, EventKindRow, LaneEdit, LaneInputRow};
    let _g = serial();
    write_main_port_file();
    surfaces_load().unwrap();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let trash = tempfile::tempdir().unwrap();
    s.debug_set_trash_dir(Some(trash.path().join("Trash").display().to_string()));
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
            port: Some(MAIN.into()),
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
    const PITCH: u8 = 99;
    let played = |s: &vizdaw_ffi::Session| {
        s.lane_events(seq, chords)
            .unwrap()
            .events
            .iter()
            .filter(|e| e.kind == EventKindRow::Note && e.pitch == PITCH)
            .count()
    };
    assert_eq!(played(&s), 0);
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
    wait_until("the pass", || s.record_state().unwrap().recording);
    let start = s.transport().unwrap().tick;
    assert!(s.inject_midi(MAIN.into(), vec![0x90, PITCH, 100]).unwrap());
    wait_until("a little later", || {
        s.transport().unwrap().tick > start + 60
    });
    assert!(s.inject_midi(MAIN.into(), vec![0x80, PITCH, 0]).unwrap());
    wait_until("the note off to be heard", || {
        s.idle().unwrap();
        s.transport().unwrap().tick > start + 240
    });
    s.stop().unwrap();
    assert_eq!(played(&s), 1, "the pass holds the note");
    assert_eq!(row(1).ignored, 0, "the keyboard heard nothing");
    drop(trash);
}

/// A pin: the keyboard on its DAW port is still accepted and driven.
#[test]
fn the_daw_port_keyboard_is_still_accepted() {
    let _g = serial();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    let id = kontrol(&s);
    assert!(row(id).driven && row(id).online);
    assert!(surfaces_state().problems.is_empty());
}

/// Slice s88 Task 2 (review Minor 3): a command learned on the Main port
/// runs while the keyboard saved on that port is not driven; its bytes go
/// to the learn and the mapper, never to the keyboard.
#[test]
fn a_command_learned_on_the_main_port_runs_beside_a_keyboard_not_driven() {
    use vizdaw_ffi::surfaces::{SurfaceEventRow as E, command_maps, learn_command};
    let _g = serial();
    write_main_port_file();
    surfaces_load().unwrap();
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    s.focus_surfaces().unwrap();
    learn_command("transport.play_stop".into()).unwrap();
    s.inject_midi(MAIN.into(), vec![0x90, 36, 100]).unwrap();
    debug_advance(301);
    s.idle().unwrap();
    let maps = command_maps();
    assert_eq!(maps.len(), 1, "learned on the Main port");
    assert_eq!(maps[0].source.port, MAIN);
    let _ = s.take_surface_events().unwrap();
    s.inject_midi(MAIN.into(), vec![0x90, 36, 100]).unwrap();
    s.idle().unwrap();
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![E::Command {
            id: "transport.play_stop".into(),
            programmatic: true,
            host_time_ns: None
        }]
    );
    assert_eq!(row(1).ignored, 0, "the keyboard heard nothing");
}

// ---------------------------------------------------------------------
// Slice s88 Task 5: the keyboard's bank follows the mixer VizDAW shows.

/// The demo with 12 more buses: more strips than two banks show.
fn wide_demo() -> std::sync::Arc<vizdaw_ffi::Session> {
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    for i in 0..12 {
        s.add_bus(format!("Extra {i}")).unwrap();
    }
    s
}

/// The mixer's strips in display order (ID, name), the master left out.
fn shown(s: &vizdaw_ffi::Session) -> Vec<(u64, String)> {
    let mut strips = s.mixer().unwrap().strips;
    strips.pop(); // the master is last
    strips.into_iter().map(|x| (x.id, x.name)).collect()
}

/// Slot 0's name message for `name`.
fn slot_0(name: &str) -> Vec<u8> {
    sysex(0x48, 0, 0, &core_surface::kontrol::ascii(name))
}

/// Whether `sent` names any strip in slot 0.
fn names_slot_0(sent: &[Vec<u8>]) -> bool {
    let empty = sysex(0x48, 0, 0, &[]);
    let prefix = &empty[..empty.len() - 1];
    sent.iter().any(|m| m.starts_with(prefix))
}

/// The keyboard leaves DAW mode and is pulled back: what its full refresh
/// sent, which shows where its bank is.
fn pulled_back(s: &vizdaw_ffi::Session, id: u32) -> Vec<Vec<u8>> {
    s.inject_surface(id, vec![0xBF, 0x02, 0x00]).unwrap();
    debug_advance(2_000);
    s.idle().unwrap();
    s.inject_surface(id, V4.to_vec()).unwrap();
    feed(s)
}

#[test]
fn the_keyboards_bank_follows_the_shown_mixer() {
    use vizdaw_ffi::surfaces::SurfaceEventRow as E;
    let _g = serial();
    let s = wide_demo();
    let mcu = surface_add(Kind::Mcu, "M In".into(), "M Out".into(), None).unwrap();
    let _ = kontrol(&s);
    let strips = shown(&s);
    let _ = feed(&s);
    s.set_surface_mixer(Some(strips[4].0)).unwrap();
    let sent = feed(&s);
    has(&sent, &slot_0(&strips[4].1));
    // A full refresh, as the keyboard's own bank buttons give: slot 0's
    // mute is off for both strips, and is sent again.
    has(&sent, &sysex(0x43, 0, 0, &[]));
    let _ = s.take_surface_events().unwrap();
    s.inject_surface(mcu, vec![0x90, 0x18, 0x7F]).unwrap();
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![E::Select { strip: strips[0].0 }],
        "the MCU group keeps its bank"
    );
}

#[test]
fn the_keyboards_bank_is_clamped_at_the_mixers_end() {
    let _g = serial();
    let small = vizdaw_ffi::Session::new_demo().unwrap();
    for i in 0..5 {
        small.add_bus(format!("Extra {i}")).unwrap();
    }
    let few = shown(&small);
    assert!((2..8).contains(&few.len()), "{} strips", few.len());
    let id = kontrol(&small);
    let _ = feed(&small);
    small.set_surface_mixer(Some(few[few.len() - 1].0)).unwrap();
    assert!(
        !names_slot_0(&feed(&small)),
        "fewer than 8 strips: the bank stays at the first"
    );
    has(&pulled_back(&small, id), &slot_0(&few[0].1));
    drop(small);

    let s = wide_demo();
    s.focus_surfaces().unwrap();
    let strips = shown(&s);
    let n = strips.len();
    assert!(n > 8, "{n} strips");
    let _ = feed(&s);
    s.set_surface_mixer(Some(strips[n - 1].0)).unwrap();
    has(&feed(&s), &slot_0(&strips[n - 8].1));
    s.set_surface_mixer(Some(strips[n - 1].0)).unwrap();
    assert!(
        !names_slot_0(&feed(&s)),
        "the last strip again: the bank is already there"
    );
    s.set_surface_mixer(Some(999_999)).unwrap();
    assert!(!names_slot_0(&feed(&s)), "an unknown strip moves nothing");
    has(&pulled_back(&s, id), &slot_0(&strips[n - 8].1));
}

#[test]
fn a_hidden_mixer_leaves_the_bank() {
    let _g = serial();
    let s = wide_demo();
    let id = kontrol(&s);
    let strips = shown(&s);
    let _ = feed(&s);
    s.set_surface_mixer(Some(strips[4].0)).unwrap();
    has(&feed(&s), &slot_0(&strips[4].1));
    s.set_surface_mixer(None).unwrap();
    assert!(!names_slot_0(&feed(&s)), "hidden: nothing moves");
    has(&pulled_back(&s, id), &slot_0(&strips[4].1));
}

#[test]
fn the_keyboards_own_bank_buttons_still_move_it() {
    let _g = serial();
    let s = wide_demo();
    let id = kontrol(&s);
    let strips = shown(&s);
    let _ = feed(&s);
    s.set_surface_mixer(Some(strips[4].0)).unwrap();
    has(&feed(&s), &slot_0(&strips[4].1));
    s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    let at = 12.min(strips.len() - 8);
    assert!(at > 4, "the bank can move right");
    has(&feed(&s), &slot_0(&strips[at].1));
}

#[test]
fn a_background_songs_mixer_moves_no_bank() {
    let _g = serial();
    let a = wide_demo();
    let b = wide_demo();
    let id = kontrol(&a);
    let (sa, sb) = (shown(&a), shown(&b));
    assert_ne!(sa[0].1, sb[4].1);
    let _ = feed(&a);
    b.set_surface_mixer(Some(sb[4].0)).unwrap();
    assert!(!names_slot_0(&feed(&a)), "a has the surfaces");
    has(&pulled_back(&a, id), &slot_0(&sa[0].1));
    b.focus_surfaces().unwrap();
    has(&feed(&b), &slot_0(&sb[4].1));
}

// ---------------------------------------------------------------------
// Slice s88 Task 6b: the keyboard's Bank and Track buttons scroll the
// shown mixer.

/// The demo and 20 buses: 21 strips besides the master, so a bank can
/// move by 8 twice.
fn long_demo() -> std::sync::Arc<vizdaw_ffi::Session> {
    let s = vizdaw_ffi::Session::new_demo().unwrap();
    for i in 0..20 {
        s.add_bus(format!("Extra {i}")).unwrap();
    }
    s
}

#[test]
fn a_bank_press_asks_the_mixer_to_scroll() {
    use vizdaw_ffi::surfaces::SurfaceEventRow as E;
    let _g = serial();
    let s = long_demo();
    let id = kontrol(&s);
    let strips = shown(&s);
    s.set_surface_mixer(Some(strips[0].0)).unwrap();
    let _ = feed(&s);
    let _ = s.take_surface_events().unwrap();
    s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![E::ScrollMixer { strip: strips[8].0 }]
    );
    has(&feed(&s), &slot_0(&strips[8].1));
    s.inject_surface(id, vec![0xBF, 0x31, 0x7F]).unwrap();
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![E::ScrollMixer { strip: strips[0].0 }]
    );
}

#[test]
fn a_track_press_past_the_bank_scrolls_by_one() {
    use vizdaw_ffi::surfaces::SurfaceEventRow as E;
    let _g = serial();
    let s = long_demo();
    let id = kontrol(&s);
    let strips = shown(&s);
    s.set_surface_mixer(Some(strips[0].0)).unwrap();
    s.set_surface_selection(vec![strips[7].0]).unwrap();
    let _ = feed(&s);
    let _ = s.take_surface_events().unwrap();
    s.inject_surface(id, vec![0xBF, 0x30, 0x01]).unwrap();
    assert_eq!(
        s.take_surface_events().unwrap(),
        vec![
            E::Select { strip: strips[8].0 },
            E::ScrollMixer { strip: strips[1].0 }
        ]
    );
}

#[test]
fn a_bank_press_at_the_end_asks_nothing() {
    let _g = serial();
    let s = long_demo();
    let id = kontrol(&s);
    let strips = shown(&s);
    let last = strips.len() - 8;
    s.set_surface_mixer(Some(strips[last].0)).unwrap();
    let _ = feed(&s);
    let _ = s.take_surface_events().unwrap();
    s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    assert!(s.take_surface_events().unwrap().is_empty());
    // The press still refreshes the keyboard, but the bank stays.
    has(&feed(&s), &slot_0(&strips[last].1));
}

#[test]
fn with_no_mixer_shown_the_bank_moves_alone() {
    let _g = serial();
    let s = long_demo();
    let id = kontrol(&s);
    let strips = shown(&s);
    s.set_surface_mixer(None).unwrap();
    let _ = feed(&s);
    let _ = s.take_surface_events().unwrap();
    s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    assert!(s.take_surface_events().unwrap().is_empty());
    has(&feed(&s), &slot_0(&strips[8].1));
}

#[test]
fn the_mixers_report_never_comes_back_as_a_scroll() {
    let _g = serial();
    let s = long_demo();
    let id = kontrol(&s);
    let strips = shown(&s);
    s.set_surface_mixer(Some(strips[0].0)).unwrap();
    let _ = feed(&s);
    s.inject_surface(id, vec![0xBF, 0x31, 0x01]).unwrap();
    let _ = feed(&s);
    let _ = s.take_surface_events().unwrap();
    // The mixer got there: nothing new, and no refresh.
    s.set_surface_mixer(Some(strips[8].0)).unwrap();
    let sent = feed(&s);
    assert!(s.take_surface_events().unwrap().is_empty());
    assert!(
        !names_slot_0(&sent)
            && !sent
                .iter()
                .any(|m| m.starts_with(&sysex(0x43, 0, 0, &[])[..8]))
    );
    // The mixer could not reach 8: the bank settles on what it shows.
    s.set_surface_mixer(Some(strips[6].0)).unwrap();
    has(&feed(&s), &slot_0(&strips[6].1));
    assert!(s.take_surface_events().unwrap().is_empty());
}
