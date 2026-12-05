//! Reads the pod in which a port says how far it is from a device.

use super::ffi::{
    SPA_PARAM_LATENCY_direction, SPA_PARAM_LATENCY_maxNs, SPA_PARAM_LATENCY_maxQuantum,
    SPA_PARAM_LATENCY_maxRate, SPA_PARAM_LATENCY_minNs, SPA_PARAM_LATENCY_minQuantum,
    SPA_PARAM_LATENCY_minRate, SPA_TYPE_Float, SPA_TYPE_Id, SPA_TYPE_Int, SPA_TYPE_Long,
    SPA_TYPE_OBJECT_ParamLatency, SPA_TYPE_Object,
};

/// A port's `Latency` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Latency {
    /// Direction Input: the time until what a port gives out is heard. Else
    /// the time since what a port takes in was captured.
    pub input: bool,
    /// The least over all links of the port.
    pub min: LatencyPart,
    /// The greatest over all links of the port.
    pub max: LatencyPart,
}

/// A time, as the sum of three parts.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LatencyPart {
    /// A number of the graph's buffers.
    pub quantum: f32,
    /// Frames at the graph's rate.
    pub rate: i32,
    /// Nanoseconds.
    pub ns: i64,
}

impl LatencyPart {
    /// In frames, with buffers of `buffer` frames at `rate`. Less than
    /// nothing is 0. // RT
    pub fn frames(&self, buffer: u32, rate: u32) -> u32 {
        let buffers = f64::from(self.quantum) * f64::from(buffer);
        let ns = self.ns as f64 * f64::from(rate) / 1e9;
        // Saturates; not a number is 0.
        (buffers + f64::from(self.rate) + ns).round() as u32
    }
}

/// `bytes` is a whole pod (its 8-byte header and body). Bad or short bytes
/// are `None`.
#[allow(non_upper_case_globals)] // the keys have the headers' names
pub fn read_latency(bytes: &[u8]) -> Option<Latency> {
    let (size, kind, rest) = two(bytes)?;
    let (object, _id, mut properties) = two(rest.get(..size as usize)?)?;
    if kind != SPA_TYPE_Object || object != SPA_TYPE_OBJECT_ParamLatency {
        return None;
    }
    let mut latency = Latency::default();
    let mut direction = None;
    while !properties.is_empty() {
        let (key, _flags, rest) = two(properties)?;
        let (size, kind, rest) = two(rest)?;
        let body = rest.get(..size as usize)?;
        properties = rest.get((size as usize).checked_next_multiple_of(8)?..)?;
        let value = Value { kind, body };
        let Latency { min, max, .. } = &mut latency;
        match key {
            SPA_PARAM_LATENCY_direction => {
                direction = Some(u32::from_ne_bytes(value.of(SPA_TYPE_Id)?));
            }
            SPA_PARAM_LATENCY_minQuantum => min.quantum = value.float()?,
            SPA_PARAM_LATENCY_maxQuantum => max.quantum = value.float()?,
            SPA_PARAM_LATENCY_minRate => min.rate = value.int()?,
            SPA_PARAM_LATENCY_maxRate => max.rate = value.int()?,
            SPA_PARAM_LATENCY_minNs => min.ns = value.long()?,
            SPA_PARAM_LATENCY_maxNs => max.ns = value.long()?,
            _ => {}
        }
    }
    latency.input = direction? & 1 == 0;
    Some(latency)
}

/// The two numbers that every header is, and what follows them.
fn two(bytes: &[u8]) -> Option<(u32, u32, &[u8])> {
    let (a, rest) = bytes.split_first_chunk()?;
    let (b, rest) = rest.split_first_chunk()?;
    Some((u32::from_ne_bytes(*a), u32::from_ne_bytes(*b), rest))
}

/// A property's value.
struct Value<'a> {
    kind: u32,
    body: &'a [u8],
}

impl Value<'_> {
    /// Its first bytes, if it is of type `kind` and as long as that.
    fn of<const N: usize>(&self, kind: u32) -> Option<[u8; N]> {
        (self.kind == kind).then_some(*self.body.first_chunk()?)
    }

    fn float(&self) -> Option<f32> {
        self.of(SPA_TYPE_Float).map(f32::from_ne_bytes)
    }

    fn int(&self) -> Option<i32> {
        self.of(SPA_TYPE_Int).map(i32::from_ne_bytes)
    }

    fn long(&self) -> Option<i64> {
        self.of(SPA_TYPE_Long).map(i64::from_ne_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pod as PipeWire writes it, from 32-bit words. A 64-bit number is
    /// two of them.
    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_ne_bytes()).collect()
    }

    const ONE: u32 = 0x3F80_0000; // 1.0

    /// Direction Input, quantum 1.0 to 1.0, rate 48 to 48, ns 0 to 0.
    #[rustfmt::skip]
    const POD: [u32; 46] = [
        176, 15, 0x4000B, 15,
        1, 0, 4, 3, 0, 0,
        2, 0, 4, 6, ONE, 0,
        3, 0, 4, 6, ONE, 0,
        4, 0, 4, 4, 48, 0,
        5, 0, 4, 4, 48, 0,
        6, 0, 8, 5, 0, 0,
        7, 0, 8, 5, 0, 0,
    ];

    fn changed(at: usize, to: u32) -> Vec<u8> {
        let mut pod = POD;
        pod[at] = to;
        bytes(&pod)
    }

    #[test]
    fn a_latency_pod_is_read() {
        let part = LatencyPart {
            quantum: 1.0,
            rate: 48,
            ns: 0,
        };
        let latency = read_latency(&bytes(&POD)).unwrap();
        assert_eq!(
            latency,
            Latency {
                input: true,
                min: part,
                max: part
            }
        );
        assert_eq!(latency.min.frames(128, 48_000), 176);
        let part = LatencyPart {
            quantum: 0.5,
            rate: 0,
            ns: 1_000_000,
        };
        assert_eq!(part.frames(256, 48_000), 176);

        // Each number lands in its own member.
        let mut pod = POD;
        for (at, to) in [
            (8, 1),
            (14, 0),
            (26, 7),
            (32, 9),
            (38, 11),
            (44, u32::MAX),
            (45, u32::MAX),
        ] {
            pod[at] = to;
        }
        let min = LatencyPart {
            quantum: 0.0,
            rate: 7,
            ns: 11,
        };
        let max = LatencyPart {
            quantum: 1.0,
            rate: 9,
            ns: -1,
        };
        let input = false;
        assert_eq!(
            read_latency(&bytes(&pod)),
            Some(Latency { input, min, max })
        );

        // A newer PipeWire's property, and what comes after the pod.
        let mut longer = changed(40, 99);
        longer.extend([0; 12]);
        let read = read_latency(&longer).unwrap();
        assert_eq!((read.min, read.max.rate), (latency.min, 48));
    }

    #[test]
    fn short_or_foreign_pods_are_none() {
        let pod = bytes(&POD);
        for n in 0..pod.len() {
            assert_eq!(read_latency(&pod[..n]), None, "{n} bytes");
        }
        assert_eq!(read_latency(&changed(1, 14)), None, "a struct");
        assert_eq!(read_latency(&changed(2, 0x40002)), None, "another object");
        assert_eq!(read_latency(&changed(4, 99)), None, "no direction");
        assert_eq!(read_latency(&changed(7, 6)), None, "a float direction");
        assert_eq!(read_latency(&changed(13, 4)), None, "an int quantum");
        assert_eq!(read_latency(&changed(36, 4)), None, "a short number");
        for past in [9, 16, u32::MAX - 7, u32::MAX] {
            assert_eq!(read_latency(&changed(42, past)), None, "{past} inside");
        }
        for size in [0, 7, 8, 175, 177, u32::MAX] {
            assert_eq!(read_latency(&changed(0, size)), None, "{size} in all");
        }
    }

    #[test]
    fn a_senseless_latency_is_a_number() {
        let frames = |quantum, rate, ns| LatencyPart { quantum, rate, ns }.frames(128, 48_000);
        assert_eq!(frames(f32::NAN, 1, 1), 0);
        assert_eq!(frames(-1.0, 100, 0), 0);
        assert_eq!(frames(1.0, -28, 0), 100, "a negative part is an offset");
        assert_eq!(frames(f32::INFINITY, 0, 0), u32::MAX);
        assert_eq!(frames(0.0, i32::MAX, i64::MAX), u32::MAX);
    }
}
