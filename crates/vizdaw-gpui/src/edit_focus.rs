//! Which pane has the keys: Cut, Copy, Paste, Duplicate and Select All
//! act in it ([`vizdaw_app::clipboard`]). Opening an editor, or a press
//! anywhere in its pane (the header and the bar too), gives it the
//! keyboard; a thin line in the theme's accent shows which pane has it.
//! A text field keeps the keyboard while it is edited, and takes these
//! keys first.

use gpui::prelude::FluentBuilder;
use gpui::{App, Context, InteractiveElement, ParentElement, Styled, Window, div, px, rgb};
use vizdaw_app::clipboard::{self, EditPane};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget};
use vizdaw_app::select_modify::model::HIDDEN_SELECTION;

use crate::app_state::WindowKind;
use crate::menus::RunCommand;
use crate::shell::DocumentWindow;
use crate::transport_bar::colors;

/// What the bottom pane last showed, to see an editor open.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Opened {
    Nothing,
    Editor(DetailEditorKind, EditorTarget),
    Audio,
}

/// An editor that follows its region to another track is the same one.
impl PartialEq for Opened {
    fn eq(&self, other: &Opened) -> bool {
        match (self, other) {
            (Opened::Editor(a, x), Opened::Editor(b, y)) => a == b && x.same_as(y),
            (Opened::Nothing, Opened::Nothing) | (Opened::Audio, Opened::Audio) => true,
            _ => false,
        }
    }
}

/// `el`, the whole of `pane`: a press no control took gives it the
/// keyboard, and `lit` draws the line round it.
pub(crate) fn pane_frame(
    el: gpui::Div,
    pane: EditPane,
    lit: bool,
    cx: &mut Context<DocumentWindow>,
) -> gpui::Div {
    el.relative()
        .on_any_mouse_down(cx.listener(move |this, _, window, cx| {
            // A field, a canvas or a table that took the keyboard has
            // prevented the default; the window would take it otherwise.
            if !window.default_prevented() {
                this.focus_pane(pane, window, cx);
                window.prevent_default();
            }
        }))
        .when(lit, |d| d.child(outline()))
}

/// The line round the pane that has the keys. It takes no press.
pub(crate) fn outline() -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border(px(2.))
        .border_color(rgb(colors::chosen().0))
}

impl DocumentWindow {
    /// The pane whose view has this window's keyboard; `None` while a
    /// text field or another control has it.
    pub(crate) fn focused_pane(&self, window: &Window) -> Option<EditPane> {
        if self.piano_roll.focus.is_focused(window) {
            Some(EditPane::Detail(self.piano_roll.slot))
        } else if self.list_editor.focus_handle().is_focused(window) {
            Some(EditPane::Detail(self.list_editor.slot))
        } else if self.strip_chart.focus.is_focused(window) {
            Some(EditPane::Detail(self.piano_roll.slot))
        } else if self.controllers_chart.focus.is_focused(window) {
            Some(EditPane::Controllers)
        } else if self.drum_grid.has_keyboard(window) {
            Some(EditPane::Detail(self.drum_grid.slot))
        } else if self.step_editor.focus.is_focused(window) {
            Some(EditPane::Detail(self.step_editor.slot))
        } else if self.audio_editor.focus_handle().is_focused(window) {
            Some(EditPane::Audio)
        } else if self.arrangement.focus_handle().is_focused(window)
            || self.focus.is_focused(window)
        {
            match self.window_kind() {
                WindowKind::Document => Some(EditPane::Arrange),
                WindowKind::Editor(id) => Some(EditPane::Detail(DetailSlot::Window(id))),
                _ => None,
            }
        } else {
            None
        }
    }

    /// The bottom pane's editor and what it shows.
    pub(crate) fn pane_editor(&self, cx: &App) -> Option<(DetailEditorKind, EditorTarget)> {
        self.read_model(cx, |d| {
            d.detail_in(DetailSlot::Pane).map(|x| (x.kind, x.target))
        })
        .flatten()
    }

    /// The document's pane with the keys is this window's focused one.
    pub(crate) fn sync_edit_pane(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(pane) = self.focused_pane(window) else {
            return;
        };
        if self.read_model(cx, |d| d.edit_pane()) != Some(pane) {
            self.with_model(cx, |d| d.set_edit_pane(pane));
        }
    }

    /// While drawing: the key window's focused pane is the document's,
    /// and an editor that opened in the bottom pane (`shown`) takes the
    /// keyboard, unless text is being typed.
    pub(crate) fn follow_edit_pane(
        &mut self,
        shown: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.opened.replace(shown);
        let pane = match shown {
            Opened::Nothing => None,
            Opened::Editor(..) => Some(EditPane::Detail(DetailSlot::Pane)),
            Opened::Audio => Some(EditPane::Audio),
        };
        if before.is_some_and(|b| b != shown)
            && let Some(pane) = pane
            && self
                .read_model(cx, |d| d.transport_keys_enabled())
                .unwrap_or(false)
        {
            // Now, so a key right after this draw goes to it; and drawn
            // once more, for what this draw has already read.
            self.focus_pane(pane, window, cx);
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        self.follow_focus(window, cx);
    }

    /// While drawing: when this window came to the front, or its keyboard
    /// moved, its focused pane is the document's. Only then: two windows
    /// of one song must not take it from each other at every draw.
    pub(crate) fn follow_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = window
            .is_window_active()
            .then(|| self.focused_pane(window))
            .flatten();
        if std::mem::replace(&mut self.had_keys, now) != now && now.is_some() {
            self.sync_edit_pane(window, cx);
        }
    }

    /// `pane`'s view takes the keyboard.
    pub(crate) fn focus_pane(
        &mut self,
        pane: EditPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = match pane {
            EditPane::Arrange => self.arrangement.focus_handle().clone(),
            EditPane::Audio => self.audio_editor.focus_handle().clone(),
            EditPane::Controllers => self.controllers_chart.focus.clone(),
            EditPane::Detail(slot) => {
                match self.read_model(cx, |d| d.detail_in(slot).map(|x| x.kind)) {
                    Some(Some(DetailEditorKind::PianoRoll)) => self.piano_roll.focus.clone(),
                    Some(Some(DetailEditorKind::List)) => self.list_editor.focus_handle().clone(),
                    Some(Some(DetailEditorKind::StripChart)) => self.strip_chart.focus.clone(),
                    Some(Some(DetailEditorKind::DrumGrid)) => self.drum_grid.focus.clone(),
                    Some(Some(DetailEditorKind::StepEditor)) => self.step_editor.focus.clone(),
                    _ => self.focus.clone(),
                }
            }
        };
        window.focus(&focus, cx);
        self.sync_edit_pane(window, cx);
        cx.notify();
    }

    /// After a Paste: the pane it was made in scrolls to it when it is
    /// out of view. The List follows the rows a paste selects, and the
    /// Audio Editor shows one region.
    pub(crate) fn show_paste(&mut self, cx: &App) {
        let Some((Some(at), pitches, pane, kind)) = self.read_model(cx, |d| {
            let pane = d.edit_pane();
            let kind = match pane {
                EditPane::Detail(slot) => d.detail_in(slot).map(|x| x.kind),
                _ => None,
            };
            (d.pasted_at(), d.clip_pitches(), pane, kind)
        }) else {
            return;
        };
        match (pane, kind) {
            (EditPane::Arrange, _) => self.arrangement.show_tick(at),
            (EditPane::Controllers, _) => self.controllers_chart.show_tick(at),
            (_, Some(DetailEditorKind::PianoRoll)) => {
                self.piano_roll.show_tick(at);
                self.piano_roll.show_pitches(&pitches);
            }
            (_, Some(DetailEditorKind::StripChart)) => self.strip_chart.show_tick(at),
            (_, Some(DetailEditorKind::DrumGrid)) => self.drum_grid.show_tick(at),
            _ => {}
        }
    }

    /// Edit › Cut, Copy, Paste or Select All (`id`) with no text field
    /// holding the keyboard (a field handles it first, deeper in the
    /// tree): in the pane that has it. The Mixer window has no such pane.
    pub(crate) fn edit_in_pane(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.window_kind() == WindowKind::Mixer {
            return;
        }
        self.sync_edit_pane(window, cx);
        // The Mix view with no editor: nothing it would change is seen.
        if self.read_model(cx, |d| d.selection_hidden()) == Some(true) {
            self.with_model(cx, |d| d.set_status(Some(HIDDEN_SELECTION.into())));
            return;
        }
        // The table has rows of its own (tempo, meter, markers).
        if id == clipboard::SELECT_ALL
            && self.read_model(cx, |d| d.edit_pane())
                == Some(EditPane::Detail(self.list_editor.slot))
            && self.list_editor.focus_handle().is_focused(window)
        {
            self.list_select_all(cx);
            return;
        }
        self.run_command(&RunCommand::new(id), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An editor that follows its region to another track has not opened:
    /// the drag in the arrangement keeps the keyboard.
    #[test]
    fn a_region_on_another_track_is_the_same_editor() {
        let shows = |lane, region| {
            let target = EditorTarget::Region {
                seq: 1,
                lane,
                region,
            };
            Opened::Editor(DetailEditorKind::StepEditor, target)
        };
        assert!(shows(2, 9) == shows(3, 9));
        assert!(shows(2, 9) != shows(2, 8));
        assert!(shows(2, 9) != Opened::Nothing);
    }
}
