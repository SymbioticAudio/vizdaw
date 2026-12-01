//! The Media Pool's shared parts (slice 10j Task 3; Swift
//! `MediaPoolView`, `S/MediaPoolWindow.swift:38-175`): what the window and
//! the pane (Task 5) both hold and draw. [`PoolState`] is one view's rows
//! (as of the media version it last read), its own selection (Ruling 4),
//! the copies report and the open row menu; [`draw_table`] draws the table
//! from it. The rows are read in the view's `AppState` observer through
//! [`PoolState::refresh`], never in render (Ruling 5).

use std::collections::BTreeSet;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, PromptLevel, StatefulInteractiveElement, Styled,
    Window, div, px, rgb,
};
use vizdaw_app::media_pool::{self as pool, CompactOutcome, CopiesOffer, DeleteQuestion};
use vizdaw_app::media_pool::{PoolRow, unused};
use vizdaw_app::{DocId, DocumentModel, panels};

use crate::app_state::AppState;
use crate::file_menu::choose_at;
use crate::file_panels::PanelPlace;
use crate::registry::RegistryScope;
use crate::sheet_host::{Ask, AskSheet, ButtonRole, Sheet, SheetButton};
use crate::sheets::copies_offer::CopiesOfferSheet;
use crate::sheets::rename_media;
use crate::strip_palette::tokens;

pub mod pane;
pub mod window;

/// Every button and item title of the pool, each cited to
/// `S/MediaPoolWindow.swift`.
pub struct PoolLabels;

impl PoolLabels {
    /// The table's accessibility label (`:59`).
    pub const MEDIA_ITEMS: &'static str = "Media items";
    pub const SELECT_REGIONS: &'static str = "Select Regions";
    pub const SELECT_UNUSED: &'static str = "Select Unused";
    /// The full pool's Compact button (`:74`).
    pub const COMPACT: &'static str = "Compact";
    /// Its help (`:75`).
    pub const COMPACT_HELP: &'static str =
        "Remove every item no region uses (one undo step). Their files go to the Trash on save.";
    /// The compact pool's Compact item: a menu item shows no help, so the
    /// title says it (`:157`).
    pub const COMPACT_MENU: &'static str = "Compact (Remove Unused Items)";
    pub const RENAME: &'static str = "Rename\u{2026}";
    pub const RELINK: &'static str = "Relink\u{2026}";
    pub const IMPORT: &'static str = "Import\u{2026}";
    pub const DELETE: &'static str = "Delete";
    /// The compact pool's menu (`:64`).
    pub const ACTIONS: &'static str = "Actions";
    /// The report's button and its accessibility label (`:113-115`).
    pub const DISMISS: &'static str = "Dismiss";
    pub const DISMISS_LABEL: &'static str = "Dismiss the copies report";
    /// The columns (`:122-137`).
    pub const NAME: &'static str = "Name";
    pub const DURATION: &'static str = "Duration";
    pub const CHANNELS: &'static str = "Channels";
    pub const ORIGIN: &'static str = "Origin";
    pub const USES: &'static str = "Uses";
    pub const USED: &'static str = "Used";
    pub const OFFLINE: &'static str = "Offline";
    /// Reveal's title: "Reveal in Finder" on macOS, "Show in Files"
    /// elsewhere (Ruling 13).
    pub const REVEAL: &'static str = vizdaw_app::plugin_manager::REVEAL;

    /// The full pool's columns.
    pub const FULL_COLUMNS: [&'static str; 7] = [
        Self::NAME,
        Self::DURATION,
        Self::CHANNELS,
        Self::ORIGIN,
        Self::USES,
        Self::USED,
        Self::OFFLINE,
    ];
    /// The compact pool's columns (`:122-127`).
    pub const COMPACT_COLUMNS: [&'static str; 3] = [Self::NAME, Self::DURATION, Self::OFFLINE];
}

/// "Offline: <reason>" (`:147`).
pub fn offline_label(reason: &str) -> String {
    format!("Offline: {reason}")
}

/// What the pool's buttons and menus do (`:71-84,153-175`). A button acts
/// on the one selected item, a row menu on its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolAction {
    SelectRegions(u64),
    SelectUnused,
    Compact,
    Rename(u64),
    Relink(u64),
    Reveal(u64),
    Import,
    Delete(u64),
    DismissReport,
}

/// How a row was clicked (`secondary-` toggles, shift extends).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolClick {
    Plain,
    Toggle,
    Extend,
}

/// A row's open menu: its item, where it opened (window coordinates) and
/// the submenus along it (the pool's has none).
#[derive(Debug, Clone, PartialEq)]
pub struct RowMenu {
    pub media: u64,
    pub at: Point<Pixels>,
    pub open: Vec<usize>,
}

/// One view's pool: the rows as of the media version last read, its own
/// selection, the report under the table and the open row menu.
#[derive(Debug, Default)]
pub struct PoolState {
    /// The media version the rows were read at (`None`: not yet).
    pub version: Option<u64>,
    pub rows: Vec<PoolRow>,
    pub selection: BTreeSet<u64>,
    /// The row a shift-click extends from.
    pub anchor: Option<u64>,
    /// What Compact's offer left behind, one line each.
    pub report: Vec<String>,
    pub menu: Option<RowMenu>,
}

impl PoolState {
    /// Reads the rows again when `d`'s media version moved, and drops
    /// selected ids no row has (and a menu or anchor of a gone row). True
    /// when it read. A failed read keeps the last rows
    /// (`DocumentModel::media_rows`) and is tried again at the next
    /// version (Ruling 5). Called from the view's observer, never render.
    pub fn refresh(&mut self, d: &DocumentModel) -> bool {
        let version = d.media_version();
        if self.version == Some(version) {
            return false;
        }
        self.version = Some(version);
        self.rows = d
            .media_rows()
            .iter()
            .map(vizdaw_app::media_pool::pool_row)
            .collect();
        let rows = &self.rows;
        self.selection.retain(|id| rows.iter().any(|r| r.id == *id));
        if self.anchor.is_some_and(|a| !rows.iter().any(|r| r.id == a)) {
            self.anchor = None;
        }
        if self
            .menu
            .as_ref()
            .is_some_and(|m| !rows.iter().any(|r| r.id == m.media))
        {
            self.menu = None;
        }
        true
    }

    /// The one selected item (`S/MediaPoolWindow.swift:46`).
    pub fn selected(&self) -> Option<u64> {
        if self.selection.len() == 1 {
            self.selection.iter().next().copied()
        } else {
            None
        }
    }

    /// The row `id`, as last read.
    pub fn row(&self, id: u64) -> Option<&PoolRow> {
        self.rows.iter().find(|r| r.id == id)
    }

    /// A click on row `id`: plain selects it alone; toggle adds or removes
    /// it; extend selects the rows from the anchor to it.
    pub fn click(&mut self, id: u64, how: PoolClick) {
        match how {
            PoolClick::Plain => {
                self.selection = BTreeSet::from([id]);
                self.anchor = Some(id);
            }
            PoolClick::Toggle => {
                if !self.selection.remove(&id) {
                    self.selection.insert(id);
                }
                self.anchor = Some(id);
            }
            PoolClick::Extend => {
                let from = self.anchor.unwrap_or(id);
                let at = |x: u64| self.rows.iter().position(|r| r.id == x);
                let (Some(a), Some(b)) = (at(from), at(id)) else {
                    self.click(id, PoolClick::Plain);
                    return;
                };
                let (lo, hi) = (a.min(b), a.max(b));
                self.selection = self.rows[lo..=hi].iter().map(|r| r.id).collect();
                self.anchor = Some(from);
            }
        }
    }

    /// Item `id` left the pool: it leaves the selection too (Ruling 4).
    pub fn forget(&mut self, id: u64) {
        self.selection.remove(&id);
        if self.anchor == Some(id) {
            self.anchor = None;
        }
    }

    /// Select Unused: the items no region uses (`:73`).
    pub fn select_unused(&mut self) {
        self.selection = unused(&self.rows);
        self.anchor = None;
    }
}

/// A row press: the view's `fn` for a left or right press on row `id`.
pub type RowPress<V> = fn(&mut V, u64, &MouseDownEvent, &mut Window, &mut Context<V>);

/// A column's width: fixed, or sharing what is left (the compact pool's
/// Duration and Offline are the full pool's first two fixed ones).
fn column(i: usize, compact: bool, d: gpui::Div) -> gpui::Div {
    let d = d.min_w_0().overflow_hidden().whitespace_nowrap();
    let fixed = match (compact, i) {
        (_, 1) => Some(72.),
        (_, 2) => Some(64.),
        (false, 3) => Some(88.),
        (false, 4) => Some(44.),
        (false, 5) => Some(52.),
        _ => None,
    };
    match fixed {
        Some(w) => d.flex_none().w(px(w)),
        None if !compact && i == 6 => d.flex_1().min_w(px(90.)),
        None => d.flex_1(),
    }
}

/// A row's cells as the tree says them, after its name: Duration,
/// Channels, Origin, Uses and Used (the compact pool: Duration).
pub fn row_value(r: &PoolRow, compact: bool) -> String {
    if compact {
        r.duration.clone()
    } else {
        format!(
            "{}, {}, {}, {}, {}",
            r.duration, r.channels, r.origin, r.uses, r.used
        )
    }
}

/// The table (`S/MediaPoolWindow.swift:120-139`): the "Media items" group
/// over the header and the rows. A left press runs `press` and a right
/// press `menu`, each with the row's id; the view says what they do. The
/// rows are `state`'s, never read from the session here.
pub fn draw_table<V: 'static>(
    state: &PoolState,
    compact: bool,
    scope: &mut RegistryScope,
    press: RowPress<V>,
    menu: RowPress<V>,
    cx: &mut Context<V>,
) -> AnyElement {
    let t = tokens();
    let mut group = scope.container();
    let titles: &[&str] = if compact {
        &PoolLabels::COMPACT_COLUMNS
    } else {
        &PoolLabels::FULL_COLUMNS
    };
    let mut header = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .px_2()
        .py_1()
        .gap_2()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.))
        .text_color(rgb(t.text_secondary))
        .border_b_1()
        .border_color(rgb(t.surface_separator));
    for (i, title) in titles.iter().enumerate() {
        header = header.child(
            column(i, compact, div().relative())
                .child(*title)
                .child(group.control("header", title, true)),
        );
    }
    let mut list_scope = group.container();
    let mut list = div()
        .id("pool-rows")
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .child(list_scope.clip());
    for (n, r) in state.rows.iter().enumerate() {
        list = list.child(row(
            n,
            r,
            state.selection.contains(&r.id),
            compact,
            &mut list_scope,
            press,
            menu,
            cx,
        ));
    }
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(list)
        .child(group.this("group", PoolLabels::MEDIA_ITEMS, true))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn row<V: 'static>(
    n: usize,
    r: &PoolRow,
    selected: bool,
    compact: bool,
    scope: &mut RegistryScope,
    press: RowPress<V>,
    menu: RowPress<V>,
    cx: &mut Context<V>,
) -> AnyElement {
    let t = tokens();
    let mut scope = scope.container();
    let id = r.id;
    let marker = scope
        .control_selected("row", &r.name, true, Some(&row_value(r, compact)), selected)
        .into_any_element();
    let offline = if r.offline.is_empty() {
        div().into_any_element()
    } else {
        let label = offline_label(&r.offline);
        div()
            .relative()
            .flex()
            .flex_row()
            .gap_1()
            .text_color(rgb(t.state_warning))
            .child("\u{26A0}")
            .child(r.offline.clone())
            .child(scope.control("text", &label, true))
            .into_any_element()
    };
    let mut cells: Vec<AnyElement> = vec![
        div().child(r.name.clone()).into_any_element(),
        div().child(r.duration.clone()).into_any_element(),
    ];
    if !compact {
        cells.push(div().child(r.channels.clone()).into_any_element());
        cells.push(div().child(r.origin.clone()).into_any_element());
        cells.push(div().child(r.uses.to_string()).into_any_element());
        cells.push(div().child(r.used.clone()).into_any_element());
    }
    cells.push(offline);
    let mut line = div()
        .id(("pool-row", n))
        .relative()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap_2()
        .px_2()
        .py(px(3.))
        .text_size(px(12.))
        .map(|d| {
            if selected {
                d.bg(rgb(t.accent)).text_color(rgb(t.on_accent))
            } else {
                d.text_color(rgb(t.text_primary))
            }
        })
        .child(marker);
    for (i, cell) in cells.into_iter().enumerate() {
        line = line.child(column(i, compact, div().relative()).child(cell));
    }
    line.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, e: &MouseDownEvent, window, cx| press(this, id, e, window, cx)),
    )
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, e: &MouseDownEvent, window, cx| menu(this, id, e, window, cx)),
    )
    .into_any_element()
}

/// A view of the pool (the window or the pane): what [`run_action`] needs
/// of it. Both act on their own document, with what is read at the click.
pub trait PoolView: Sized + 'static {
    fn pool_app(&self) -> &Entity<AppState>;
    fn pool_doc(&self) -> DocId;
    fn pool_state(&self) -> &PoolState;
    fn pool_state_mut(&mut self) -> &mut PoolState;
    /// A sheet is up where this view's sheets show.
    fn sheet_up(&self, cx: &App) -> bool;
    /// Shows `sheet` where this view's sheets show; refused (handed back)
    /// while another is up or under the control channel.
    fn put_sheet(
        &mut self,
        sheet: Box<dyn Sheet>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Box<dyn Sheet>>;
}

/// Runs `f` on the view's document (nothing once it is closed), then
/// redraws its windows.
pub fn with_doc<V: PoolView, R>(
    this: &mut V,
    cx: &mut Context<V>,
    f: impl FnOnce(&mut DocumentModel) -> R,
) -> Option<R> {
    let doc = this.pool_doc();
    let r = this.pool_app().clone().update(cx, |s, cx| {
        cx.notify();
        s.store.with_document(doc, |d, _| f(d))
    });
    cx.notify();
    r
}

/// A pool action: acts on the view's document, with what is read now (a
/// row that went reaches the core, which refuses it).
pub fn run_action<V: PoolView>(
    this: &mut V,
    action: PoolAction,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    this.pool_state_mut().menu = None;
    let doc = this.pool_doc();
    match action {
        PoolAction::SelectRegions(id) => {
            with_doc(this, cx, |d| pool::select_users(d, id));
        }
        PoolAction::SelectUnused => {
            this.pool_state_mut().select_unused();
            cx.notify();
        }
        PoolAction::Compact => {
            let channel = crate::control::channel_on(cx);
            let outcome = with_doc(this, cx, |d| pool::compact_from_menu(d, channel));
            match outcome {
                Some(CompactOutcome::Done) => this.pool_state_mut().report.clear(),
                Some(CompactOutcome::Report(lines)) => this.pool_state_mut().report = lines,
                Some(CompactOutcome::Offer(offer)) => {
                    this.pool_state_mut().report.clear();
                    show_offer(this, offer, window, cx);
                }
                Some(CompactOutcome::Failed) | None => {}
            }
        }
        PoolAction::Rename(id) => rename(this, id, window, cx),
        PoolAction::Delete(id) => delete(this, id, window, cx),
        PoolAction::Relink(id) => {
            let Some(name) = this.pool_state().row(id).map(|r| r.name.clone()) else {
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
            let file = with_doc(this, cx, |d| pool::file(d, id)).flatten();
            if let Some(file) = file {
                let revealer = this.pool_app().read(cx).plugin_revealer.clone();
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
            this.pool_state_mut().report.clear();
            cx.notify();
        }
    }
}

/// Rename… (`S/MediaPoolWindow.swift:177-184`): the sheet, with the name
/// read now. An item that went shows nothing, as Swift's guard.
fn rename<V: PoolView>(this: &mut V, id: u64, window: &mut Window, cx: &mut Context<V>) {
    if this.sheet_up(cx) || crate::control::channel_on(cx) {
        return;
    }
    let name = this
        .pool_app()
        .read(cx)
        .store
        .document(this.pool_doc())
        .and_then(|d| d.media_rows().into_iter().find(|r| r.id == id))
        .map(|r| r.name);
    let Some(name) = name else { return };
    let (sheet, field) = rename_media::sheet(this.pool_doc(), id, &name, cx);
    if this.put_sheet(sheet, window, cx).is_ok() {
        window.focus(&field, cx);
    }
}

/// What Delete does for an item (`:196-201`).
enum DeletePlan {
    Ask(DeleteQuestion),
    Now,
    Nothing,
}

/// Delete's plan from what is read now: the question when regions use the
/// item. `delete_question` is also `None` for an item that is gone, or
/// whose users could not be read, so an item is removed without asking only
/// when its row is there now and no region counts it.
fn delete_plan(d: &DocumentModel, id: u64) -> DeletePlan {
    match pool::delete_question(d, id) {
        Some(q) => DeletePlan::Ask(q),
        None if d.media_rows().iter().any(|r| r.id == id && r.uses == 0) => DeletePlan::Now,
        None => DeletePlan::Nothing,
    }
}

/// Delete, from a button, a menu and the key alike: the question when
/// regions use the item, else at once. The question reads the users now;
/// its answer reads them again (Ruling 6).
fn delete<V: PoolView>(this: &mut V, id: u64, window: &mut Window, cx: &mut Context<V>) {
    if this.sheet_up(cx) {
        return;
    }
    let plan = this
        .pool_app()
        .read(cx)
        .store
        .document(this.pool_doc())
        .map(|d| delete_plan(d, id));
    match plan {
        Some(DeletePlan::Ask(q)) => ask_delete(this, q, window, cx),
        Some(DeletePlan::Now) => {
            if with_doc(this, cx, |d| pool::remove(d, id)) == Some(true) {
                this.pool_state_mut().forget(id);
            }
        }
        Some(DeletePlan::Nothing) | None => {}
    }
}

/// The Delete question as a sheet of the view: its answer acts on the
/// view's document, if it is still there.
fn ask_delete<V: PoolView>(
    this: &mut V,
    q: DeleteQuestion,
    window: &mut Window,
    cx: &mut Context<V>,
) {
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
    if this.put_sheet(Box::new(sheet), window, cx).is_err() {
        return;
    }
    cx.spawn(async move |this, cx| {
        // Cancel, Esc, or the window going: nothing.
        if answer.await != Ok(0) {
            return;
        }
        this.update(cx, |this, cx| {
            if with_doc(this, cx, |d| pool::delete_answered(d, &q)) == Some(true) {
                this.pool_state_mut().forget(q.media);
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// Compact's offer to remove old Co-Producer copies, as a sheet of the
/// view; Remove Selected's problem lines become its report.
fn show_offer<V: PoolView>(
    this: &mut V,
    offer: CopiesOffer,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let (sheet, answer) = CopiesOfferSheet::new(this.pool_doc(), offer);
    if this.put_sheet(Box::new(sheet), window, cx).is_err() {
        return;
    }
    cx.spawn(async move |this, cx| {
        // Keep All, or the window going: nothing.
        let Ok(lines) = answer.await else { return };
        this.update(cx, |this, cx| {
            this.pool_state_mut().report = lines;
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// The copies report under the table (`:99-118`): one line each over
/// Dismiss.
pub fn draw_report<V: PoolView>(
    state: &PoolState,
    scope: &mut RegistryScope,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    if state.report.is_empty() {
        return None;
    }
    let t = tokens();
    let joined = state.report.join(" ");
    let lines = state.report.iter().map(|l| {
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
    .on_click(cx.listener(|this: &mut V, _, window, cx| {
        run_action(this, PoolAction::DismissReport, window, cx);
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

/// A button of the window: `title` over its accessibility `label`, `help`
/// as its tooltip and `value` in the tree; a destructive one's text is the
/// error colour.
pub fn button(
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

/// A press on row `id`: it selects (`secondary-` toggles, shift extends);
/// a second click on it is Select Regions.
pub fn press_row<V: PoolView>(
    this: &mut V,
    id: u64,
    e: &MouseDownEvent,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    this.pool_state_mut().menu = None;
    let how = if e.modifiers.shift {
        PoolClick::Extend
    } else if e.modifiers.secondary(cx) {
        PoolClick::Toggle
    } else {
        PoolClick::Plain
    };
    this.pool_state_mut().click(id, how);
    cx.notify();
    if e.click_count >= 2 && how == PoolClick::Plain {
        run_action(this, PoolAction::SelectRegions(id), window, cx);
    }
}
