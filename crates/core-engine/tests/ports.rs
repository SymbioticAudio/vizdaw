//! Which MIDI port a saved name means, with names shaped like a studio's:
//! a 16-port interface, a keyboard listed offline and online, and devices
//! whose ports have the same short names.

use core_engine::backend::MidiPortInfo;
use core_engine::input::{SourceKey, port_key};
use core_engine::ports::{PortMatch, PortProperties, match_port, short_name};
use core_engine::schedule::targets::find_port;

fn raw(device: &str, port: &str, id: i32, offline: bool) -> PortProperties {
    PortProperties {
        name: Some(port.into()),
        display: Some(format!("{device} {port}")),
        unique_id: Some(id),
        offline,
    }
}

fn present(raw: Vec<PortProperties>) -> Vec<MidiPortInfo> {
    raw.into_iter().filter_map(PortProperties::info).collect()
}

/// The 16-port interface: "DIN 1"–"DIN 8" and "HST 1"–"HST 8".
fn interface() -> Vec<PortProperties> {
    let din = (1..=8).map(|n| raw("Iface16", &format!("DIN {n}"), n, false));
    let hst = (1..=8).map(|n| raw("Iface16", &format!("HST {n}"), 8 + n, false));
    din.chain(hst).collect()
}

/// The keyboard, as it is listed when it was plugged in elsewhere before:
/// an absent copy first, then the present one.
fn keyboard() -> Vec<PortProperties> {
    let ports = |offline: bool, id: i32| {
        ["Main", "DAW", "Ext"]
            .into_iter()
            .zip(id..)
            .map(move |(p, id)| raw("KONTROL S88 MK3", p, id, offline))
    };
    ports(true, 100).chain(ports(false, 200)).collect()
}

#[test]
fn ports_are_listed_by_their_full_names_and_absent_ones_are_not() {
    let names: Vec<String> = present(keyboard()).into_iter().map(|p| p.name).collect();
    assert_eq!(
        names,
        [
            "KONTROL S88 MK3 Main",
            "KONTROL S88 MK3 DAW",
            "KONTROL S88 MK3 Ext"
        ]
    );
    // No display name (or an empty one): the name.
    for display in [None, Some(String::new())] {
        let p = PortProperties {
            name: Some("Main".into()),
            display,
            unique_id: None,
            offline: false,
        };
        assert_eq!(p.info().unwrap().name, "Main");
    }
}

#[test]
fn a_saved_short_name_means_the_one_port_that_has_it() {
    let mut all = interface();
    all.extend(keyboard());
    let ports = present(all);
    let of = |saved: &str| match_port(saved, &ports);
    assert_eq!(of("DIN 1"), PortMatch::Short(0));
    assert_eq!(of("HST 5"), PortMatch::Short(12));
    // The absent copy does not make "DAW" ambiguous, nor is it the match.
    assert_eq!(of("DAW"), PortMatch::Short(17));
    assert_eq!(ports[17].unique_id, Some(201));
    // Full names as saved now.
    assert_eq!(of("Iface16 DIN 1"), PortMatch::Full(0));
    assert_eq!(of("KONTROL S88 MK3 Main"), PortMatch::Full(16));
    // A saved name that matches nothing now, and no name at all.
    for gone in ["DIN 9", "DIN", "Iface16", ""] {
        assert_eq!(of(gone), PortMatch::Missing, "{gone}");
    }
    assert_eq!(short_name(0, &ports), Some("DIN 1"));
    assert_eq!(short_name(99, &ports), None);
}

#[test]
fn a_short_name_two_devices_share_means_neither() {
    let mut all = interface();
    all.push(raw("Small Box", "DIN 1", 50, false));
    let ports = present(all);
    assert_eq!(match_port("DIN 1", &ports), PortMatch::Several);
    assert_eq!(match_port("DIN 1", &ports).index(), None);
    assert_eq!(find_port("DIN 1", &ports), None);
    assert_eq!(short_name(0, &ports), None);
    assert_eq!(short_name(16, &ports), None);
    // Each is still there by its full name, and the others by their short
    // ones.
    assert_eq!(find_port("Small Box DIN 1", &ports), Some(&ports[16]));
    assert_eq!(find_port("Iface16 DIN 1", &ports), Some(&ports[0]));
    assert_eq!(find_port("DIN 2", &ports), Some(&ports[1]));
}

#[test]
fn a_full_name_wins_over_a_short_one() {
    // A device with one port, named after itself: "Main".
    let single = PortProperties {
        name: Some("Main".into()),
        display: Some("Main".into()),
        unique_id: Some(7),
        offline: false,
    };
    let mut all = keyboard();
    all.push(single);
    let ports = present(all);
    assert_eq!(match_port("Main", &ports), PortMatch::Full(3));
    assert_eq!(short_name(0, &ports), None, "the keyboard's is taken");
    assert_eq!(find_port("Main", &ports), Some(&ports[3]));
}

/// Two identical devices: a full name means the first listed, as names
/// did before; their short names mean neither.
#[test]
fn two_ports_with_one_full_name_do_not_confuse_the_rest() {
    let ports = present(vec![
        raw("Pad", "MIDI", 1, false),
        raw("Pad", "MIDI", 2, false),
        raw("Pad", "Ctrl", 3, false),
    ]);
    assert_eq!(match_port("Pad MIDI", &ports), PortMatch::Full(0));
    assert_eq!(match_port("MIDI", &ports), PortMatch::Several);
    assert_eq!(match_port("Ctrl", &ports), PortMatch::Short(2));
}

/// The unique ID written as a name still works, after both names; a name
/// several ports share is none of them, whatever IDs there are.
#[test]
fn a_unique_id_is_the_last_resort() {
    let ports = present(vec![
        raw("A", "12", 5, false),
        raw("B", "Out", 12, false),
        raw("C", "7", 1, false),
        raw("D", "7", 2, false),
        raw("E", "Out 2", 7, false),
    ]);
    assert_eq!(find_port("12", &ports), Some(&ports[0]));
    assert_eq!(find_port("5", &ports), Some(&ports[0]));
    assert_eq!(find_port("7", &ports), None);
}

/// What a source's messages carry: the keys of every name a lane or a map
/// may have saved for it.
#[test]
fn a_sources_key_hears_its_full_and_its_own_short_name() {
    let mut all = interface();
    all.push(raw("Small Box", "DIN 1", 50, false));
    let ports = present(all);
    let key = SourceKey::of(1, &ports);
    assert!(key.is(port_key("Iface16 DIN 2")));
    assert!(key.is(port_key("DIN 2")));
    assert!(!key.is(port_key("DIN 1")));
    // Shared with the small box: by the full name only.
    let key = SourceKey::of(0, &ports);
    assert!(key.is(port_key("Iface16 DIN 1")));
    assert!(!key.is(port_key("DIN 1")));
    // What is saved so can still tell that its messages are not a track's.
    assert_eq!(key.shared, Some(port_key("DIN 1")));
    assert_eq!(SourceKey::of(16, &ports).shared, Some(port_key("DIN 1")));
    assert_eq!(SourceKey::of(1, &ports).shared, None);
    // It survives the trip through a callback's pointer-sized value.
    for i in [0, 1, 16] {
        let k = SourceKey::of(i, &ports);
        assert_eq!(SourceKey::from_bits(k.to_bits()), k);
    }
}
