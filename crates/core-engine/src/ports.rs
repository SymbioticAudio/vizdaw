//! The names of MIDI ports, and which port a saved name means.
//!
//! A port goes by its full name, "Keyboard Main", which the app lists and
//! saves. Its short name, "Main", is what builds before 27.1 saved; many
//! devices share one. Nothing here talks to the system.

use crate::backend::MidiPortInfo;

/// What the system says of one port.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PortProperties {
    /// The port's own name ("Main").
    pub name: Option<String>,
    /// The name to show ("Keyboard Main").
    pub display: Option<String>,
    /// Its unique ID.
    pub unique_id: Option<i32>,
    /// The device is marked as absent.
    pub offline: bool,
}

impl PortProperties {
    /// The port as the app lists it: by its display name, or by its name
    /// when it has none (both empty: a port with no name). `None` for one
    /// of an absent device.
    pub fn info(self) -> Option<MidiPortInfo> {
        if self.offline {
            return None;
        }
        let short = self.name.unwrap_or_default();
        Some(MidiPortInfo {
            name: self
                .display
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| short.clone()),
            short,
            unique_id: self.unique_id,
        })
    }
}

/// Which of the present ports a saved name means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortMatch {
    /// The port with that full name (the first, if several have it).
    Full(usize),
    /// The one port with that short name.
    Short(usize),
    /// No port has that full name and several have that short name: it
    /// could be any of them, so it is none.
    Several,
    /// No port has that name.
    Missing,
}

impl PortMatch {
    /// The matched port's index.
    pub fn index(self) -> Option<usize> {
        match self {
            PortMatch::Full(i) | PortMatch::Short(i) => Some(i),
            PortMatch::Several | PortMatch::Missing => None,
        }
    }
}

/// Which of `ports` (those present) the saved name `saved` means: on
/// Windows also through the names WinMM cut ([`match_port_on`]).
pub fn match_port(saved: &str, ports: &[MidiPortInfo]) -> PortMatch {
    match_port_on(saved, ports, cfg!(windows))
}

/// The most UTF-16 units of a WinMM port name.
const WINMM_UNITS: usize = 31;

/// The name WinMM lists for a port called `saved`: its longest prefix of at
/// most 31 UTF-16 units that ends at a char boundary.
pub fn winmm_name(saved: &str) -> &str {
    let mut units = 0;
    for (at, c) in saved.char_indices() {
        units += c.len_utf16();
        if units > WINMM_UNITS {
            return saved.get(..at).unwrap_or(saved);
        }
    }
    saved
}

/// Which of `ports` the saved name `saved` means: by full name, then by
/// short name ([`match_port`]'s path off Windows). With `winmm` (ports
/// that WinMM listed), a name saved elsewhere and longer than WinMM's 31
/// UTF-16 units then also means a port listed under its cut, or one whose
/// name WinMM cut to 31 units with a number in front (`"2- "`, a second
/// identical device) and whose short name starts the saved one.
pub fn match_port_on(saved: &str, ports: &[MidiPortInfo], winmm: bool) -> PortMatch {
    let found = match_by_name(saved, ports);
    if !winmm || found != PortMatch::Missing || saved.is_empty() {
        return found;
    }
    let cut = winmm_name(saved);
    let mut hits = ports.iter().enumerate().filter(|(_, p)| {
        !p.short.is_empty()
            && (p.short == cut
                || (p.name.encode_utf16().count() == WINMM_UNITS && saved.starts_with(&p.short)))
    });
    match (hits.next(), hits.next()) {
        (Some((i, _)), None) => PortMatch::Short(i),
        (Some(_), Some(_)) => PortMatch::Several,
        (None, _) => PortMatch::Missing,
    }
}

/// The full-name, then short-name match.
fn match_by_name(saved: &str, ports: &[MidiPortInfo]) -> PortMatch {
    if let Some(i) = ports.iter().position(|p| p.name == saved) {
        return PortMatch::Full(i);
    }
    // A port without a short name has an empty one, which no name means.
    let mut short = ports
        .iter()
        .enumerate()
        .filter(|(_, p)| !saved.is_empty() && p.short == saved)
        .map(|(i, _)| i);
    match (short.next(), short.next()) {
        (Some(i), None) => PortMatch::Short(i),
        (Some(_), Some(_)) => PortMatch::Several,
        (None, _) => PortMatch::Missing,
    }
}

/// The short name by which a saved name can mean port `i` of `ports`
/// (`None`: only its full name does).
pub fn short_name(i: usize, ports: &[MidiPortInfo]) -> Option<&str> {
    let short = ports.get(i)?.short.as_str();
    (match_port(short, ports) == PortMatch::Short(i)).then_some(short)
}

/// The short name of port `i` of `ports` when others have it too, so that a
/// saved one means none of them ([`PortMatch::Several`]).
pub fn shared_name(i: usize, ports: &[MidiPortInfo]) -> Option<&str> {
    let short = ports.get(i)?.short.as_str();
    (match_port(short, ports) == PortMatch::Several).then_some(short)
}
