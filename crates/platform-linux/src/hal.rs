//! The devices, by `platform_macos::hal`'s names, read from a short
//! connection of their own, and why there is no live audio when there is
//! none.

use crate::pipewire::client::{Connection, NOT_RUNNING};
use crate::pipewire::ffi::{self, Lib};
use crate::pipewire::graph::{GraphModel, find};
use core_engine::backend::MAX_INPUT_CHANNELS;
use core_engine::devices::InputDevice;
use core_engine::error::BackendError;
use std::time::{Duration, Instant};

pub use crate::pipewire::backend::PipeWireBackend;

/// How long a reading may take.
const LIMIT: Duration = Duration::from_secs(1);

/// The registry now; `None` without a daemon.
fn graph() -> Option<GraphModel> {
    let conn = Connection::connect(Instant::now() + LIMIT).ok()?;
    let graph = conn.lock().with_state(|s| s.graph.clone());
    Some(graph)
}

/// Names of every device that plays.
pub fn output_devices() -> Vec<String> {
    let outputs = graph().map(|g| g.outputs()).unwrap_or_default();
    outputs.into_iter().map(|d| d.name).collect()
}

/// Names of every device that captures.
pub fn input_devices() -> Vec<String> {
    input_device_list().into_iter().map(|d| d.name).collect()
}

/// Every device that captures, with its stable ID (`node.name`).
pub fn input_device_list() -> Vec<InputDevice> {
    let inputs = graph().map(|g| g.inputs()).unwrap_or_default();
    inputs.iter().map(|d| d.device()).collect()
}

/// The input channels of the device `key` names (by `node.name` or a
/// unique name; `None`: the output's own, else the default input, see
/// `GraphModel::input_for`) and one name per channel, as an open would give
/// them. `None` for a device not there.
pub fn input_channels_of(key: Option<&str>) -> Option<(u32, Vec<String>)> {
    channels_of(&graph()?, key)
}

/// `input_channels_of` in `graph`.
fn channels_of(graph: &GraphModel, key: Option<&str>) -> Option<(u32, Vec<String>)> {
    let input = match key {
        None => graph.input_for(Some(&graph.default_output()?), None),
        Some(key) => match graph.input_for(None, Some(key)) {
            Some(input) => Some(input),
            // A device that only plays has no channels to give.
            None => {
                find(&graph.outputs(), key)?;
                None
            }
        },
    };
    let ports = input.map(|i| i.outputs).unwrap_or_default();
    let names: Vec<String> = ports
        .iter()
        .take(MAX_INPUT_CHANNELS)
        .map(|p| p.name())
        .collect();
    Some((names.len() as u32, names))
}

/// Why there is no live audio now, in the words the user is shown; `None`:
/// there is.
pub fn unavailable() -> Option<String> {
    unavailable_with(ffi::lib())
}

/// `unavailable` with this library.
fn unavailable_with(lib: Result<&'static Lib, &'static str>) -> Option<String> {
    match Connection::connect_to(lib, Instant::now() + LIMIT) {
        Ok(_) => None,
        Err(BackendError::Unavailable(why)) => Some(why),
        Err(_) => Some(NOT_RUNNING.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipewire::graph::{GraphEvent, Props};

    fn props(items: &[(&str, &str)]) -> Props {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn node(g: &mut GraphModel, id: u32, name: &str, class: &str, device: Option<&str>) {
        let mut p = props(&[
            ("media.class", class),
            ("node.name", name),
            ("node.description", &name.to_uppercase()),
        ]);
        if let Some(d) = device {
            p.insert("device.id".into(), d.into());
        }
        g.apply(GraphEvent::Node { id, props: p });
    }

    fn port(g: &mut GraphModel, id: u32, node: u32, dir: &str, index: u32, channel: &str) {
        let p = props(&[
            ("node.id", &node.to_string()),
            ("port.direction", dir),
            ("port.id", &index.to_string()),
            ("audio.channel", channel),
        ]);
        g.apply(GraphEvent::Port { id, props: p });
    }

    /// A codec that plays and captures (device 41), and HDMI that only plays.
    fn box_like() -> GraphModel {
        let mut g = GraphModel::default();
        node(&mut g, 10, "codec.out", "Audio/Sink", Some("41"));
        port(&mut g, 11, 10, "in", 0, "FL");
        port(&mut g, 12, 10, "in", 1, "FR");
        node(&mut g, 20, "codec.in", "Audio/Source", Some("41"));
        port(&mut g, 21, 20, "out", 0, "FL");
        port(&mut g, 22, 20, "out", 1, "FR");
        node(&mut g, 30, "hdmi.out", "Audio/Sink", Some("42"));
        port(&mut g, 31, 30, "in", 0, "FL");
        port(&mut g, 32, 30, "in", 1, "FR");
        g
    }

    #[test]
    fn unavailable_names_the_library() {
        assert_eq!(
            unavailable_with(Err(ffi::NO_LIBRARY)),
            Some(ffi::NO_LIBRARY.to_owned())
        );
        assert_eq!(
            unavailable_with(Err(ffi::TOO_OLD)),
            Some(ffi::TOO_OLD.to_owned())
        );
        if cfg!(target_os = "macos") {
            assert_eq!(unavailable(), Some(ffi::NO_LIBRARY.to_owned()));
            assert!(output_devices().is_empty() && input_device_list().is_empty());
            assert_eq!(input_channels_of(None), None);
        }
    }

    #[test]
    fn the_channels_are_the_inputs_ports() {
        let mut g = box_like();
        let both = Some((2, vec!["FL".to_owned(), "FR".to_owned()]));
        assert_eq!(channels_of(&g, Some("codec.in")), both);
        assert_eq!(channels_of(&g, Some("CODEC.IN")), both, "by description");
        assert_eq!(channels_of(&g, Some("hdmi.out")), Some((0, vec![])));
        assert_eq!(channels_of(&g, Some("gone")), None);
        // The default output: the metadata's, then its own input.
        let default = |name: &str| GraphEvent::Default {
            key: "default.audio.sink".into(),
            value: Some(format!("{{\"name\":\"{name}\"}}")),
        };
        g.apply(default("codec.out"));
        assert_eq!(channels_of(&g, None), both);
        g.apply(default("hdmi.out"));
        assert_eq!(channels_of(&g, None), Some((0, vec![])));
        assert_eq!(channels_of(&GraphModel::default(), None), None);
    }
}
