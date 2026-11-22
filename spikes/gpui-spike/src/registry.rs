//! Elements the spike exposes to the control channel's `ui.tree` and
//! `ui.click` (spec §7 check 3). Views record what they draw each frame;
//! IDs follow the control channel's rule (`core_control::element`).
use core_control::{ControlError, ErrorCode};
use gpui::{Bounds, Pixels};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub id: String,
    pub path: Vec<u32>,
    pub role: String,
    pub label: String,
    pub bounds: Bounds<Pixels>,
    pub enabled: bool,
}

#[derive(Debug, Default, Clone)]
pub struct Registry {
    elements: Vec<Element>,
}

impl Registry {
    pub fn clear(&mut self) {
        self.elements.clear();
    }

    pub fn record(
        &mut self,
        path: &[u32],
        role: &str,
        label: &str,
        bounds: Bounds<Pixels>,
        enabled: bool,
    ) {
        self.elements.push(Element {
            id: core_control::element::element_id(path, role, label),
            path: path.to_vec(),
            role: role.to_owned(),
            label: label.to_owned(),
            bounds,
            enabled,
        });
    }

    /// The `ui.tree` reply body (flat: every node is a child of the window).
    pub fn tree(&self) -> Value {
        let nodes: Vec<Value> = self
            .elements
            .iter()
            .map(|e| {
                let mut n = json!({
                    "id": e.id,
                    "role": e.role,
                    "label": e.label,
                    "frame": {
                        "x": f32::from(e.bounds.origin.x),
                        "y": f32::from(e.bounds.origin.y),
                        "width": f32::from(e.bounds.size.width),
                        "height": f32::from(e.bounds.size.height),
                    },
                    "enabled": e.enabled,
                });
                if e.role == "button" {
                    n["actions"] = json!(["press"]);
                }
                n
            })
            .collect();
        json!({ "truncated": false, "nodes": nodes })
    }

    /// The element `id` names, if the same role and label are still there.
    pub fn resolve(&self, id: &str) -> Result<&Element, ControlError> {
        let r = core_control::element::parse(id)
            .map_err(|m| ControlError::new(ErrorCode::InvalidParams, m))?;
        self.elements
            .iter()
            .find(|e| {
                e.path == r.path && core_control::element::check(&e.role, &e.label) == r.check
            })
            .ok_or_else(|| ControlError::new(ErrorCode::NoElement, format!("no element {id}")))
    }
}
