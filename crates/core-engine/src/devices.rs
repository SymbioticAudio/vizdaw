//! Rules for choosing a device and timing a block, the same on every
//! platform: the input device list, how a device is picked by UID or name,
//! and when a block is heard.

/// A device with input channels: its display name, which two devices may
/// share, and its persistent UID, which tells them apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDevice {
    /// The display name.
    pub name: String,
    /// The persistent UID ("" when the device gives none).
    pub uid: String,
}

/// The device whose uid is `key`, else the only device named `key`.
/// Two devices with that name and no uid match is None.
pub fn pick<'a>(list: &'a [InputDevice], key: &str) -> Option<&'a InputDevice> {
    pick_index(list, key).and_then(|k| list.get(k))
}

/// [`pick`]'s position in `list`.
pub fn pick_index(list: &[InputDevice], key: &str) -> Option<usize> {
    if key.is_empty() {
        return None;
    }
    if let Some(k) = list.iter().position(|d| d.uid == key) {
        return Some(k);
    }
    let mut named = list
        .iter()
        .enumerate()
        .filter(|(_, d)| d.name == key)
        .map(|(k, _)| k);
    match (named.next(), named.next()) {
        (Some(k), None) => Some(k),
        _ => None,
    }
}

/// When a block's first frame is heard: the output time CoreAudio gives
/// plus the output latency (spec §6.3), so MIDI scheduled against it
/// leaves at audible time.
pub fn audible_ns(out_ns: u64, output_latency: u32, rate: f64) -> u64 {
    let lat = (f64::from(output_latency) * 1e9 / rate.max(1.0)).round() as u64;
    out_ns.saturating_add(lat)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Release fixes Task 2: a device is found by its UID first, then by
    /// a name no other device has; two devices with one name are never
    /// guessed between.
    #[test]
    fn pick_prefers_the_uid_and_refuses_an_ambiguous_name() {
        let dev = |name: &str, uid: &str| InputDevice {
            name: name.into(),
            uid: uid.into(),
        };
        let list = [dev("A", "u1"), dev("A", "u2"), dev("B", "u3")];
        assert_eq!(pick(&list, "u2"), list.get(1));
        assert_eq!(pick(&list, "B").map(|d| d.uid.as_str()), Some("u3"));
        assert_eq!(pick(&list, "A"), None, "two devices are named A");
        assert_eq!(pick(&list, ""), None);
        assert_eq!(pick(&list, "a\u{0}"), None);
    }

    /// Plan 5c Task 11 (spec §6.3): MIDI leaves at the time a block is
    /// heard, the output latency after CoreAudio's output time.
    #[test]
    fn a_block_is_heard_one_output_latency_later() {
        assert_eq!(audible_ns(1_000_000, 0, 48_000.0), 1_000_000);
        assert_eq!(audible_ns(1_000_000, 480, 48_000.0), 11_000_000);
        assert_eq!(audible_ns(u64::MAX - 1, 480, 48_000.0), u64::MAX);
    }
}
