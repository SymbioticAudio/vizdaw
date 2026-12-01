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
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::media_pool::{PoolRow, unused};

use crate::registry::RegistryScope;
use crate::strip_palette::tokens;

pub mod window;

/// Whether Rename… and Delete are wired (Task 4 turns them on): until
/// then their buttons and menu items are off.
pub const SHEETS_WIRED: bool = false;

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
