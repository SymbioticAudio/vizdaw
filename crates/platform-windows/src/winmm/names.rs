//! WinMM's port names: wide strings of at most 31 UTF-16 units and a NUL,
//! and the `"2- "` that Windows puts before the name of a second identical
//! device.

use core_engine::backend::MidiPortInfo;

/// `name` without the number Windows puts before a second identical
/// device's name: `"2- Keys"` gives `"Keys"`, `"12- X"` gives `"X"`;
/// `"2-Keys"` and `"Keys"` are unchanged.
pub fn strip_number(name: &str) -> &str {
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    match name.get(digits..).and_then(|r| r.strip_prefix("- ")) {
        Some(rest) if digits > 0 => rest,
        _ => name,
    }
}

/// A WinMM port as the app lists it: by its name, with the name without
/// its number as the short name (which a lane saved with the other
/// device's name still matches when only this one is there).
pub fn port_info(name: &str) -> MidiPortInfo {
    MidiPortInfo {
        name: name.to_string(),
        short: strip_number(name).to_string(),
        unique_id: None,
    }
}

/// The name in a caps structure's `szPname`: up to the first NUL. WinMM
/// cuts names at 31 units, maybe inside a surrogate pair: an unpaired
/// surrogate at the end is dropped; any other bad unit becomes U+FFFD.
pub fn from_wide(units: &[u16]) -> String {
    let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    let mut name = units.get(..end).unwrap_or(&[]);
    let high = |u: &u16| (0xD800..0xDC00).contains(u);
    let low = |u: &u16| (0xDC00..0xE000).contains(u);
    if let [rest @ .., before, last] = name {
        if high(last) || (low(last) && !high(before)) {
            name = name.get(..rest.len() + 1).unwrap_or(&[]);
        }
    } else if let [last] = name
        && (high(last) || low(last))
    {
        name = &[];
    }
    String::from_utf16_lossy(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_engine::backend::MidiPortInfo;

    #[test]
    fn numbered_duplicates_keep_their_own_name_and_share_the_short() {
        assert_eq!(
            port_info("2- Keys"),
            MidiPortInfo {
                name: "2- Keys".into(),
                short: "Keys".into(),
                unique_id: None
            }
        );
        assert_eq!(strip_number("2-Keys"), "2-Keys");
        assert_eq!(strip_number("12- X"), "X");
        assert_eq!(strip_number("Keys"), "Keys");
        assert_eq!(strip_number("- Keys"), "- Keys");
        assert_eq!(port_info("Keys").short, "Keys");
    }

    #[test]
    fn a_name_cut_inside_a_surrogate_pair_stays_valid() {
        let mut u: Vec<u16> = "ab🎹".encode_utf16().collect();
        u.pop();
        u.push(0);
        assert_eq!(from_wide(&u), "ab");
    }

    #[test]
    fn a_wide_name_stops_at_its_nul_and_marks_bad_units() {
        let mut u: Vec<u16> = "Ünïcode 🎹".encode_utf16().collect();
        u.extend([0, 0x41, 0x42]);
        assert_eq!(from_wide(&u), "Ünïcode 🎹");
        // A lone surrogate inside the name is replaced, not dropped.
        assert_eq!(from_wide(&[0x41, 0xD800, 0x42]), "A\u{FFFD}B");
        // A full 32-unit buffer without a NUL is all name.
        let full: Vec<u16> = "x".repeat(32).encode_utf16().collect();
        assert_eq!(from_wide(&full).len(), 32);
        assert_eq!(from_wide(&[]), "");
    }
}
