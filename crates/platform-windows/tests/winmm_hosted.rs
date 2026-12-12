//! The WinMM lists and the MIDI system's answers on any machine: they hold
//! with MIDI ports and without (hosted runners have none). The lab PC runs
//! them with its devices.
#![cfg(windows)]

use core_engine::backend::MidiBackend;
use core_engine::error::BackendError;
use platform_windows::midi::{
    MidiSystem, SourceListener, SourceSink, VIRTUAL_NOT_ON_WINDOWS, list_destination_refs,
    list_destinations, list_sources,
};

fn sink() -> SourceSink {
    Box::new(|_, _, _| {})
}

#[test]
fn the_lists_answer_and_the_virtual_source_says_why() {
    let sources = list_sources();
    let destinations = list_destinations();
    assert!(sources.iter().all(|p| !p.name.is_empty()));
    assert!(destinations.iter().all(|p| !p.name.is_empty()));
    let refs = list_destination_refs();
    assert_eq!(refs.len(), destinations.len());
    for (r, info) in &refs {
        assert_eq!(*r, core_engine::input::port_key(&info.name));
    }
    let mut system = MidiSystem::new("VizDAW test").unwrap();
    assert_eq!(system.destinations().len(), destinations.len());
    match system.open_virtual_source("x") {
        Err(BackendError::Unavailable(why)) => assert_eq!(why, VIRTUAL_NOT_ON_WINDOWS),
        other => panic!("{:?}", other.map(|_| ())),
    }
    let nothing = core_engine::backend::MidiPortInfo {
        name: "no such port".into(),
        short: String::new(),
        unique_id: None,
    };
    assert!(matches!(
        system.open_destination(&nothing),
        Err(BackendError::NoDevice)
    ));
    // Dropping it ends its thread: the test would hang otherwise.
    drop(system);
    assert!(matches!(
        SourceListener::connect_own_only("VizDAW test", sink()),
        Err(BackendError::Unavailable(why)) if why == VIRTUAL_NOT_ON_WINDOWS
    ));
}

#[test]
fn a_listener_starts_and_stops_with_no_ports() {
    let mut l = SourceListener::connect_all("VizDAW test", sink()).unwrap();
    let present = list_sources();
    assert_eq!(l.sources().len(), l.keys().len());
    if present.is_empty() {
        assert_eq!(l.reconnect(), 0);
        assert!(l.sources().is_empty());
    } else {
        eprintln!("this machine has {} MIDI sources", present.len());
        // Those connected stay connected: nothing new.
        assert_eq!(l.reconnect(), 0);
    }
    assert_eq!(l.dropped(), 0);
    let r = l.reconnect_keeping(true);
    assert_eq!((r.added, r.gone), (0, 0));
    // Dropping it joins its thread.
    drop(l);
}

#[test]
fn a_destination_opens_and_closes_when_there_is_one() {
    let Some(first) = list_destinations().into_iter().next() else {
        return eprintln!("skip: no MIDI destination on this machine");
    };
    let mut system = MidiSystem::new("VizDAW test").unwrap();
    match system.open_destination(&first) {
        // Opening a port another app holds may fail; nothing is sent.
        Err(e) => eprintln!("{} did not open: {e}", first.name),
        Ok(out) => drop(out),
    }
    drop(system);
}
