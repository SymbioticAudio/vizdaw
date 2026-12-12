//! The endpoints Windows lists and the rules for choosing one, with no COM:
//! the backend fills a [`Devices`] from the system and asks it.

use core_engine::backend::{BackendEvent, MAX_INPUT_CHANNELS};
use core_engine::devices::InputDevice;
use core_engine::error::BackendError;

/// The speakers a channel mask names, in bit order.
const SPEAKERS: [&str; 18] = [
    "FL", "FR", "FC", "LFE", "BL", "BR", "FLC", "FRC", "BC", "SL", "SR", "TC", "TFL", "TFC", "TFR",
    "TBL", "TBC", "TBR",
];

/// Which way an endpoint's sound goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// A speaker or a headphone: sound out.
    Render,
    /// A microphone or a line in: sound in.
    Capture,
}

/// One audio endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// Windows' endpoint id: persistent.
    pub id: String,
    /// The name Windows shows.
    pub name: String,
    /// Which way it goes.
    pub flow: Flow,
    /// The channels of its mix format.
    pub channels: u32,
    /// The speakers of its mix format (`dwChannelMask`).
    pub channel_mask: u32,
    /// Plugged in and enabled.
    pub active: bool,
}

/// The endpoints, and which of them are the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    /// Every endpoint Windows listed, in its order.
    pub endpoints: Vec<Endpoint>,
    /// The default render endpoint's id.
    pub default_render: Option<String>,
    /// The default capture endpoint's id.
    pub default_capture: Option<String>,
}

/// The names to show: a repeated name gets " (2)", " (3)", … in order.
pub fn shown_names(names: &[&str]) -> Vec<String> {
    let mut seen: Vec<(&str, u32)> = Vec::new();
    names
        .iter()
        .map(|name| {
            let n = match seen.iter_mut().find(|(seen, _)| seen == name) {
                Some((_, n)) => {
                    *n += 1;
                    *n
                }
                None => {
                    seen.push((name, 1));
                    1
                }
            };
            if n == 1 {
                (*name).to_string()
            } else {
                format!("{name} ({n})")
            }
        })
        .collect()
}

/// The names of an input's channels: the mask's speakers in bit order, then
/// `AUX<n>` for the channels beyond them.
pub fn channel_names(mask: u32, channels: u32) -> Vec<String> {
    let total = (channels as usize).min(MAX_INPUT_CHANNELS);
    let mut names: Vec<String> = SPEAKERS
        .iter()
        .enumerate()
        .filter(|(bit, _)| mask & (1 << bit) != 0)
        .map(|(_, name)| (*name).to_string())
        .collect();
    names.truncate(total);
    let named = names.len();
    names.extend((named..total).map(|n| format!("AUX{n}")));
    names
}

impl Devices {
    /// The active endpoints of `flow` with the names to show.
    fn listed(&self, flow: Flow) -> Vec<(&Endpoint, String)> {
        let active: Vec<&Endpoint> = self
            .endpoints
            .iter()
            .filter(|e| e.flow == flow && e.active)
            .collect();
        let names: Vec<&str> = active.iter().map(|e| e.name.as_str()).collect();
        active.into_iter().zip(shown_names(&names)).collect()
    }

    fn devices(&self, flow: Flow) -> Vec<InputDevice> {
        self.listed(flow)
            .into_iter()
            .map(|(e, name)| InputDevice {
                name,
                uid: e.id.clone(),
            })
            .collect()
    }

    /// The active outputs, to list.
    pub fn outputs(&self) -> Vec<InputDevice> {
        self.devices(Flow::Render)
    }

    /// The active inputs, to list.
    pub fn inputs(&self) -> Vec<InputDevice> {
        self.devices(Flow::Capture)
    }

    /// The endpoint of `flow` that `key` names: its id, else a shown name
    /// that only one endpoint has.
    fn find(&self, flow: Flow, key: &str) -> Option<&Endpoint> {
        let listed = self.listed(flow);
        if let Some((e, _)) = listed.iter().find(|(e, _)| e.id == key) {
            return Some(e);
        }
        listed
            .iter()
            .find(|(e, shown)| {
                // A name that two endpoints share names neither of them.
                let shared = listed.iter().filter(|(o, _)| o.name == e.name).count() > 1;
                shown == key && !(shared && *shown == e.name)
            })
            .map(|(e, _)| *e)
    }

    fn default_of(&self, flow: Flow) -> Option<&Endpoint> {
        let id = match flow {
            Flow::Render => self.default_render.as_deref(),
            Flow::Capture => self.default_capture.as_deref(),
        }?;
        self.endpoints
            .iter()
            .find(|e| e.flow == flow && e.active && e.id == id)
    }

    /// The output `key` names; `None` is the default output.
    pub fn pick_output(&self, key: Option<&str>) -> Result<&Endpoint, BackendError> {
        match key {
            None => self.default_of(Flow::Render),
            Some(key) => self.find(Flow::Render, key),
        }
        .ok_or(BackendError::NoDevice)
    }

    /// The input `key` names; `None` is the default input, if there is one.
    pub fn pick_input(&self, key: Option<&str>) -> Result<Option<&Endpoint>, BackendError> {
        match key {
            None => Ok(self.default_of(Flow::Capture)),
            Some(key) => self
                .find(Flow::Capture, key)
                .map(Some)
                .ok_or(BackendError::NoDevice),
        }
    }

    /// What `hal::input_channels_of` answers: the channel count and names of
    /// the device `key` names (`None`: the default input). An output gives
    /// no channels; an unknown key gives nothing.
    pub fn channels_of(&self, key: Option<&str>) -> Option<(u32, Vec<String>)> {
        let input = |e: &Endpoint| (e.channels, channel_names(e.channel_mask, e.channels));
        let Some(key) = key else {
            return self.default_of(Flow::Capture).map(input);
        };
        if let Some(e) = self.find(Flow::Capture, key) {
            return Some(input(e));
        }
        self.find(Flow::Render, key).map(|_| (0, Vec::new()))
    }
}

/// Something Windows told us about the endpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// The default endpoint of a flow changed.
    DefaultChanged(Flow),
    /// An endpoint became active or not.
    StateChanged {
        /// The endpoint.
        id: String,
        /// Whether it is active now.
        active: bool,
    },
    /// An endpoint was removed.
    Removed(String),
}

/// What the open stream follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Following {
    /// The open output's id.
    pub output_id: String,
    /// The open input's id.
    pub input_id: Option<String>,
    /// The output is the default one, not a chosen one.
    pub follows_default: bool,
}

/// What the app should hear of `n`, if anything.
pub fn event_for(n: &Notice, f: &Following) -> Option<BackendEvent> {
    let open = |id: &str| id == f.output_id || f.input_id.as_deref() == Some(id);
    match n {
        Notice::DefaultChanged(Flow::Render) if f.follows_default => {
            Some(BackendEvent::DefaultDeviceChanged)
        }
        Notice::StateChanged { id, active: false } | Notice::Removed(id) if open(id) => {
            Some(BackendEvent::DeviceLost)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(id: &str, name: &str, flow: Flow, active: bool) -> Endpoint {
        Endpoint {
            id: id.into(),
            name: name.into(),
            flow,
            channels: 2,
            channel_mask: 0x3,
            active,
        }
    }

    fn devices() -> Devices {
        Devices {
            endpoints: vec![
                ep("r1", "Speakers", Flow::Render, true),
                ep("r2", "Speakers", Flow::Render, true),
                ep("r3", "Headphones", Flow::Render, true),
                ep("c1", "Microphone", Flow::Capture, true),
            ],
            default_render: Some("r3".into()),
            default_capture: Some("c1".into()),
        }
    }

    #[test]
    fn picking_follows_the_default_then_id_then_unique_name() {
        let d = devices();
        assert_eq!(d.pick_output(None).unwrap().id, "r3");
        assert_eq!(d.pick_output(Some("r2")).unwrap().id, "r2");
        assert_eq!(d.pick_output(Some("Headphones")).unwrap().id, "r3");
        assert_eq!(d.pick_output(Some("Speakers")), Err(BackendError::NoDevice));
        assert_eq!(d.pick_output(Some("Speakers (2)")).unwrap().id, "r2");
        // An id beats a name.
        let mut d = devices();
        d.endpoints
            .push(ep("Headphones", "Other", Flow::Render, true));
        assert_eq!(d.pick_output(Some("Headphones")).unwrap().name, "Other");
        assert_eq!(d.pick_input(None).unwrap().unwrap().id, "c1");
        assert_eq!(d.pick_input(Some("nope")), Err(BackendError::NoDevice));
        d.default_capture = None;
        assert_eq!(d.pick_input(None), Ok(None));
    }

    #[test]
    fn an_inactive_endpoint_is_neither_listed_nor_picked() {
        let mut d = devices();
        d.endpoints.push(ep("r4", "Dock", Flow::Render, false));
        assert!(d.outputs().iter().all(|o| o.uid != "r4"));
        assert_eq!(d.outputs().len(), 3);
        assert_eq!(d.pick_output(Some("r4")), Err(BackendError::NoDevice));
        assert_eq!(d.pick_output(Some("Dock")), Err(BackendError::NoDevice));
        d.default_render = Some("r4".into());
        assert_eq!(d.pick_output(None), Err(BackendError::NoDevice));
        assert_eq!(d.inputs().len(), 1);
    }

    #[test]
    fn shown_names_number_the_repeats() {
        assert_eq!(
            shown_names(&["A", "B", "A", "A"]),
            ["A", "B", "A (2)", "A (3)"]
        );
    }

    #[test]
    fn channels_of_answers_for_inputs_outputs_and_strangers() {
        let d = devices();
        assert_eq!(
            d.channels_of(None),
            Some((2, vec!["FL".to_string(), "FR".to_string()]))
        );
        assert_eq!(d.channels_of(Some("c1")).map(|c| c.0), Some(2));
        assert_eq!(d.channels_of(Some("r1")), Some((0, vec![])));
        assert_eq!(d.channels_of(Some("nope")), None);
    }

    #[test]
    fn channel_names_follow_the_mask() {
        assert_eq!(channel_names(0x3, 2), ["FL", "FR"]);
        assert_eq!(channel_names(0x3, 4), ["FL", "FR", "AUX2", "AUX3"]);
        assert_eq!(channel_names(0, 1), ["AUX0"]);
        assert_eq!(channel_names(0x3f, 2), ["FL", "FR"]);
        assert_eq!(channel_names(0, 100).len(), MAX_INPUT_CHANNELS);
    }

    fn following(follows_default: bool) -> Following {
        Following {
            output_id: "out".into(),
            input_id: Some("in".into()),
            follows_default,
        }
    }

    #[test]
    fn a_default_change_while_following_reopens_once() {
        let change = Notice::DefaultChanged(Flow::Render);
        assert_eq!(
            event_for(&change, &following(true)),
            Some(BackendEvent::DefaultDeviceChanged)
        );
        assert_eq!(event_for(&change, &following(false)), None);
        let capture = Notice::DefaultChanged(Flow::Capture);
        assert_eq!(event_for(&capture, &following(true)), None);
    }

    #[test]
    fn unplugging_the_open_device_is_lost() {
        let gone = |id: &str| Notice::StateChanged {
            id: id.into(),
            active: false,
        };
        let f = following(false);
        assert_eq!(event_for(&gone("out"), &f), Some(BackendEvent::DeviceLost));
        let removed = Notice::Removed("in".into());
        assert_eq!(event_for(&removed, &f), Some(BackendEvent::DeviceLost));
        assert_eq!(event_for(&gone("other"), &f), None);
        let back = Notice::StateChanged {
            id: "out".into(),
            active: true,
        };
        assert_eq!(event_for(&back, &f), None);
    }
}
