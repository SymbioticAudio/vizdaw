//! What the daemon's registry says: the devices, the one that is the default,
//! and which ports to link. The rules of choosing are here, with no PipeWire
//! under them.

use core_engine::backend::MAX_INPUT_CHANNELS;
use core_engine::devices::{InputDevice, pick_index};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// A change of the registry or of the `default` metadata.
#[derive(Debug, Clone)]
pub enum GraphEvent {
    /// A node, new or changed.
    Node {
        /// Its global ID.
        id: u32,
        /// Its properties.
        props: Props,
    },
    /// A port, new or changed.
    Port {
        /// Its global ID.
        id: u32,
        /// Its properties.
        props: Props,
    },
    /// The global with this ID is gone.
    Removed(u32),
    /// A property of the `default` metadata's subject 0.
    Default {
        /// Its key.
        key: String,
        /// Its value; `None`: not set any more.
        value: Option<String>,
    },
}

/// A global's properties.
pub type Props = BTreeMap<String, String>;

/// An audio device: a node of the session that plays, captures, or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceNode {
    /// Its global ID, which a later node may get.
    pub id: u32,
    /// `node.name`, the same each time the device is there.
    pub uid: String,
    /// What the user sees.
    pub name: String,
    /// The hardware it belongs to.
    pub device: Option<u32>,
    /// `priority.session`.
    pub priority: i32,
    /// The ports that take audio in, to play it, in order.
    pub inputs: Vec<PortInfo>,
    /// The ports that give captured audio out, in order.
    pub outputs: Vec<PortInfo>,
}

impl DeviceNode {
    /// Its name and stable ID, as the pickers and the settings have them.
    pub fn device(&self) -> InputDevice {
        InputDevice {
            name: self.name.clone(),
            uid: self.uid.clone(),
        }
    }
}

/// An audio port of a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    /// Its global ID, which a link names.
    pub id: u32,
    /// `port.id`: its place among the node's ports of its direction.
    pub index: u32,
    /// `audio.channel` ("" when it has none).
    pub channel: String,
}

impl PortInfo {
    /// The channel's name. One that only has a number is "Input 1" and so on.
    pub fn name(&self) -> String {
        if self.channel.is_empty() {
            return format!("Input {}", u64::from(self.index) + 1);
        }
        match self.channel.strip_prefix("AUX").map(str::parse::<u32>) {
            Some(Ok(n)) => format!("Input {}", u64::from(n) + 1),
            _ => self.channel.clone(),
        }
    }
}

/// The device `key` names, by `uid` or a unique `name`
/// ([`core_engine::devices::pick`]).
pub fn find<'a>(list: &'a [DeviceNode], key: &str) -> Option<&'a DeviceNode> {
    let devices: Vec<InputDevice> = list.iter().map(DeviceNode::device).collect();
    pick_index(&devices, key).and_then(|k| list.get(k))
}

const DEFAULT_SINK: &str = "default.audio.sink";
/// The `default` metadata's key for the session's default input.
pub const DEFAULT_SOURCE: &str = "default.audio.source";
const AUDIO_PORT: &str = "32 bit float mono audio";

/// Every node and port, and the default output's and input's names.
#[derive(Debug, Clone, Default)]
pub struct GraphModel {
    nodes: BTreeMap<u32, Props>,
    ports: BTreeMap<u32, Props>,
    default_sink: Option<String>,
    default_source: Option<String>,
}

impl GraphModel {
    /// Takes in one change.
    pub fn apply(&mut self, e: GraphEvent) {
        match e {
            GraphEvent::Node { id, props } => {
                self.nodes.insert(id, props);
            }
            GraphEvent::Port { id, props } => {
                self.ports.insert(id, props);
            }
            GraphEvent::Removed(id) => {
                self.ports.remove(&id);
                if self.nodes.remove(&id).is_some() {
                    self.ports.retain(|_, p| number(p, "node.id") != Some(id));
                }
            }
            GraphEvent::Default { key, value } if key == DEFAULT_SINK => {
                self.default_sink = value.as_deref().and_then(name_in);
            }
            GraphEvent::Default { key, value } if key == DEFAULT_SOURCE => {
                self.default_source = value.as_deref().and_then(name_in);
            }
            GraphEvent::Default { .. } => {}
        }
    }

    /// Every device that plays.
    pub fn outputs(&self) -> Vec<DeviceNode> {
        self.devices(&["Audio/Sink", "Audio/Duplex"])
    }

    /// Every device that captures.
    pub fn inputs(&self) -> Vec<DeviceNode> {
        self.devices(&["Audio/Source", "Audio/Source/Virtual", "Audio/Duplex"])
    }

    /// The session's default output, else the one that should be.
    pub fn default_output(&self) -> Option<DeviceNode> {
        let outputs = self.outputs();
        let named = self.default_sink.as_deref().and_then(|name| {
            let found = outputs.iter().find(|d| d.uid == name);
            found.cloned()
        });
        named.or_else(|| first_choice(outputs))
    }

    /// The input device `key` names, never another in its place. `None`
    /// ("Same as output, or system input"): the output's own input, that is
    /// itself or the first choice of its hardware, when it captures; else
    /// the session's default input when that captures (B-024); else the
    /// output's own as it is.
    pub fn input_for(&self, output: Option<&DeviceNode>, key: Option<&str>) -> Option<DeviceNode> {
        let inputs = self.inputs();
        if let Some(key) = key {
            return find(&inputs, key).cloned();
        }
        let output = output?;
        let own = self.own_input(output, &inputs);
        if own.as_ref().is_some_and(|d| !d.outputs.is_empty()) {
            return own;
        }
        let default = self.default_source.as_deref().and_then(|name| {
            let found = inputs.iter().find(|d| d.uid == name);
            found.filter(|d| !d.outputs.is_empty()).cloned()
        });
        default.or(own)
    }

    /// Whether the input followed with no device chosen for the output
    /// `output` (its `uid`), now `linked` (`None`: none), would come from
    /// another device (B-024 review I1). An output that is gone is
    /// `DeviceLost`'s, not this.
    pub fn input_moved(&self, output: &str, linked: Option<&str>) -> bool {
        let Some(out) = self.outputs().into_iter().find(|d| d.uid == output) else {
            return false;
        };
        let now = self.input_for(Some(&out), None);
        now.as_ref().map(|d| d.uid.as_str()) != linked
    }

    /// The output's own input: itself, or the first choice of its hardware.
    fn own_input(&self, output: &DeviceNode, inputs: &[DeviceNode]) -> Option<DeviceNode> {
        if let Some(itself) = inputs.iter().find(|d| d.id == output.id) {
            return Some(itself.clone());
        }
        output.device?;
        let same = inputs.iter().filter(|d| d.device == output.device);
        first_choice(same.cloned().collect())
    }

    /// The links to make for our node `me`, as pairs of an output and an
    /// input port: our left and right output to `out`'s front left and right
    /// (else its first two ports; one port gets both), and `input`'s ports to
    /// our inputs, in order.
    pub fn links(&self, me: u32, out: &DeviceNode, input: Option<&DeviceNode>) -> Vec<(u32, u32)> {
        let channel = |c: &str| out.inputs.iter().find(|p| p.channel == c);
        let pair = match (channel("FL"), channel("FR")) {
            (Some(left), Some(right)) => [Some(left), Some(right)],
            _ => [out.inputs.first(), out.inputs.get(1).or(out.inputs.first())],
        };
        let ours = self.ports(me, "out", true);
        let played = ours.iter().zip(pair.into_iter().flatten());
        let mut links: Vec<_> = played.map(|(our, port)| (our.id, port.id)).collect();
        if let Some(input) = input {
            let ours = self.ports(me, "in", true);
            let captured = input.outputs.iter().zip(&ours).take(MAX_INPUT_CHANNELS);
            links.extend(captured.map(|(port, our)| (port.id, our.id)));
        }
        links
    }

    fn devices(&self, classes: &[&str]) -> Vec<DeviceNode> {
        let text = |p: &Props, key: &str| p.get(key).filter(|v| !v.is_empty()).cloned();
        let of_class = self.nodes.iter().filter_map(|(id, p)| {
            let class = p.get("media.class")?;
            classes.contains(&class.as_str()).then_some((*id, p, class))
        });
        of_class
            .map(|(id, p, class)| {
                let uid = text(p, "node.name").unwrap_or_default();
                DeviceNode {
                    id,
                    name: text(p, "node.description")
                        .or_else(|| text(p, "node.nick"))
                        .unwrap_or_else(|| uid.clone()),
                    uid,
                    device: number(p, "device.id"),
                    priority: number(p, "priority.session").unwrap_or(0),
                    inputs: self.ports(id, "in", true),
                    // A null sink of class Duplex marks its capture ports as
                    // monitors too.
                    outputs: self.ports(id, "out", class != "Audio/Sink"),
                }
            })
            .collect()
    }

    /// The audio ports of `node` in one direction, in order.
    fn ports(&self, node: u32, direction: &str, monitors: bool) -> Vec<PortInfo> {
        let is = |p: &Props, key: &str, v: &str| p.get(key).is_some_and(|x| x == v);
        let mut ports: Vec<PortInfo> = self
            .ports
            .iter()
            .filter(|(_, p)| {
                number(p, "node.id") == Some(node)
                    && is(p, "port.direction", direction)
                    && (monitors || !is(p, "port.monitor", "true"))
                    && p.get("format.dsp").is_none_or(|f| f == AUDIO_PORT)
            })
            .map(|(id, p)| PortInfo {
                id: *id,
                index: number(p, "port.id").unwrap_or(u32::MAX),
                channel: p.get("audio.channel").cloned().unwrap_or_default(),
            })
            .collect();
        ports.sort_by_key(|p| (p.index, p.id));
        ports
    }
}

/// The device of the highest priority, then of the lowest name.
fn first_choice(list: Vec<DeviceNode>) -> Option<DeviceNode> {
    list.into_iter()
        .min_by(|a, b| (Reverse(a.priority), &a.uid).cmp(&(Reverse(b.priority), &b.uid)))
}

fn number<T: std::str::FromStr>(p: &Props, key: &str) -> Option<T> {
    p.get(key)?.parse().ok()
}

/// The name in a default's value, `{"name":"…"}`.
fn name_in(value: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(value).ok()?;
    Some(value.get("name")?.as_str()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(list: &[(&str, &str)]) -> Props {
        list.iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    fn node(g: &mut GraphModel, id: u32, class: &str, name: &str, more: &[(&str, &str)]) {
        let mut p = props(&[("media.class", class), ("node.name", name)]);
        p.extend(props(more));
        g.apply(GraphEvent::Node { id, props: p });
    }

    /// A port of `node`: its number, whether data goes in, and its channel.
    fn port(g: &mut GraphModel, id: u32, node: u32, index: u32, way: &str, channel: &str) {
        let (node, index) = (node.to_string(), index.to_string());
        g.apply(GraphEvent::Port {
            id,
            props: props(&[
                ("node.id", &node),
                ("port.id", &index),
                ("port.direction", way),
                ("audio.channel", channel),
            ]),
        });
    }

    fn default_sink(g: &mut GraphModel, value: Option<&str>) {
        g.apply(GraphEvent::Default {
            key: "default.audio.sink".into(),
            value: value.map(Into::into),
        });
    }

    fn names(list: &[DeviceNode]) -> Vec<&str> {
        list.iter().map(|d| d.uid.as_str()).collect()
    }

    /// A codec (device 41) and a second card (43) with both ways, and a
    /// screen (42) that only plays.
    fn desktop() -> GraphModel {
        let mut g = GraphModel::default();
        for (id, class, name, device, priority) in [
            (50, "Audio/Sink", "screen.out", "42", "700"),
            (51, "Audio/Source", "card.in", "43", "2009"),
            (52, "Audio/Source", "codec.in", "41", "1500"),
            (53, "Audio/Sink", "codec.out", "41", "1009"),
            (54, "Audio/Sink", "card.out", "43", "900"),
            (55, "Audio/Source/Virtual", "effect.in", "", "3000"),
            (56, "Stream/Output/Audio", "player", "", ""),
            (57, "Video/Source", "camera", "43", ""),
        ] {
            node(
                &mut g,
                id,
                class,
                name,
                &[("device.id", device), ("priority.session", priority)],
            );
        }
        g
    }

    #[test]
    fn the_devices_are_the_audio_nodes() {
        let mut g = desktop();
        assert_eq!(names(&g.outputs()), ["screen.out", "codec.out", "card.out"]);
        assert_eq!(names(&g.inputs()), ["card.in", "codec.in", "effect.in"]);
        node(&mut g, 60, "Audio/Duplex", "both", &[]);
        assert_eq!(names(&g.outputs()).last(), Some(&"both"));
        assert_eq!(names(&g.inputs()).last(), Some(&"both"));

        let name = |more: &[(&str, &str)]| {
            let mut g = GraphModel::default();
            node(&mut g, 1, "Audio/Sink", "n", more);
            g.outputs()[0].name.clone()
        };
        assert_eq!(name(&[("node.description", "D"), ("node.nick", "N")]), "D");
        assert_eq!(name(&[("node.description", ""), ("node.nick", "N")]), "N");
        assert_eq!(name(&[]), "n");
    }

    #[test]
    fn a_sinks_monitor_is_no_input() {
        let mut g = GraphModel::default();
        let monitor = |id: u32, node: &str| GraphEvent::Port {
            id,
            props: props(&[
                ("node.id", node),
                ("port.id", "0"),
                ("port.direction", "out"),
                ("port.monitor", "true"),
                ("audio.channel", "FL"),
            ]),
        };
        node(&mut g, 1, "Audio/Sink", "sink", &[]);
        g.apply(monitor(2, "1"));
        assert_eq!(g.outputs()[0].outputs, []);
        // A null sink of class Duplex marks its capture ports so too.
        node(&mut g, 3, "Audio/Duplex", "duplex", &[]);
        g.apply(monitor(4, "3"));
        assert_eq!(g.inputs()[0].outputs.len(), 1);
        // Control and MIDI ports carry no audio.
        g.apply(GraphEvent::Port {
            id: 5,
            props: props(&[
                ("node.id", "1"),
                ("port.id", "0"),
                ("port.direction", "in"),
                ("format.dsp", "8 bit raw midi"),
            ]),
        });
        assert_eq!(g.outputs()[0].inputs, []);
    }

    #[test]
    fn without_a_default_input_it_is_the_same_hardware() {
        let mut g = desktop();
        let find =
            |g: &GraphModel, uid: &str| g.outputs().into_iter().find(|d| d.uid == uid).unwrap();
        let own = |g: &GraphModel, uid: &str| g.input_for(Some(&find(g, uid)), None).map(|d| d.uid);
        assert_eq!(own(&g, "codec.out").as_deref(), Some("codec.in"));
        assert_eq!(own(&g, "card.out").as_deref(), Some("card.in"));
        assert_eq!(own(&g, "screen.out"), None);
        assert_eq!(g.input_for(None, None), None);

        // The highest priority, then the lowest name.
        for (id, name, priority) in [(60, "b.in", "1600"), (61, "a.in", "1600")] {
            node(
                &mut g,
                id,
                "Audio/Source",
                name,
                &[("device.id", "41"), ("priority.session", priority)],
            );
        }
        assert_eq!(own(&g, "codec.out").as_deref(), Some("a.in"));

        // A Duplex node is its own input. A sink of no device has none, not
        // even that of another node of no device.
        node(&mut g, 62, "Audio/Duplex", "duplex", &[("device.id", "41")]);
        assert_eq!(own(&g, "duplex").as_deref(), Some("duplex"));
        node(&mut g, 63, "Audio/Sink", "virtual.out", &[]);
        assert_eq!(own(&g, "virtual.out"), None);
    }

    /// B-024 review I1: while input with no device chosen is linked, a
    /// change of the default input moves it only when it now resolves to
    /// another device: a screen's input follows the default, and back to
    /// none; a codec that captures keeps its own.
    #[test]
    fn a_default_input_change_moves_only_a_followed_input_that_resolves_elsewhere() {
        let mut g = desktop();
        port(&mut g, 70, 51, 0, "out", "FL");
        port(&mut g, 71, 52, 0, "out", "FL");
        node(&mut g, 72, "Audio/Source", "usb.in", &[("device.id", "44")]);
        port(&mut g, 73, 72, 0, "out", "MONO");
        let source = |g: &mut GraphModel, name: Option<&str>| {
            g.apply(GraphEvent::Default {
                key: DEFAULT_SOURCE.into(),
                value: name.map(|n| format!(r#"{{"name":"{n}"}}"#)),
            })
        };
        source(&mut g, Some("card.in"));
        assert!(!g.input_moved("screen.out", Some("card.in")), "unchanged");
        source(&mut g, Some("usb.in"));
        assert!(g.input_moved("screen.out", Some("card.in")), "a new mic");
        let screen = g.outputs().into_iter().find(|d| d.uid == "screen.out");
        let now = g.input_for(screen.as_ref(), None).map(|d| d.uid);
        assert_eq!(now.as_deref(), Some("usb.in"), "reopens with it");
        assert!(!g.input_moved("codec.out", Some("codec.in")), "its own");
        // Linked with none (the default was gone); a default appears.
        assert!(g.input_moved("screen.out", None));
        source(&mut g, None);
        assert!(!g.input_moved("screen.out", None));
        // An output that is gone is a lost device, not a move.
        assert!(!g.input_moved("gone.out", None));
    }

    /// B-024 (owner's ruling: output first): an output whose hardware
    /// captures records its own input whatever the session's default
    /// input is, so an interface's users see no change.
    #[test]
    fn no_input_chosen_an_output_that_captures_records_its_own() {
        let mut g = desktop();
        port(&mut g, 70, 51, 0, "out", "FL");
        port(&mut g, 71, 52, 0, "out", "FL");
        g.apply(GraphEvent::Default {
            key: "default.audio.source".into(),
            value: Some(r#"{"name":"card.in"}"#.into()),
        });
        let codec = g.outputs().into_iter().find(|d| d.uid == "codec.out");
        let own = g.input_for(codec.as_ref(), None).map(|d| d.uid);
        assert_eq!(own.as_deref(), Some("codec.in"));
    }

    /// B-024: with no input chosen, the output's own input records when it
    /// captures; the session's default input only when it does not (a
    /// screen that only plays then has the default's input).
    #[test]
    fn no_input_chosen_is_the_outputs_then_the_default_input() {
        let mut g = desktop();
        port(&mut g, 70, 51, 0, "out", "FL");
        port(&mut g, 71, 52, 0, "out", "FL");
        let find =
            |g: &GraphModel, uid: &str| g.outputs().into_iter().find(|d| d.uid == uid).unwrap();
        let own = |g: &GraphModel, uid: &str| g.input_for(Some(&find(g, uid)), None).map(|d| d.uid);
        let source = |g: &mut GraphModel, value: Option<&str>| {
            g.apply(GraphEvent::Default {
                key: "default.audio.source".into(),
                value: value.map(Into::into),
            })
        };
        source(&mut g, Some(r#"{"name":"card.in"}"#));
        assert_eq!(own(&g, "screen.out").as_deref(), Some("card.in"));
        // A chosen device is still that device.
        let codec = find(&g, "codec.out");
        let chosen = g.input_for(Some(&codec), Some("codec.in")).map(|d| d.uid);
        assert_eq!(chosen.as_deref(), Some("codec.in"));
        // A default that is gone, captures nothing, or is not set: as before.
        source(&mut g, Some(r#"{"name":"gone.in"}"#));
        assert_eq!(own(&g, "screen.out"), None, "a default that is gone");
        assert_eq!(own(&g, "codec.out").as_deref(), Some("codec.in"));
        source(&mut g, Some(r#"{"name":"effect.in"}"#));
        assert_eq!(
            own(&g, "codec.out").as_deref(),
            Some("codec.in"),
            "no ports"
        );
        assert_eq!(own(&g, "screen.out"), None, "no ports");
        source(&mut g, None);
        assert_eq!(own(&g, "codec.out").as_deref(), Some("codec.in"));
        assert_eq!(own(&g, "screen.out"), None);
        assert_eq!(g.input_for(None, None), None);
    }

    #[test]
    fn a_saved_device_is_found_by_node_name_or_a_unique_description() {
        let mut g = GraphModel::default();
        for (id, name, text) in [(1, "usb.1", "Mic"), (2, "usb.2", "Mic"), (3, "pci", "Line")] {
            node(
                &mut g,
                id,
                "Audio/Source",
                name,
                &[("node.description", text)],
            );
        }
        let by = |key| g.input_for(None, Some(key)).map(|d| d.id);
        assert_eq!(by("usb.2"), Some(2));
        assert_eq!(by("Line"), Some(3));
        assert_eq!(by("Mic"), None, "two devices have that name");
        assert_eq!(
            find(&g.inputs(), "usb.1").map(DeviceNode::device),
            Some(InputDevice {
                name: "Mic".into(),
                uid: "usb.1".into()
            })
        );
    }

    #[test]
    fn a_missing_chosen_input_is_not_replaced() {
        let g = desktop();
        let out = g.default_output();
        assert!(g.input_for(out.as_ref(), None).is_some());
        for key in ["unplugged", ""] {
            assert_eq!(g.input_for(out.as_ref(), Some(key)), None);
        }
    }

    #[test]
    fn links_go_to_front_left_and_right() {
        const ME: u32 = 9;
        let mut g = GraphModel::default();
        // Our own ports, the right one announced first.
        port(&mut g, 12, ME, 1, "out", "");
        port(&mut g, 13, ME, 0, "out", "");
        for k in 0..3 {
            port(&mut g, 20 - k, ME, k, "in", "");
        }
        node(&mut g, 30, "Audio/Sink", "surround", &[]);
        for (k, channel) in ["RL", "RR", "FL", "FR", "FC", "LFE"].iter().enumerate() {
            port(&mut g, 31 + k as u32, 30, k as u32, "in", channel);
        }
        node(&mut g, 40, "Audio/Sink", "mono", &[]);
        port(&mut g, 41, 40, 0, "in", "MONO");
        node(&mut g, 50, "Audio/Sink", "pro", &[]);
        for (id, k) in [(53, 0), (52, 1), (51, 2)] {
            port(&mut g, id, 50, k, "in", &format!("AUX{k}"));
        }
        node(&mut g, 60, "Audio/Sink", "left", &[]);
        port(&mut g, 61, 60, 0, "in", "FC");
        port(&mut g, 62, 60, 1, "in", "FL");
        node(&mut g, 70, "Audio/Sink", "asleep", &[]);

        let sink = |uid: &str| g.outputs().into_iter().find(|d| d.uid == uid).unwrap();
        let links = |uid: &str| g.links(ME, &sink(uid), None);
        assert_eq!(links("surround"), [(13, 33), (12, 34)]);
        assert_eq!(links("mono"), [(13, 41), (12, 41)]);
        assert_eq!(links("pro"), [(13, 53), (12, 52)]);
        assert_eq!(links("left"), [(13, 61), (12, 62)], "no FR: the first two");
        assert_eq!(links("asleep"), []);

        // Input ports out of order by ID are linked by `port.id`; what has
        // no partner isn't linked.
        node(&mut g, 80, "Audio/Source", "mic", &[]);
        port(&mut g, 81, 80, 1, "out", "AUX1");
        port(&mut g, 82, 80, 0, "out", "AUX0");
        let mic = g.inputs().into_iter().find(|d| d.uid == "mic").unwrap();
        let mono = g.outputs().into_iter().find(|d| d.uid == "mono").unwrap();
        assert_eq!(
            g.links(ME, &mono, Some(&mic)),
            [(13, 41), (12, 41), (82, 20), (81, 19)]
        );
    }

    #[test]
    fn at_most_the_renderers_inputs_are_linked() {
        let mut g = GraphModel::default();
        node(&mut g, 1, "Audio/Duplex", "big", &[]);
        for k in 0..70 {
            port(&mut g, 100 + k, 9, k, "in", "");
            port(&mut g, 200 + k, 1, k, "out", "");
        }
        let big = g.inputs().remove(0);
        assert_eq!(g.links(9, &big, Some(&big)).len(), MAX_INPUT_CHANNELS);
    }

    #[test]
    fn channels_have_names() {
        let name = |channel: &str, index| {
            PortInfo {
                id: 1,
                index,
                channel: channel.into(),
            }
            .name()
        };
        assert_eq!(name("FL", 0), "FL");
        assert_eq!(name("AUX0", 0), "Input 1");
        assert_eq!(name("AUX11", 11), "Input 12");
        assert_eq!(name("", 2), "Input 3");
        assert_eq!(name("AUXILIARY", 2), "AUXILIARY");
    }

    #[test]
    fn the_default_follows_the_metadata_then_the_priority() {
        let mut g = desktop();
        let uid = |g: &GraphModel| g.default_output().map(|d| d.uid);
        assert_eq!(uid(&g).as_deref(), Some("codec.out"), "the priority");
        default_sink(&mut g, Some(r#"{"name":"screen.out"}"#));
        assert_eq!(uid(&g).as_deref(), Some("screen.out"));
        // What the user would like is not what is.
        g.apply(GraphEvent::Default {
            key: "default.configured.audio.sink".into(),
            value: Some(r#"{"name":"card.out"}"#.into()),
        });
        assert_eq!(uid(&g).as_deref(), Some("screen.out"));
        g.apply(GraphEvent::Removed(50));
        assert_eq!(uid(&g).as_deref(), Some("codec.out"), "it is gone");

        default_sink(&mut g, Some(r#"{ "name": "card.out" }"#));
        assert_eq!(uid(&g).as_deref(), Some("card.out"));
        default_sink(&mut g, None);
        assert_eq!(uid(&g).as_deref(), Some("codec.out"), "none is set");
        for bad in ["", "card.out", "{}", r#"{"name":7}"#, "[]"] {
            default_sink(&mut g, Some(bad));
            assert_eq!(uid(&g).as_deref(), Some("codec.out"), "{bad}");
        }
        assert_eq!(uid(&GraphModel::default()), None);
    }

    #[test]
    fn a_removed_node_takes_its_ports_along() {
        let mut g = GraphModel::default();
        node(&mut g, 1, "Audio/Sink", "old", &[]);
        port(&mut g, 2, 1, 0, "in", "FL");
        port(&mut g, 3, 1, 1, "in", "FR");
        g.apply(GraphEvent::Removed(3));
        assert_eq!(g.outputs()[0].inputs.len(), 1);
        g.apply(GraphEvent::Removed(1));
        // PipeWire gives numbers out again.
        node(&mut g, 1, "Audio/Sink", "new", &[]);
        assert_eq!(g.outputs()[0].inputs, []);
    }
}
