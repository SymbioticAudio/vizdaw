//! Which MIDI port a saved name means, with names shaped like a studio's:
//! a 16-port interface, a keyboard listed offline and online, and devices
//! whose ports have the same short names.

use core_engine::backend::MidiPortInfo;
use core_engine::input::{SourceKey, port_key};
use core_engine::ports::{
    PortMatch, PortProperties, match_port, match_port_on, short_name, winmm_name,
};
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

/// With `keep`, a source connected already stays under its key when others
/// come or go; new ones get theirs, as does one renamed. Without, all are
/// matched again.
#[test]
fn kept_sources_stay_under_their_keys() {
    use core_engine::input::source_keys;
    let one = present(vec![raw("Big", "MIDI", 1, false)]);
    let two = present(vec![
        raw("Small", "MIDI", 2, false),
        raw("Big", "MIDI", 1, false),
    ]);
    let midi = Some(port_key("MIDI"));
    let (keys, r) = source_keys(&[1], &one, &[], true);
    assert_eq!((keys[0].short, r.gone, r.kept), (midi, 0, false));
    let connected = [(1, keys[0])];
    let (kept, r) = source_keys(&[2, 1], &two, &connected, true);
    assert_eq!(kept[1], keys[0]);
    assert_eq!((kept[0].short, kept[0].shared), (None, midi));
    assert_eq!((r.gone, r.kept), (0, true));
    let (again, r) = source_keys(&[2, 1], &two, &connected, false);
    assert_eq!((again[1].short, again[1].shared), (None, midi));
    assert!(!r.kept);
    // Gone, and another port under its ID.
    let (other, r) = source_keys(&[1], &two[..1], &connected, true);
    assert_eq!(other[0], SourceKey::of(0, &two[..1]));
    assert!(!r.kept);
    let (_, r) = source_keys(&[2], &two[..1], &connected, true);
    assert_eq!(r.gone, 1);
    // Two "MIDI", then one: the name is the other's own again, and it gets
    // it at once. It cut nothing off: the port's full name still matches.
    let (both, _) = source_keys(&[2, 1], &two, &[], true);
    assert_eq!((both[1].short, both[1].shared), (None, midi));
    let connected = [(2, both[0]), (1, both[1])];
    let (left, r) = source_keys(&[1], &one, &connected, true);
    assert_eq!((left[0].short, left[0].shared), (midi, None));
    assert_eq!((r.gone, r.kept), (1, false));
}

#[test]
fn held_keys_and_pedals_are_known_until_let_go() {
    use core_engine::input::{HeldKeys, channel_message};
    let h = HeldKeys::new();
    let send = |b: &[u8]| h.observe(&channel_message(b).unwrap());
    for (down, up) in [
        ([0x90, 0, 1], [0x80, 0, 64]),
        ([0x9F, 127, 1], [0x9F, 127, 0]),
        ([0x93, 64, 9], [0xB3, 123, 0]),
        ([0xBF, 64, 64], [0xBF, 64, 63]),
        ([0xB1, 64, 127], [0xB1, 121, 0]),
    ] {
        send(&down);
        // Another channel's or another note's release is not it.
        send(&[0x85, down[1], 0]);
        send(&[0x80 | down[0] & 0x0F, 33, 0]);
        send(&[0xC0, 5]);
        assert!(h.any(), "{down:?}");
        send(&up);
        assert!(!h.any(), "{up:?}");
    }
    send(&[0x90, 60, 1]);
    h.clear();
    assert!(!h.any());
}

fn p(name: &str, short: &str) -> MidiPortInfo {
    MidiPortInfo {
        name: name.into(),
        short: short.into(),
        unique_id: None,
    }
}

/// A name saved on a Mac, longer than WinMM's 31 UTF-16 units, still finds
/// its port on Windows: cut by WinMM, and with the number WinMM gives a
/// second identical device. Mac and Linux match as before.
#[test]
fn a_long_saved_name_finds_its_winmm_port() {
    let saved = "Controller Keyboard 88 DAW Port Main"; // 36 chars, saved on a Mac
    assert_eq!(winmm_name(saved), "Controller Keyboard 88 DAW Port"); // 31
    let one = [p(
        "Controller Keyboard 88 DAW Port",
        "Controller Keyboard 88 DAW Port",
    )];
    // 31 with the number.
    let two = [p(
        "2- Controller Keyboard 88 DAW P",
        "Controller Keyboard 88 DAW P",
    )];
    assert_eq!(match_port_on(saved, &one, false), PortMatch::Missing);
    assert_eq!(match_port_on(saved, &one, true), PortMatch::Short(0));
    assert_eq!(match_port_on(saved, &two, true), PortMatch::Short(0));
    assert_eq!(
        match_port_on("Controller Keyboard 61", &two, true),
        PortMatch::Missing
    );
    // Both at once: either could be the saved port, so neither is.
    let both = [one[0].clone(), two[0].clone()];
    assert_eq!(match_port_on(saved, &both, true), PortMatch::Several);
    // A full or short match comes first, as today.
    assert_eq!(match_port_on(&one[0].name, &both, true), PortMatch::Full(0));
    // `match_port` takes the platform's path.
    assert_eq!(
        match_port(saved, &one),
        match_port_on(saved, &one, cfg!(windows))
    );
}

/// WinMM cuts at 31 UTF-16 units, never inside a character.
#[test]
fn winmm_cuts_names_at_a_char_boundary() {
    assert_eq!(winmm_name(""), "");
    assert_eq!(winmm_name("Keys"), "Keys");
    let thirty = "a".repeat(30);
    // A character of two units does not fit in the one unit left.
    assert_eq!(winmm_name(&format!("{thirty}\u{1F3B9}b")), thirty);
    let accented = "\u{e9}".repeat(40);
    assert_eq!(winmm_name(&accented).chars().count(), 31);
}
