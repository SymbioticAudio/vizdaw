#![cfg(target_os = "macos")]

use core_engine::backend::MidiBackend;
use platform_macos::midi::{MidiMonitor, MidiSystem, now_ns, ns_to_host};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// One test at a time, with the MIDI server up (Task 9).
///
/// The source listeners here connect every virtual source this process
/// owns, so a test running beside them adds and disposes sources (whose
/// endpoint refs CoreMIDI reuses) while they count and reconnect theirs:
/// the reconnect test once lost the message of a source it had just
/// connected (1 failure in 50 runs of this file).
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    static UP: OnceLock<()> = OnceLock::new();
    UP.get_or_init(wait_for_the_midi_server);
    g
}

/// The MIDI server quits a few seconds after its last client goes. A
/// process whose first client comes while it shuts down gets
/// `MIDIClientCreate` -304 or -2 for that client and every later one, so
/// a run of this file started a few seconds after another MIDI run failed
/// whole (10 of 100 runs back to back). Before this process makes its
/// first client, a child process (this binary, running
/// [`midi_server_probe`]) makes one, again until one succeeds: the server
/// is then up, and stays up past this process's first client.
fn wait_for_the_midi_server() {
    let exe = std::env::current_exe().unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let up = std::process::Command::new(&exe)
            .args(["midi_server_probe", "--exact", "--ignored", "--quiet"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if up {
            return;
        }
        assert!(Instant::now() < until, "the MIDI server takes no client");
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// [`wait_for_the_midi_server`]'s child: a client the server takes.
#[test]
#[ignore = "run as a child process by the tests here"]
fn midi_server_probe() {
    MidiSystem::new("VizDAW Server Probe").unwrap();
}

#[test]
fn virtual_source_roundtrip() {
    let _g = serial();
    let mut sys = MidiSystem::new("VizDAW Test").unwrap();
    let mut out = sys.open_virtual_source("VizDAW Test Out").unwrap();
    let monitor = MidiMonitor::watch(&sys, "VizDAW Test Out").unwrap();
    std::thread::sleep(Duration::from_millis(50));

    let t0 = now_ns() + 20_000_000; // 20 ms ahead, like a block's output time
    let mut sent = vec![];
    for i in 0..100u64 {
        let at = t0 + i * 1_000_000;
        let msg: Vec<u8> = match i % 4 {
            0 => vec![0x90, (40 + i % 40) as u8, 100],
            1 => vec![0x80, (40 + i % 40) as u8, 0],
            2 => vec![0xC3, (i % 128) as u8],
            _ => vec![0xB1, 7, (i % 128) as u8],
        };
        assert!(out.send(at, &msg));
        sent.push((at, msg));
    }
    let sysex = vec![0xF0, 0x7E, 0x7F, 0x09, 0x01, 1, 2, 3, 4, 5, 6, 7, 8, 0xF7];
    let at = t0 + 200_000_000;
    assert!(out.send(at, &sysex));
    sent.push((at, sysex));

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut got = vec![];
    while got.len() < sent.len() && Instant::now() < deadline {
        got.extend(monitor.take());
        std::thread::sleep(Duration::from_millis(5));
    }
    let got: Vec<(u64, Vec<u8>)> = got.into_iter().map(|r| (r.host_time, r.bytes)).collect();
    // Same bytes, same order, and exactly the requested host times.
    let want: Vec<(u64, Vec<u8>)> = sent
        .into_iter()
        .map(|(ns, b)| (ns_to_host(ns), b))
        .collect();
    assert_eq!(got, want);
}

#[test]
fn destinations_can_be_listed() {
    let _g = serial();
    let sys = MidiSystem::new("VizDAW List").unwrap();
    for d in sys.destinations() {
        assert!(!d.name.is_empty());
    }
}

#[test]
fn a_note_listener_hears_every_source() {
    use platform_macos::midi::NoteListener;
    use std::sync::{Arc, Mutex};
    let _g = serial();
    let mut sys = MidiSystem::new("VizDAW Keys Test").unwrap();
    let mut out = sys.open_virtual_source("VizDAW Keys Test Out").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let got = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let sink = Arc::clone(&got);
    let listener = NoteListener::connect_including_own(
        "VizDAW Keys Test In",
        Box::new(move |b: &[u8]| sink.lock().unwrap().push(b.to_vec())),
    )
    .unwrap();
    assert!(listener.sources() >= 1, "the virtual source counts");
    std::thread::sleep(Duration::from_millis(50));
    assert!(out.send(now_ns(), &[0x92, 61, 100]));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !got.lock().unwrap().contains(&vec![0x92, 61, 100]) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(got.lock().unwrap().contains(&vec![0x92, 61, 100]));
}

#[test]
fn a_note_listener_skips_this_processs_own_virtual_source() {
    use platform_macos::midi::NoteListener;
    use std::sync::{Arc, Mutex};
    let _g = serial();
    let mut sys = MidiSystem::new("VizDAW Loop Test").unwrap();
    let mut out = sys.open_virtual_source("VizDAW Loop Test Out").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let own_id = sys.virtual_source_unique_id("VizDAW Loop Test Out");
    assert!(own_id.is_some());
    let got = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let sink = Arc::clone(&got);
    let listener = NoteListener::connect_all(
        "VizDAW Loop Test In",
        Box::new(move |b: &[u8]| sink.lock().unwrap().push(b.to_vec())),
    )
    .unwrap();
    assert!(
        !listener.source_ids().contains(&own_id),
        "our own virtual source is excluded"
    );
    std::thread::sleep(Duration::from_millis(50));
    assert!(out.send(now_ns(), &[0x93, 63, 100]));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!got.lock().unwrap().contains(&vec![0x93, 63, 100]));
}

/// Plan 5c Task 12: the record listener tells sources apart by the key of
/// their name and keeps each message's host time (spec §6.3). It listens
/// only to this process's own virtual sources here (no real device is
/// connected in tests).
#[test]
fn a_source_listener_names_the_source_and_keeps_the_time() {
    use core_engine::input::{SourceKey, port_key};
    use platform_macos::midi::SourceListener;
    use std::sync::{Arc, Mutex};
    let _g = serial();
    let mut sys = MidiSystem::new("VizDAW Record Test").unwrap();
    let mut out = sys.open_virtual_source("VizDAW Record Test Out").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let got = Arc::new(Mutex::new(Vec::<(SourceKey, u64, Vec<u8>)>::new()));
    let sink = Arc::clone(&got);
    let listener = SourceListener::connect_own_only(
        "VizDAW Record Test In",
        Box::new(move |key: SourceKey, ns: u64, b: &[u8]| {
            sink.lock().unwrap().push((key, ns, b.to_vec()))
        }),
    )
    .unwrap();
    assert!(
        listener
            .sources()
            .iter()
            .any(|p| p.name == "VizDAW Record Test Out")
    );
    std::thread::sleep(Duration::from_millis(50));
    let at = now_ns() + 20_000_000;
    assert!(out.send(at, &[0x94, 62, 90]));
    let deadline = Instant::now() + Duration::from_secs(3);
    let mine = |g: &Vec<(SourceKey, u64, Vec<u8>)>| {
        g.iter().find(|(_, _, b)| b == &vec![0x94, 62, 90]).cloned()
    };
    while mine(&got.lock().unwrap()).is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let (key, ns, _) = mine(&got.lock().unwrap()).expect("the message arrived");
    // A virtual source has one name, so no short one beside it.
    assert_eq!(key, SourceKey::from(port_key("VizDAW Record Test Out")));
    // Delivered with the time it was scheduled for (host-clock rounding).
    assert!(ns.abs_diff(at) < 1_000, "{ns} vs {at}");
}

/// Pre-flight M7: one client and port for the listener's life; a
/// reconnect connects the sources that appeared since and leaves the
/// ones already connected alone (each message is heard once).
#[test]
fn a_source_listener_reconnects_new_sources_without_doubling_old_ones() {
    use platform_macos::midi::SourceListener;
    use std::sync::{Arc, Mutex};
    let _g = serial();
    let mut sys = MidiSystem::new("VizDAW Reconnect Test").unwrap();
    let mut first = sys.open_virtual_source("VizDAW Reconnect A").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let got = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let sink = Arc::clone(&got);
    let mut listener = SourceListener::connect_own_only(
        "VizDAW Reconnect In",
        Box::new(move |_, _: u64, b: &[u8]| sink.lock().unwrap().push(b.to_vec())),
    )
    .unwrap();
    assert!(
        listener
            .sources()
            .iter()
            .any(|p| p.name == "VizDAW Reconnect A")
    );
    assert!(
        !listener
            .sources()
            .iter()
            .any(|p| p.name == "VizDAW Reconnect B")
    );
    let mut second = sys.open_virtual_source("VizDAW Reconnect B").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let added = listener.reconnect();
    assert!(added >= 1, "B is new");
    assert!(
        listener
            .sources()
            .iter()
            .any(|p| p.name == "VizDAW Reconnect B")
    );
    assert_eq!(
        listener
            .sources()
            .iter()
            .filter(|p| p.name == "VizDAW Reconnect A")
            .count(),
        1
    );
    // A second reconnect with nothing new connects nothing.
    assert_eq!(listener.reconnect(), 0);
    let nothing = core_engine::input::Rematch::default();
    assert_eq!(listener.reconnect_keeping(true), nothing);
    std::thread::sleep(Duration::from_millis(50));
    assert!(first.send(now_ns(), &[0x95, 60, 1]));
    assert!(second.send(now_ns(), &[0x96, 61, 2]));
    let deadline = Instant::now() + Duration::from_secs(3);
    let both = |g: &Vec<Vec<u8>>| g.contains(&vec![0x95, 60, 1]) && g.contains(&vec![0x96, 61, 2]);
    while !both(&got.lock().unwrap()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    // Late duplicates would arrive within this window.
    std::thread::sleep(Duration::from_millis(100));
    let g = got.lock().unwrap();
    assert!(both(&g), "{g:?}");
    assert_eq!(g.iter().filter(|b| *b == &vec![0x95, 60, 1]).count(), 1);
    assert_eq!(g.iter().filter(|b| *b == &vec![0x96, 61, 2]).count(), 1);
}

/// Plan 5d-2 Task 1: the input picker's MIDI sources leave out this
/// process's own virtual sources (they carry VizDAW's own output).
#[test]
fn sources_are_listed_without_this_processs_own() {
    let _g = serial();
    let mut sys = MidiSystem::new("VizDAW Sources Test").unwrap();
    let _out = sys.open_virtual_source("VizDAW Sources Test Out").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let names = platform_macos::midi::list_sources();
    assert!(
        !names.iter().any(|p| p.name == "VizDAW Sources Test Out"),
        "{names:?}"
    );
    assert!(names.iter().all(|p| !p.name.is_empty()), "{names:?}");
}

/// Two sources with one name, as two identical devices have, made as
/// another program makes them: both are listed and heard, under one key.
/// One its owner marks offline is listed nowhere and no longer heard.
/// (A virtual source's display name is its name, and CoreMIDI refuses to
/// set another: devices' names are checked in `midi::tests`.)
#[test]
fn twin_sources_are_both_there_until_one_is_marked_offline() {
    use core_engine::input::{SourceKey, port_key};
    use objc2_core_foundation::CFString;
    use objc2_core_midi as cm;
    use platform_macos::midi::{SourceListener, list_sources};
    use std::ptr::NonNull;
    const NAME: &str = "VizDAW Twin Test";
    let _g = serial();
    let name = CFString::from_str(NAME);
    let (mut client, mut twins) = (0, [0; 2]);
    // SAFETY: valid out-pointers, a live client and string, no callback.
    unsafe {
        let st = cm::MIDIClientCreate(
            &name,
            None,
            std::ptr::null_mut(),
            NonNull::from(&mut client),
        );
        assert_eq!(st, 0);
        for e in &mut twins {
            let p = cm::MIDIProtocolID::Protocol_1_0;
            let st = cm::MIDISourceCreateWithProtocol(client, &name, p, NonNull::from(e));
            assert_eq!(st, 0);
        }
    }
    std::thread::sleep(Duration::from_millis(50));
    let count = |v: &[core_engine::backend::MidiPortInfo]| {
        v.iter()
            .filter(|p| p.name == NAME && p.short == NAME)
            .count()
    };
    assert_eq!(count(&list_sources()), 2);
    let mut l = SourceListener::connect_all("VizDAW Twin In", Box::new(|_, _, _| {})).unwrap();
    assert_eq!(count(l.sources()), 2);
    let key = SourceKey::from(port_key(NAME));
    assert_eq!(l.keys().iter().filter(|k| **k == key).count(), 2);
    // SAFETY: this test's own live endpoint.
    let st = unsafe { cm::MIDIObjectSetIntegerProperty(twins[1], cm::kMIDIPropertyOffline, 1) };
    assert_eq!(st, 0);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(count(&list_sources()), 1);
    l.reconnect();
    assert_eq!(count(l.sources()), 1);
    drop(l);
    // SAFETY: this test's own objects, not used again.
    unsafe {
        for e in twins {
            cm::MIDIEndpointDispose(e);
        }
        cm::MIDIClientDispose(client);
    }
}
