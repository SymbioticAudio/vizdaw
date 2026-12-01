//! The Media Pool window (slice 10j Task 3; Swift `MediaPoolWindow` and
//! `MediaPoolView`, `S/MediaPoolWindow.swift:8-202`): one per document, a
//! normal window of at least 620×280 opening at 720×360, titled "Media
//! Pool — ‹title›". The body is the full table, the copies report, a
//! separator and the button row. It closes with its document (Ruling 3)
//! and acts on its own document, whichever window is key: its menu
//! commands and document keys run there, as the Modify panel's do.
//!
//! The rows are [`PoolState`]'s, read in the view's `AppState` observer
//! when the media version moves; render only reads (Ruling 5).

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseDownEvent, ParentElement, PromptLevel,
    Render, StatefulInteractiveElement, Styled, Subscription, TitlebarOptions, WeakEntity, Window,
    WindowBounds, WindowOptions, div, px, rgb, size,
};
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::media_pool::{self as pool, CompactOutcome, CopiesOffer, DeleteQuestion};
use vizdaw_app::panels;
use vizdaw_app::relink::HELD_HELP;
use vizdaw_app::{DocId, DocumentModel, WindowToken};

use super::{PoolAction, PoolClick, PoolLabels, PoolState, RowMenu, draw_table};
use crate::app_state::{AppState, WindowKind, media_pool_title};
use crate::cascade_menu::{CascadeEntry, cascade};
use crate::file_menu::choose_at;
use crate::file_panels::PanelPlace;
use crate::menus::{
    CloseWindow, FileCommand, MEDIA_POOL_CONTEXT, MixerMenuItem, PlayStop, RegionCommand,
    RunCommand, RunModifyTemplate, Save, SaveAs, StepKey, StopAndReturn,
};
use crate::registry::{RegistryScope, SharedRegistry};
use crate::sheet_host::{
    Ask, AskSheet, ButtonRole, Sheet, SheetButton, SheetHost, SheetKey, render_card, sheet_owner,
};
use crate::sheets::copies_offer::CopiesOfferSheet;
use crate::sheets::rename_media;
use crate::shell::DocumentWindow;
use crate::strip_palette::tokens;

/// The size the window opens at, and its least (`S/MediaPoolWindow.swift:89`
/// gives the least).
pub const WIDTH: f32 = 720.;
pub const HEIGHT: f32 = 360.;
pub const MIN_WIDTH: f32 = 620.;
pub const MIN_HEIGHT: f32 = 280.;

/// A document's Media Pool window.
pub struct MediaPoolWindow {
    app: Entity<AppState>,
    doc: DocId,
    token: WindowToken,
    focus: FocusHandle,
    registry: SharedRegistry,
    /// Where the Rename and Delete sheets show (Task 4).
    sheet: SheetHost,
    state: PoolState,
    /// The title last given to the platform window.
    title: String,
    /// The app state has listed this window (until then a notify that
    /// does not list it is not its closing).
    listed: bool,
    _subscriptions: Vec<Subscription>,
}

impl MediaPoolWindow {
    fn new(
        app: Entity<AppState>,
        doc: DocId,
        token: WindowToken,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.on_release({
            let state = app.clone();
            move |_, cx| {
                state.update(cx, |s, cx| {
                    // A field of a sheet left open does not hold the
                    // document's keys off.
                    if let Some(d) = s.store.document_mut(doc) {
                        d.end_text_editing(&sheet_owner(token));
                    }
                    s.remove_window(token);
                    cx.notify();
                });
            }
        })
        .detach();
        let mut pool = PoolState::default();
        if let Some(d) = app.read(cx).store.document(doc) {
            pool.refresh(d);
        }
        let subscriptions = vec![
            cx.observe_in(&app, window, move |this, app, window, cx| {
                let s = app.read(cx);
                let listed = s.windows().iter().any(|w| w.token == this.token);
                // Its document went (closed, quit), or its entry did: the
                // window goes too (Ruling 3).
                if s.store.document(this.doc).is_none() || (this.listed && !listed) {
                    window.remove_window();
                    return;
                }
                this.listed |= listed;
                // The title follows renames and Save As.
                if let Some(t) = s.store.document(this.doc).map(media_pool_title)
                    && t != this.title
                {
                    window.set_window_title(&t);
                    this.title = t;
                }
                // The rows are read here, once per media version.
                if let Some(d) = s.store.document(this.doc) {
                    this.state.refresh(d);
                }
                cx.notify();
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    let (doc, token) = (this.doc, this.token);
                    this.app.update(cx, |s, cx| {
                        s.store.focus_document(doc, token);
                        cx.notify();
                    });
                }
            }),
        ];
        MediaPoolWindow {
            sheet: SheetHost::new(cx),
            app,
            doc,
            token,
            focus,
            registry: SharedRegistry::default(),
            state: pool,
            title,
            listed: false,
            _subscriptions: subscriptions,
        }
    }

    /// The window's document.
    pub fn doc(&self) -> DocId {
        self.doc
    }

    /// The elements this window drew last.
    pub fn registry(&self) -> &SharedRegistry {
        &self.registry
    }

    /// The rows, selection and report as the window holds them.
    pub fn state(&self) -> &PoolState {
        &self.state
    }

    /// The label of the sheet showing in this window (Task 4's sheets).
    pub fn sheet_label(&self) -> Option<String> {
        self.sheet.label()
    }

    /// Runs `f` on the window's document (nothing once it is closed), then
    /// redraws its windows.
    fn with_doc<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentModel) -> R,
    ) -> Option<R> {
        let doc = self.doc;
        let r = self.app.update(cx, |s, cx| {
            cx.notify();
            s.store.with_document(doc, |d, _| f(d))
        });
        cx.notify();
        r
    }

    /// A pool action: acts on this window's document, with what is read
    /// now (a row that went reaches the core, which refuses it).
    fn run(&mut self, action: PoolAction, window: &mut Window, cx: &mut Context<Self>) {
        self.state.menu = None;
        let doc = self.doc;
        match action {
            PoolAction::SelectRegions(id) => {
                self.with_doc(cx, |d| pool::select_users(d, id));
            }
            PoolAction::SelectUnused => {
                self.state.select_unused();
                cx.notify();
            }
            PoolAction::Compact => {
                let channel = crate::control::channel_on(cx);
                let outcome = self.with_doc(cx, |d| pool::compact_from_menu(d, channel));
                match outcome {
                    Some(CompactOutcome::Done) => self.state.report.clear(),
                    Some(CompactOutcome::Report(lines)) => self.state.report = lines,
                    Some(CompactOutcome::Offer(offer)) => {
                        self.state.report.clear();
                        self.show_offer(offer, window, cx);
                    }
                    Some(CompactOutcome::Failed) | None => {}
                }
            }
            PoolAction::Rename(id) => self.rename(id, window, cx),
            PoolAction::Delete(id) => self.delete(id, window, cx),
            PoolAction::Relink(id) => {
                let Some(name) = self.state.row(id).map(|r| r.name.clone()) else {
                    return;
                };
                let place = PanelPlace {
                    name,
                    ..PanelPlace::default()
                };
                choose_at(&panels::RELINK, place, window, cx, move |paths, cx| {
                    let Some(path) = paths.first() else { return };
                    let path = path.to_string_lossy().into_owned();
                    AppState::global(cx).update(cx, |s, cx| {
                        s.store.with_document(doc, |d, _| d.relink(id, &path));
                        cx.notify();
                    });
                });
            }
            PoolAction::Reveal(id) => {
                let file = self.with_doc(cx, |d| pool::file(d, id)).flatten();
                if let Some(file) = file {
                    let revealer = self.app.read(cx).plugin_revealer.clone();
                    revealer.reveal(&file);
                }
            }
            PoolAction::Import => {
                choose_at(
                    &panels::IMPORT_AUDIO,
                    PanelPlace::default(),
                    window,
                    cx,
                    move |paths, cx| {
                        let paths = paths
                            .into_iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect();
                        AppState::global(cx).update(cx, |s, cx| {
                            s.store
                                .with_document(doc, |d, _| pool::import_into_pool(d, paths));
                            cx.notify();
                        });
                    },
                );
            }
            PoolAction::DismissReport => {
                self.state.report.clear();
                cx.notify();
            }
        }
    }

    /// A press on row `id`: it selects (`secondary-` toggles, shift
    /// extends); a second click on it is Select Regions.
    fn press_row(
        &mut self,
        id: u64,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.menu = None;
        let how = if e.modifiers.shift {
            PoolClick::Extend
        } else if e.modifiers.secondary(cx) {
            PoolClick::Toggle
        } else {
            PoolClick::Plain
        };
        self.state.click(id, how);
        cx.notify();
        if e.click_count >= 2 && how == PoolClick::Plain {
            self.run(PoolAction::SelectRegions(id), window, cx);
        }
    }

    /// A right press on row `id`: the row's menu, unless the row is one of
    /// several selected (`S/MediaPoolWindow.swift:52`).
    fn menu_row(&mut self, id: u64, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let several = self.state.selection.len() > 1 && self.state.selection.contains(&id);
        if !self.state.selection.contains(&id) {
            self.state.click(id, PoolClick::Plain);
        }
        self.state.menu = (!several).then_some(RowMenu {
            media: id,
            at: e.position,
            open: Vec::new(),
        });
        cx.notify();
    }

    /// The Delete and Backspace keys: Delete on the one selected item
    /// (`:56-58`).
    fn delete_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A sheet's field keeps its own Backspace.
        if self.sheet.is_up() {
            return;
        }
        let k = &e.keystroke;
        let m = &k.modifiers;
        let bare = !(m.control || m.alt || m.platform || m.function || m.shift);
        if !bare || !matches!(k.key.as_str(), "delete" | "backspace") {
            return;
        }
        if let Some(id) = self.state.selected() {
            cx.stop_propagation();
            self.run(PoolAction::Delete(id), window, cx);
        }
    }

    /// Shows `sheet` over the window; refused (handed back) while another
    /// is up or under the control channel (no sheet ever shows then).
    fn show_sheet(
        &mut self,
        sheet: Box<dyn Sheet>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Box<dyn Sheet>> {
        if self.sheet.is_up() || crate::control::channel_on(cx) {
            return Err(sheet);
        }
        self.state.menu = None;
        self.sheet.put_up(sheet, window, cx);
        cx.notify();
        Ok(())
    }

    /// A button press of the sheet host; the sheet closes if it says so.
    fn press_sheet(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.press(index, window, cx) {
            self.sheet_closed(window, cx);
        }
        cx.notify();
    }

    fn sheet_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_editing(false, cx);
        window.focus(&self.focus, cx);
        // What waited for the window (an alert) shows.
        cx.defer(crate::alerts::present);
    }

    /// A key while a sheet is up (the keystroke interceptor's call): Esc
    /// and Return press its cancel and default buttons, Tab moves between
    /// its fields. True: the key stops here.
    pub(crate) fn sheet_key(
        &mut self,
        key: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.sheet.key(key, window, cx) {
            SheetKey::Press(i) => {
                self.press_sheet(i, window, cx);
                true
            }
            SheetKey::Stop => true,
            SheetKey::Pass => false,
        }
    }

    /// A field of the sheet has the keyboard or not: while it has, the
    /// document's keys are off (as the document window holds them).
    fn set_editing(&mut self, editing: bool, cx: &mut Context<Self>) {
        if !self.sheet.set_editing(editing) {
            return;
        }
        let (doc, owner) = (self.doc, sheet_owner(self.token));
        self.app.update(cx, |s, cx| {
            if let Some(d) = s.store.document_mut(doc) {
                if editing {
                    d.begin_text_editing(&owner);
                } else {
                    d.end_text_editing(&owner);
                }
            }
            cx.notify();
        });
    }

    /// Rename… (`S/MediaPoolWindow.swift:177-184`): the sheet, with the
    /// name read now. An item that went shows nothing, as Swift's guard.
    fn rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.is_up() || crate::control::channel_on(cx) {
            return;
        }
        let name = self
            .app
            .read(cx)
            .store
            .document(self.doc)
            .and_then(|d| d.media_rows().into_iter().find(|r| r.id == id))
            .map(|r| r.name);
        let Some(name) = name else { return };
        let (sheet, field) = rename_media::sheet(self.doc, id, &name, cx);
        if self.show_sheet(sheet, window, cx).is_ok() {
            window.focus(&field, cx);
        }
    }

    /// Delete (`:196-201`), from the button, the row menu and the key
    /// alike: the question when regions use the item, else at once. The
    /// question reads the users now; its answer reads them again (Ruling
    /// 6). `delete_question` is also `None` for an item that is gone, or
    /// whose users could not be read, so an item is removed without
    /// asking only when its row is there now and no region counts it.
    fn delete(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.is_up() {
            return;
        }
        enum Plan {
            Ask(DeleteQuestion),
            Now,
            Nothing,
        }
        let plan =
            self.app.read(cx).store.document(self.doc).map(|d| {
                match pool::delete_question(d, id) {
                    Some(q) => Plan::Ask(q),
                    None if d.media_rows().iter().any(|r| r.id == id && r.uses == 0) => Plan::Now,
                    None => Plan::Nothing,
                }
            });
        match plan {
            Some(Plan::Ask(q)) => self.ask_delete(q, window, cx),
            Some(Plan::Now) => {
                if self.with_doc(cx, |d| pool::remove(d, id)) == Some(true) {
                    self.forget(id);
                }
            }
            Some(Plan::Nothing) | None => {}
        }
    }

    /// The Delete question as a sheet of this window: its answer acts on
    /// this window's document, if it is still there.
    fn ask_delete(&mut self, q: DeleteQuestion, window: &mut Window, cx: &mut Context<Self>) {
        let ask = Ask {
            level: PromptLevel::Warning,
            message: "Delete Media".to_owned(),
            detail: Some(q.text.clone()),
            buttons: vec![
                SheetButton::new("Delete", ButtonRole::Destructive),
                SheetButton::new("Cancel", ButtonRole::DefaultCancel),
            ],
        };
        let (sheet, answer) = AskSheet::new(ask);
        if self.show_sheet(Box::new(sheet), window, cx).is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            // Cancel, Esc, or the window going: nothing.
            if answer.await != Ok(0) {
                return;
            }
            this.update(cx, |this, cx| {
                if this.with_doc(cx, |d| pool::delete_answered(d, &q)) == Some(true) {
                    this.forget(q.media);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Item `id` left the pool: it leaves the selection too (Ruling 4).
    fn forget(&mut self, id: u64) {
        self.state.selection.remove(&id);
        if self.state.anchor == Some(id) {
            self.state.anchor = None;
        }
    }

    /// Compact's offer to remove old Co-Producer copies, as a sheet of this
    /// window; Remove Selected's problem lines become its report.
    fn show_offer(&mut self, offer: CopiesOffer, window: &mut Window, cx: &mut Context<Self>) {
        let (sheet, answer) = CopiesOfferSheet::new(self.doc, offer);
        if self.show_sheet(Box::new(sheet), window, cx).is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            // Keep All, or the window going: nothing.
            let Ok(lines) = answer.await else { return };
            this.update(cx, |this, cx| {
                this.state.report = lines;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A menu command or document key while the window is key: its
    /// document's, as the document window runs it (after this dispatch).
    fn forward(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentWindow, &mut Window, &mut Context<DocumentWindow>) + 'static,
    ) {
        let (app, doc) = (self.app.clone(), self.doc);
        cx.defer(move |cx| {
            let Some(h) = app
                .read(cx)
                .window_of(doc)
                .and_then(|w| w.document_window())
            else {
                return;
            };
            h.update(cx, |v, window, cx| f(v, window, cx)).ok();
        });
    }

    /// The document window's menu actions and keys, on the window's
    /// document.
    fn forwarded(
        &self,
        root: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        root.on_action(cx.listener(|this, a: &RunCommand, _, cx| {
            let a = a.clone();
            this.forward(cx, move |v, w, cx| v.run_command(&a, w, cx));
        }))
        .on_action(cx.listener(|this, a: &RunModifyTemplate, _, cx| {
            let a = a.clone();
            this.forward(cx, move |v, w, cx| v.run_modify_template(&a, w, cx));
        }))
        .on_action(cx.listener(|this, a: &StepKey, _, cx| {
            let a = a.clone();
            this.forward(cx, move |v, w, cx| v.step_key(&a, w, cx));
        }))
        .on_action(cx.listener(|this, a: &RegionCommand, _, cx| {
            let a = a.clone();
            this.forward(cx, move |v, w, cx| v.region_command(&a, w, cx));
        }))
        .on_action(cx.listener(|this, a: &MixerMenuItem, _, cx| {
            let a = a.clone();
            this.forward(cx, move |v, w, cx| v.run_mixer_item(&a, w, cx));
        }))
        .on_action(cx.listener(|this, _: &Save, _, cx| {
            this.forward(cx, |v, w, cx| v.save(&Save, w, cx));
        }))
        .on_action(cx.listener(|this, _: &SaveAs, _, cx| {
            this.forward(cx, |v, w, cx| v.save_as(&SaveAs, w, cx));
        }))
        .on_action(cx.listener(|this, _: &PlayStop, _, cx| {
            this.forward(cx, |v, w, cx| v.play_stop(&PlayStop, w, cx));
        }))
        .on_action(cx.listener(|this, _: &StopAndReturn, _, cx| {
            this.forward(cx, |v, w, cx| v.stop_and_return(&StopAndReturn, w, cx));
        }))
        .on_action(cx.listener(|this, a: &FileCommand, _, cx| {
            let a = a.clone();
            this.forward(cx, move |v, w, cx| {
                crate::file_menu::run_in_window(&a, v, w, cx)
            });
        }))
    }

    /// The row menu's items for `media` (`:168-175`): Select Regions,
    /// Rename…, Relink… (off while a merge is held), Reveal, a separator
    /// and Delete.
    fn row_menu_entries(media: u64, blocked: bool, me: &WeakEntity<Self>) -> Vec<CascadeEntry> {
        let item = |title: &str, enabled: bool, action: PoolAction| {
            let me = me.clone();
            CascadeEntry::Item {
                title: title.to_owned(),
                checked: false,
                enabled,
                pick: Rc::new(move |window, cx| {
                    me.update(cx, |this, cx| this.run(action, window, cx)).ok();
                }),
            }
        };
        vec![
            item(
                PoolLabels::SELECT_REGIONS,
                true,
                PoolAction::SelectRegions(media),
            ),
            item(PoolLabels::RENAME, true, PoolAction::Rename(media)),
            item(PoolLabels::RELINK, !blocked, PoolAction::Relink(media)),
            item(PoolLabels::REVEAL, true, PoolAction::Reveal(media)),
            CascadeEntry::Separator,
            item(PoolLabels::DELETE, true, PoolAction::Delete(media)),
        ]
    }

    /// The open row menu ("media-pool-row-menu"), at the press.
    fn menu_elements(
        &self,
        menu: &RowMenu,
        blocked: bool,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let me = cx.entity().downgrade();
        let (opening, closing) = (me.clone(), me.clone());
        cascade(
            "media-pool-row-menu",
            Self::row_menu_entries(menu.media, blocked, &me),
            &menu.open,
            Some(menu.at),
            Rc::new(move |path, _, cx: &mut App| {
                opening
                    .update(cx, |this, cx| {
                        if let Some(m) = this.state.menu.as_mut() {
                            m.open = path;
                        }
                        cx.notify();
                    })
                    .ok();
            }),
            Rc::new(move |_, cx: &mut App| {
                closing
                    .update(cx, |this, cx| {
                        this.state.menu = None;
                        cx.notify();
                    })
                    .ok();
            }),
            scope,
        )
    }

    /// The copies report under the table (`:99-118`): one line each over
    /// Dismiss.
    fn report(&self, scope: &mut RegistryScope, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.state.report.is_empty() {
            return None;
        }
        let t = tokens();
        let joined = self.state.report.join(" ");
        let lines = self.state.report.iter().map(|l| {
            div()
                .text_size(px(11.))
                .text_color(rgb(t.text_secondary))
                .child(l.clone())
        });
        let dismiss = button(
            ("pool-dismiss", 0),
            PoolLabels::DISMISS,
            PoolLabels::DISMISS_LABEL,
            true,
            None,
            false,
            scope,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.run(PoolAction::DismissReport, window, cx);
        }));
        Some(
            div()
                .relative()
                .flex()
                .flex_row()
                .flex_none()
                .items_start()
                .gap_2()
                .p_2()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .children(lines)
                        .child(scope.control("text", &joined, true)),
                )
                .child(dismiss)
                .into_any_element(),
        )
    }

    /// The full pool's button row (`:70-86`).
    fn buttons(
        &self,
        blocked: bool,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.state.selected();
        let on = selected.is_some();
        let mut scope = scope.container();
        let mut make = |n: usize,
                        title: &'static str,
                        enabled: bool,
                        help: Option<&str>,
                        destructive: bool| {
            button(
                ("pool-button", n),
                title,
                title,
                enabled,
                help,
                destructive,
                &mut scope,
            )
        };
        let run = |action: PoolAction| {
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.run(action, window, cx);
            })
        };
        // The buttons that act on the selected item are off without one.
        let id = selected.unwrap_or(0);
        let select_regions = make(0, PoolLabels::SELECT_REGIONS, on, None, false);
        let select_regions = if on {
            select_regions.on_click(run(PoolAction::SelectRegions(id)))
        } else {
            select_regions
        };
        let select_unused = make(1, PoolLabels::SELECT_UNUSED, true, None, false)
            .on_click(run(PoolAction::SelectUnused));
        let compact = make(
            2,
            PoolLabels::COMPACT,
            true,
            Some(PoolLabels::COMPACT_HELP),
            false,
        )
        .on_click(run(PoolAction::Compact));
        let rename = make(3, PoolLabels::RENAME, on, None, false);
        let rename = if on {
            rename.on_click(run(PoolAction::Rename(id)))
        } else {
            rename
        };
        let relink_on = on && !blocked;
        let relink = make(
            4,
            PoolLabels::RELINK,
            relink_on,
            blocked.then_some(HELD_HELP),
            false,
        );
        let relink = if relink_on {
            relink.on_click(run(PoolAction::Relink(id)))
        } else {
            relink
        };
        let reveal = make(5, PoolLabels::REVEAL, on, None, false);
        let reveal = if on {
            reveal.on_click(run(PoolAction::Reveal(id)))
        } else {
            reveal
        };
        let import =
            make(6, PoolLabels::IMPORT, true, None, false).on_click(run(PoolAction::Import));
        let delete = make(7, PoolLabels::DELETE, on, None, true);
        let delete = if on {
            delete.on_click(run(PoolAction::Delete(id)))
        } else {
            delete
        };
        // Wraps rather than clips when the window is narrow.
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .flex_none()
            .items_center()
            .gap_2()
            .p_2()
            .text_size(px(12.))
            .child(select_regions)
            .child(select_unused)
            .child(compact)
            .child(div().flex_1())
            .child(rename)
            .child(relink)
            .child(reveal)
            .child(import)
            .child(delete)
            .into_any_element()
    }
}

/// A button of the window: `title` over its accessibility `label`, `help`
/// as its tooltip and `value` in the tree; a destructive one's text is the
/// error colour.
fn button(
    id: (&'static str, usize),
    title: &'static str,
    label: &'static str,
    enabled: bool,
    help: Option<&str>,
    destructive: bool,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    let t = tokens();
    let face = div()
        .id(id)
        .relative()
        .flex_none()
        .h(px(22.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(t.radius))
        .border_1()
        .border_color(rgb(t.surface_separator))
        .whitespace_nowrap()
        .bg(rgb(t.surface_raised))
        .text_color(rgb(if destructive && enabled {
            t.state_error
        } else {
            t.text_primary
        }))
        .when(enabled, |d| d.cursor_pointer())
        .when(!enabled, |d| d.opacity(0.45))
        .child(title)
        .child(scope.control_with("button", label, enabled, help, false));
    match help {
        Some(h) => crate::sheet_host::with_help(face, h.to_owned()),
        None => face,
    }
}

impl Focusable for MediaPoolWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MediaPoolWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens();
        let mut scope = RegistryScope::root(&self.registry);
        let blocked = self
            .app
            .read(cx)
            .store
            .document(self.doc)
            .is_some_and(DocumentModel::relink_blocked);
        // A field of the sheet has the keyboard (on a change only).
        let editing = self.sheet.field_focused(window, cx);
        self.set_editing(editing, cx);
        let root = div()
            .id("media-pool")
            .track_focus(&self.focus)
            .key_context(MEDIA_POOL_CONTEXT)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                this.delete_key(e, window, cx);
            }));
        let root = self
            .forwarded(root, cx)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(crate::settings_window::background()))
            .text_color(rgb(t.text_primary))
            .text_size(px(13.));
        let table = draw_table(
            &self.state,
            false,
            &mut scope,
            |this: &mut Self, id, e, window, cx| this.press_row(id, e, window, cx),
            |this: &mut Self, id, e, _, cx| this.menu_row(id, e, cx),
            cx,
        );
        let report = self.report(&mut scope, cx);
        let buttons = self.buttons(blocked, &mut scope, cx);
        let menu = self
            .state
            .menu
            .clone()
            .map(|m| self.menu_elements(&m, blocked, &mut scope.container(), cx));
        let sheet = render_card(
            |v: &mut Self| &mut v.sheet,
            self,
            &mut scope,
            window,
            cx,
            |v, i, window, cx| v.press_sheet(i, window, cx),
        );
        root.child(table)
            .children(report)
            .child(div().flex_none().h(px(1.)).bg(rgb(t.surface_separator)))
            .child(buttons)
            .children(menu.into_iter().flatten())
            .children(sheet)
    }
}

/// Opens `doc`'s Media Pool window, or brings its open one to the front
/// (never a second): a normal window of at least 620×280, opening at
/// 720×360 centred on the document window. A failure is the alert "Window
/// Failed". The window is then the key window and its document the front
/// one. Call it outside `AppState::update`.
pub fn open_media_pool(doc: DocId, cx: &mut App) {
    let app = AppState::global(cx);
    let open = app.read(cx).media_pool_of(doc).cloned();
    if let Some(w) = open {
        if w.handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            app.update(cx, |s, cx| {
                s.store.focus_document(doc, w.token);
                cx.notify();
            });
            return;
        }
        // The window is gone and its entry stale: forget it, open anew.
        app.update(cx, |s, _| s.remove_window(w.token));
    }
    let Some(title) = app.read(cx).store.document(doc).map(media_pool_title) else {
        return;
    };
    let token = app.update(cx, |s, _| s.new_token());
    let open_size = size(px(WIDTH), px(HEIGHT));
    let owner = app.read(cx).window_of(doc).map(|w| w.handle);
    let centre = owner.and_then(|h| h.update(cx, |_, window, _| window.bounds().center()).ok());
    let bounds = match centre {
        Some(c) => Bounds::centered_at(c, open_size),
        None => Bounds::centered(None, open_size, cx),
    };
    let state = app.clone();
    let window_title = title.clone();
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
            titlebar: Some(TitlebarOptions {
                title: Some(window_title.into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        move |window, cx| cx.new(|cx| MediaPoolWindow::new(state, doc, token, title, window, cx)),
    );
    match opened {
        Ok(h) => {
            app.update(cx, |s, cx| {
                s.add_window(doc, token, h, WindowKind::MediaPool);
                s.store.focus_document(doc, token);
                cx.notify();
            });
            h.update(cx, |v, window, cx| {
                window.focus(&v.focus, cx);
                window.activate_window();
            })
            .ok();
        }
        Err(e) => {
            app.update(cx, |s, cx| {
                s.store
                    .post_alert(AlertItem::new("Window Failed", e.to_string()));
                cx.notify();
            });
            crate::alerts::present(cx);
        }
    }
}
