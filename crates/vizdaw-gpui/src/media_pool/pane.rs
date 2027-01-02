//! The right pane's Media Pool view (slice 10j Task 5; Swift
//! `MediaPoolView(compact: true)`, `S/MediaPoolWindow.swift:62-68,89,
//! 121-127,152-166`): the compact table (Name, Duration, Offline), the
//! copies report, and one "Actions" menu holding the full pool's buttons.
//! It sets no minimum size (`:89`).
//!
//! The pane belongs to a document window and acts on that window's
//! document. Its sheets and questions show on that window
//! (`DocumentWindow::show_sheet`). Its rows are read in the window's
//! `AppState` observer, only while the right pane shows the view, when the
//! media version moved (Ruling 5); drawing only reads. Its selection is its
//! own, apart from the pool window's (Ruling 4).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, IntoElement, MouseDownEvent, ParentElement,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, px, rgb,
};
use vizdaw_app::{DocId, DocumentModel};

use super::{
    PoolAction, PoolClick, PoolLabels, PoolState, PoolView, button, draw_report, draw_table,
    press_row, run_action,
};
use crate::app_state::AppState;
use crate::cascade_menu::{CascadeEntry, cascade};
use crate::icons::Face;
use crate::registry::RegistryScope;
use crate::sheet_host::Sheet;
use crate::shell::DocumentWindow;
use crate::strip_palette::tokens;

/// The id of the Actions menu.
pub const ACTIONS_MENU: &str = "media-pool-actions";

/// A document window's Media Pool pane.
pub struct MediaPoolPane {
    app: Entity<AppState>,
    doc: DocId,
    /// The window that draws the pane and shows its sheets.
    window: WeakEntity<DocumentWindow>,
    state: PoolState,
    actions_open: bool,
}

impl MediaPoolPane {
    pub fn new(app: Entity<AppState>, doc: DocId, window: WeakEntity<DocumentWindow>) -> Self {
        MediaPoolPane {
            app,
            doc,
            window,
            state: PoolState::default(),
            actions_open: false,
        }
    }

    /// The rows, selection and report as the pane holds them.
    pub fn state(&self) -> &PoolState {
        &self.state
    }

    /// The Actions menu is open.
    pub(crate) fn menu_open(&self) -> bool {
        self.actions_open
    }

    /// Closes the Actions menu.
    pub(crate) fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.actions_open = false;
        cx.notify();
    }

    /// Reads the rows again when the media version moved (the window's
    /// observer calls this, only while the pane shows). Never from render.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let app = self.app.clone();
        let read = app
            .read(cx)
            .store
            .document(self.doc)
            .is_some_and(|d| self.state.refresh(d));
        if read {
            cx.notify();
        }
    }

    /// The Actions menu's items (`:152-166`), enabled as the window's
    /// buttons are.
    fn entries(&self, blocked: bool, me: &WeakEntity<Self>) -> Vec<CascadeEntry> {
        let selected = self.state.selected();
        let on = selected.is_some();
        let id = selected.unwrap_or(0);
        let item = |title: &str, enabled: bool, action: PoolAction| {
            let me = me.clone();
            CascadeEntry::Item {
                title: title.to_owned(),
                checked: false,
                enabled,
                icon: None,
                pick: Rc::new(move |window, cx| {
                    me.update(cx, |this, cx| {
                        this.actions_open = false;
                        run_action(this, action, window, cx);
                    })
                    .ok();
                }),
            }
        };
        vec![
            item(
                PoolLabels::SELECT_REGIONS,
                on,
                PoolAction::SelectRegions(id),
            ),
            item(PoolLabels::SELECT_UNUSED, true, PoolAction::SelectUnused),
            item(PoolLabels::COMPACT_MENU, true, PoolAction::Compact),
            CascadeEntry::Separator,
            item(PoolLabels::RENAME, on, PoolAction::Rename(id)),
            item(PoolLabels::RELINK, on && !blocked, PoolAction::Relink(id)),
            item(PoolLabels::REVEAL, on, PoolAction::Reveal(id)),
            item(PoolLabels::IMPORT, true, PoolAction::Import),
            CascadeEntry::Separator,
            item(PoolLabels::DELETE, on, PoolAction::Delete(id)),
        ]
    }

    /// The footer: the Actions button, its menu open under it (`:62-68`).
    fn footer(
        &self,
        blocked: bool,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        let face = button(
            ("pool-actions", 0),
            Face::Text(PoolLabels::ACTIONS),
            PoolLabels::ACTIONS,
            true,
            None,
            false,
            scope,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.actions_open = !this.actions_open;
            cx.notify();
        }));
        let menu = self.actions_open.then(|| {
            let closing = me.clone();
            cascade(
                ACTIONS_MENU,
                self.entries(blocked, &me),
                &[],
                None,
                Rc::new(|_, _, _: &mut App| {}),
                Rc::new(move |_, cx: &mut App| {
                    closing
                        .update(cx, |this, cx| {
                            this.actions_open = false;
                            cx.notify();
                        })
                        .ok();
                }),
                &mut scope.container(),
            )
        });
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap_2()
            .p_2()
            .text_size(px(12.))
            .child(face.children(menu.into_iter().flatten()))
            .into_any_element()
    }

    /// The pane's content, in `scope` (its own container).
    fn draw(&mut self, scope: &mut RegistryScope, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens();
        let blocked = self
            .app
            .read(cx)
            .store
            .document(self.doc)
            .is_some_and(DocumentModel::relink_blocked);
        let table = draw_table(
            &self.state,
            true,
            scope,
            |this: &mut Self, id, e: &MouseDownEvent, window, cx| {
                press_row(this, id, e, window, cx)
            },
            |this: &mut Self, id, _, _, cx| this.right_press(id, cx),
            cx,
        );
        let report = draw_report(&self.state, scope, cx);
        let footer = self.footer(blocked, scope, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_color(rgb(t.text_primary))
            .text_size(px(13.))
            .child(table)
            .children(report)
            .child(div().flex_none().h(px(1.)).bg(t.separator))
            .child(footer)
            .into_any_element()
    }

    /// A right press selects its row, unless it is one of several
    /// selected. (The compact pool's row menu is the Actions menu's.)
    fn right_press(&mut self, id: u64, cx: &mut Context<Self>) {
        self.actions_open = false;
        if !self.state.selection.contains(&id) {
            self.state.click(id, PoolClick::Plain);
        }
        cx.notify();
    }
}

impl PoolView for MediaPoolPane {
    fn pool_app(&self) -> &Entity<AppState> {
        &self.app
    }

    fn pool_doc(&self) -> DocId {
        self.doc
    }

    fn pool_state(&self) -> &PoolState {
        &self.state
    }

    fn pool_state_mut(&mut self) -> &mut PoolState {
        &mut self.state
    }

    fn sheet_up(&self, cx: &App) -> bool {
        self.window
            .upgrade()
            .is_some_and(|w| w.read(cx).sheet_label().is_some())
    }

    fn put_sheet(
        &mut self,
        sheet: Box<dyn Sheet>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Box<dyn Sheet>> {
        let Some(w) = self.window.upgrade() else {
            return Err(sheet);
        };
        self.actions_open = false;
        w.update(cx, |w, cx| w.show_sheet(sheet, window, cx))
    }
}

/// The pane's content for `pane`, in `scope`. Called from the document
/// window's render, which holds only the pane's elements, not its rows.
pub fn render(pane: &Entity<MediaPoolPane>, scope: &mut RegistryScope, cx: &mut App) -> AnyElement {
    pane.update(cx, |p, cx| p.draw(scope, cx))
}
