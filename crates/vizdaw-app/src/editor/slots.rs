//! One editor model per slot (Swift `M/DocumentModel.swift:328-493`): the
//! pane's, and each torn-off window's. A window's model is made when its
//! slot shows that editor and dropped when it stops.

#![allow(dead_code)] // The per-slot editors (Tasks 2 and 3) keep their models here.

use std::collections::BTreeMap;

use super::windows::{DetailSlot, TornId};

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SlotModels<T: Default> {
    pub pane: T,
    pub windows: BTreeMap<TornId, T>,
}

impl<T: Default> SlotModels<T> {
    /// `slot`'s model: the pane always answers; a window only once made.
    pub fn get(&self, slot: DetailSlot) -> Option<&T> {
        match slot {
            DetailSlot::Pane => Some(&self.pane),
            DetailSlot::Window(id) => self.windows.get(&id),
        }
    }

    pub fn get_mut(&mut self, slot: DetailSlot) -> Option<&mut T> {
        match slot {
            DetailSlot::Pane => Some(&mut self.pane),
            DetailSlot::Window(id) => self.windows.get_mut(&id),
        }
    }

    /// Window `id`'s model, made if it has none.
    pub fn ensure(&mut self, id: TornId) -> &mut T {
        self.windows.entry(id).or_default()
    }

    pub fn remove(&mut self, id: TornId) -> Option<T> {
        self.windows.remove(&id)
    }

    /// The windows that have a model, in ID order.
    pub fn window_ids(&self) -> Vec<TornId> {
        self.windows.keys().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pane_always_answers_and_a_window_once_made() {
        let mut m = SlotModels::<u32>::default();
        let w = TornId(3);
        assert_eq!(m.get(DetailSlot::Pane), Some(&0));
        assert_eq!(m.get(DetailSlot::Window(w)), None);
        *m.ensure(w) = 7;
        *m.get_mut(DetailSlot::Pane).unwrap() = 1;
        assert_eq!(m.get(DetailSlot::Window(w)), Some(&7));
        assert_eq!(m.window_ids(), [w]);
        assert_eq!(m.remove(w), Some(7));
        assert!(m.get_mut(DetailSlot::Window(w)).is_none());
        assert_eq!(m.pane, 1);
    }
}
