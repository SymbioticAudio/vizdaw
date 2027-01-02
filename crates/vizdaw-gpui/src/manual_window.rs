//! The VizDAW Manual window (Help slice, spec rulings 3 and 4): one per
//! app, from Help › VizDAW Manual (`help.manual`) and Help › Search…
//! (`help.search`). On the left the search field over the pages in
//! reading order, or, while the field has text, the results (the section,
//! an excerpt, the command's current key and Show ›); on the right the
//! page, drawn from the manual's blocks and scrolled to the section asked
//! for. A `[[cmd:id]]` reference is a link with the command's key as the
//! live keymap gives it now. Return in the field opens the selected
//! result; ↑/↓ move the selection. Help changes no song.
//!
//! Show › and a command link run `help.show` ([`crate::help_show`]): on
//! macOS (or with no document window) the window draws a copy of the
//! command's menu under the button, the item highlighted; any click or
//! key closes it. The line under the list says when the command has no
//! place to show.

use std::rc::Rc;

use core_control::bindings::Keymap;
use core_control::manual::{self, Block, Inline, Status};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, KeyBinding, KeyDownEvent, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, TitlebarOptions,
    WeakEntity, Window, WindowBounds, WindowHandle, WindowOptions, actions, div, point, px,
    relative, rgb, size,
};
use vizdaw_app::manual_view::ManualModel;

use crate::app_state::AppState;
use crate::cascade_menu::{CascadeEntry, cascade, cascade_shown};
use crate::help_show::CopyAnchor;
use crate::menus::{self, CloseWindow, ItemPath, ItemSpec, MenuModel};
use crate::registry::{Does, RegistryScope, SharedRegistry};
use crate::strip_palette::tokens;
use crate::text_input::{TextInput, TextInputEvent};

actions!(vizdaw, [ManualPreviousResult, ManualNextResult]);

/// The window's title.
pub const TITLE: &str = "VizDAW Manual";
/// The search field's label (and placeholder).
pub const SEARCH: &str = "Search the manual";
/// The button that points at a result's command in the app.
pub const SHOW: &str = "Show \u{203a}";
/// The tag of a page about a feature still being built.
pub const UPCOMING: &str = "Upcoming";
/// What the list says when a search finds nothing.
pub const NO_RESULTS: &str = "No sections match.";
/// The key chip of a command with no key.
pub const NO_KEY: &str = "\u{2014}";
/// The window's own key context (↑/↓ move the results' selection).
pub const MANUAL_CONTEXT: &str = "ManualWindow";
/// The root's key context: `SettingsWindow`, so no document key acts in
/// it and ⌘W closes it.
const CONTEXT: &str = "SettingsWindow ManualWindow";

/// The size it opens at, and its least.
const OPEN_WIDTH: f32 = 980.;
const OPEN_HEIGHT: f32 = 680.;
pub const MIN_WIDTH: f32 = 720.;
pub const MIN_HEIGHT: f32 = 420.;
/// The left column's width.
const SIDE_WIDTH: f32 = 300.;
/// The page's widest line, for reading.
const PAGE_WIDTH: f32 = 720.;
/// The page's text size and its headings'.
const BODY: f32 = 14.;
const H1: f32 = 26.;
const H2: f32 = 19.;
const H3: f32 = 15.;
/// The space between words on the page.
const WORD_GAP: f32 = 4.;

/// The ↑/↓ keys, while the window has the keyboard (the field included).
pub fn bindings() -> Vec<KeyBinding> {
    let c = Some(MANUAL_CONTEXT);
    vec![
        KeyBinding::new("up", ManualPreviousResult, c),
        KeyBinding::new("down", ManualNextResult, c),
    ]
}

/// The open Manual window.
pub fn open_window(cx: &App) -> Option<WindowHandle<ManualWindow>> {
    AppState::global(cx).read(cx).manual_window
}

/// The copy of a menu Show › draws (macOS, or no document window).
struct MenuCopy {
    /// The item's path in the menus.
    path: ItemPath,
    /// The menu's items, as the menus had them.
    items: Vec<ItemSpec>,
    /// What it hangs from; `None`: the page's top left.
    anchor: Option<CopyAnchor>,
    /// The open submenus, as [`cascade`] takes them (in the copy's rows).
    open: Vec<usize>,
    /// The pointer opened them; till then they are the way to the item.
    pointed: bool,
}

/// The rows over the menu's own in the copy: its path, a separator.
const COPY_LEAD: usize = 2;
/// Where an unanchored copy hangs: over the page, near its top left.
const COPY_AT: (f32, f32) = (SIDE_WIDTH + 24., 16.);

/// The Manual's view.
pub struct ManualWindow {
    model: ManualModel,
    search: Entity<TextInput>,
    registry: SharedRegistry,
    focus: FocusHandle,
    /// The page's scroll.
    page_scroll: ScrollHandle,
    /// The left list's scroll.
    list_scroll: ScrollHandle,
    /// The page or section changed: the next frame scrolls to it.
    scroll_pending: bool,
    /// The keymap the window last drew the keys from.
    keymap: Keymap,
    /// The line under the list (what Show › found).
    status: Option<String>,
    /// Show ›'s copy of a menu, while it shows.
    copy: Option<MenuCopy>,
    _subscriptions: Vec<Subscription>,
}

impl ManualWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // ⌘W reaches the window's root through its focus.
        window.focus(&focus, cx);
        cx.on_release(|_, cx| {
            AppState::global(cx).update(cx, |s, _| s.manual_window = None);
        })
        .detach();
        let search = cx.new(|cx| TextInput::new(SEARCH, cx));
        let app = AppState::global(cx);
        let subscriptions = vec![
            // A key changed in Settings › Keys or a keys file: redraw.
            cx.observe(&app, |this: &mut Self, app, cx| {
                let keys = app.read(cx).keys.keymap();
                if *keys != this.keymap {
                    this.keymap = keys.clone();
                    cx.notify();
                }
                let in_song = app.read(cx).store.in_song();
                if in_song != this.model.in_song {
                    let page = this.model.page;
                    this.model.set_in_song(in_song);
                    this.scroll_pending |= this.model.page != page;
                    cx.notify();
                }
            }),
            // The results follow the field.
            cx.observe(&search, |this: &mut Self, field, cx| {
                let text = field.read(cx).text();
                if text != this.model.query {
                    let text = text.to_owned();
                    this.model.set_query(&text);
                    this.list_scroll.scroll_to_item(0);
                    cx.notify();
                }
            }),
            // Return opens the selected result.
            cx.subscribe(&search, |this: &mut Self, _, e: &TextInputEvent, cx| {
                if *e == TextInputEvent::Confirm {
                    this.open_selected(cx);
                }
            }),
        ];
        let keymap = app.read(cx).keys.keymap().clone();
        let mut model = ManualModel::new();
        model.set_in_song(app.read(cx).store.in_song());
        ManualWindow {
            model,
            search,
            registry: SharedRegistry::default(),
            focus,
            page_scroll: ScrollHandle::new(),
            list_scroll: ScrollHandle::new(),
            scroll_pending: true,
            keymap,
            status: None,
            copy: None,
            _subscriptions: subscriptions,
        }
    }

    /// The query, the results and the page shown.
    pub fn model(&self) -> &ManualModel {
        &self.model
    }

    /// The elements this window drew last.
    pub fn registry(&self) -> &SharedRegistry {
        &self.registry
    }

    /// The line under the list, if any.
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Shows `page` (`slug` or `slug#anchor`); a page the manual lacks
    /// shows nothing new.
    fn go(&mut self, target: &str, cx: &mut Context<Self>) -> bool {
        let (page, anchor) = target.split_once('#').unwrap_or((target, ""));
        let page = if page.is_empty() {
            self.model.page
        } else {
            page
        };
        let page = page.strip_suffix(".md").unwrap_or(page).to_owned();
        if self.model.open(&page, anchor).is_err() {
            return false;
        }
        self.scroll_pending = true;
        cx.notify();
        true
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if self.model.open_selected() {
            self.scroll_pending = true;
            cx.notify();
        }
    }

    fn move_selection(&mut self, delta: i32, cx: &mut Context<Self>) {
        self.model.move_selection(delta);
        self.list_scroll.scroll_to_item(self.model.selected);
        cx.notify();
    }

    /// Puts the cursor in the field, with `query` typed when given.
    fn focus_search(&mut self, query: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(q) = query {
            self.search.update(cx, |f, cx| f.set_text(q, cx));
            if q != self.model.query {
                self.model.set_query(q);
                self.list_scroll.scroll_to_item(0);
            }
        }
        window.focus(&self.search.focus_handle(cx), cx);
        cx.notify();
    }

    /// Show › for command `id` (`help.show`, spec ruling 7) from the
    /// control `anchor`: after this event, outside this window's update.
    fn show(&mut self, id: &'static str, anchor: CopyAnchor, cx: &mut Context<Self>) {
        self.copy = None;
        cx.notify();
        cx.defer(move |cx| {
            crate::help_show::show_at(id, Some(anchor), cx);
        });
    }

    /// Closes the menu copy; true when one showed.
    fn close_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.copy.take().is_some();
        if had {
            cx.notify();
        }
        had
    }

    /// The menu copy's elements when it hangs from `anchor`.
    fn copy_at(
        &self,
        anchor: Option<CopyAnchor>,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(c) = self.copy.as_ref().filter(|c| c.anchor == anchor) else {
            return vec![];
        };
        let mut entries = vec![
            CascadeEntry::Heading(c.path.text()),
            CascadeEntry::Separator,
        ];
        entries.extend(copy_entries(&c.items, Some(&c.path.rows)));
        let (opening, closing): (WeakEntity<Self>, WeakEntity<Self>) =
            (cx.weak_entity(), cx.weak_entity());
        let draw = if c.pointed { cascade } else { cascade_shown };
        draw(
            "help-menu-copy",
            entries,
            &c.open,
            anchor
                .is_none()
                .then(|| point(px(COPY_AT.0), px(COPY_AT.1))),
            Rc::new(move |path, _, cx| {
                opening
                    .update(cx, |v, cx| {
                        if let Some(c) = &mut v.copy {
                            c.open = path;
                            c.pointed = true;
                            cx.notify();
                        }
                    })
                    .ok();
            }),
            Rc::new(move |_, cx| {
                closing
                    .update(cx, |v, cx| {
                        v.close_copy(cx);
                    })
                    .ok();
            }),
            scope,
        )
    }

    /// The key `id` has now, or the dash.
    fn key_of(&self, id: &str) -> String {
        menus::key_text(id, &self.keymap, cfg!(target_os = "macos"))
            .unwrap_or_else(|| NO_KEY.to_owned())
    }

    fn side(
        &self,
        scope: &mut RegistryScope,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens();
        let mut scope = scope.container();
        let text = self.search.read(cx).text().to_owned();
        let focused = self.search.focus_handle(cx).is_focused(window);
        let field = div()
            .flex_none()
            .p_2()
            .border_b_1()
            .border_color(t.separator)
            .child(
                div()
                    .relative()
                    .child(self.search.clone())
                    .child(scope.control_with("textfield", SEARCH, true, Some(&text), focused)),
            );
        let mut list_scope = scope.container();
        let mut list = div()
            .id("manual-list")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .flex()
            .flex_col()
            .py_1();
        if self.model.query.trim().is_empty() {
            for (n, p) in self.model.pages().into_iter().enumerate() {
                list = list.child(self.page_row(n, p, &mut list_scope, cx));
            }
        } else if self.model.results.is_empty() {
            list = list.child(
                div()
                    .relative()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .text_color(rgb(t.text_secondary))
                    .child(NO_RESULTS)
                    .child(list_scope.control("text", NO_RESULTS, true)),
            );
        } else {
            for n in 0..self.model.results.len() {
                list = list.child(self.result_row(n, &mut list_scope, cx));
            }
        }
        // Last, so the rows are the scroll's children 0, 1, …
        let list = list.child(list_scope.clip());
        let status = self.status.clone().map(|line| {
            div()
                .relative()
                .flex_none()
                .px_3()
                .py_2()
                .text_size(px(12.))
                .text_color(rgb(t.text_secondary))
                .border_t_1()
                .border_color(t.separator)
                .child(line.clone())
                .child(scope.control("text", &line, true))
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SIDE_WIDTH))
            .h_full()
            .bg(rgb(t.surface_panel))
            .border_r_1()
            .border_color(t.separator)
            .child(field)
            .child(list)
            .children(status)
            .into_any_element()
    }

    fn page_row(
        &self,
        n: usize,
        p: &'static manual::Page,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens();
        let mut row = scope.container();
        let selected = p.slug == self.model.page;
        let title = p.meta.title.as_str();
        let upcoming =
            (p.meta.status == Status::Upcoming).then(|| tag(UPCOMING, selected, &mut row));
        let slug = p.slug;
        div()
            .id(("manual-page", n))
            .relative()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .mx_1()
            .px_2()
            .py(px(4.))
            .rounded(px(t.radius))
            .cursor_pointer()
            .map(|d| selected_look(d, selected))
            .child(div().flex_1().min_w_0().truncate().child(title.to_owned()))
            .children(upcoming)
            .child(row.this_selected("row", title, true, selected))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.go(slug, cx);
            }))
            .into_any_element()
    }

    fn result_row(
        &self,
        n: usize,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens();
        let hit = &self.model.results[n];
        let selected = n == self.model.selected;
        let mut row = scope.container();
        let label = format!("{} \u{203a} {}", hit.page_title, hit.section);
        let secondary = if selected {
            t.on_accent
        } else {
            t.text_secondary
        };
        let mut top = div().flex().flex_row().items_center().gap_2().child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(label.clone()),
        );
        if hit.upcoming {
            top = top.child(tag(UPCOMING, selected, &mut row));
        }
        if let Some(id) = hit.command {
            let title = core_control::registry::find(id).map_or(id, |c| c.title);
            top = top
                .child(key_chip(id, title, &self.key_of(id), &mut row))
                .child(
                    div()
                        .id(("manual-show", n))
                        .relative()
                        .flex_none()
                        .px_2()
                        .py(px(1.))
                        .rounded(px(t.radius))
                        .border_1()
                        .border_color(t.separator)
                        .bg(rgb(t.surface_raised))
                        .text_color(rgb(t.text_primary))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .child(SHOW)
                        .child(row.control_doing(
                            "button",
                            SHOW,
                            true,
                            false,
                            Some(Does::Command("help.show")),
                        ))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.show(id, CopyAnchor::Result(n), cx);
                        }))
                        .children(self.copy_at(Some(CopyAnchor::Result(n)), &mut row, cx)),
                );
        }
        let excerpt = div()
            .text_size(px(12.))
            .line_height(relative(1.35))
            .text_color(rgb(secondary))
            .child(hit.excerpt.clone());
        div()
            .id(("manual-result", n))
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .mx_1()
            .px_2()
            .py(px(6.))
            .rounded(px(t.radius))
            .cursor_pointer()
            .map(|d| selected_look(d, selected))
            .child(top)
            .child(excerpt)
            .child(row.this_selected("row", &label, true, selected))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.model.selected = n;
                this.open_selected(cx);
            }))
            .into_any_element()
    }

    fn page(&mut self, scope: &mut RegistryScope, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens();
        let mut scope = scope.container();
        let Some(page) = manual::page(self.model.page) else {
            return div().flex_1().into_any_element();
        };
        let blocks: Vec<&Block> = page.sections.iter().flat_map(|s| &s.blocks).collect();
        if self.scroll_pending {
            self.scroll_pending = false;
            let at = blocks
                .iter()
                .position(
                    |b| matches!(b, Block::Heading { anchor, .. } if *anchor == self.model.anchor),
                )
                .filter(|_| !self.model.anchor.is_empty())
                .unwrap_or(0);
            self.page_scroll.scroll_to_top_of_item(at);
        }
        let mut links = 0usize;
        let mut body = div()
            .id("manual-page")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.page_scroll)
            .flex()
            .flex_col()
            .px(px(32.))
            .pt(px(20.))
            .pb(px(48.))
            .bg(rgb(t.surface_inset))
            .text_color(rgb(t.text_primary))
            .text_size(px(BODY))
            .line_height(relative(1.5));
        for b in blocks {
            body = body.child(self.block(b, &mut links, &mut scope, cx));
        }
        // Last, so block `i` is the scroll's child `i`.
        body.child(scope.clip()).into_any_element()
    }

    fn block(
        &self,
        b: &Block,
        links: &mut usize,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens();
        let frame = div().w_full().max_w(px(PAGE_WIDTH)).flex_none();
        match b {
            Block::Heading { level, text, .. } => {
                let (size, top, weight) = match level {
                    1 => (H1, 0., FontWeight::BOLD),
                    2 => (H2, 22., FontWeight::SEMIBOLD),
                    _ => (H3, 14., FontWeight::SEMIBOLD),
                };
                frame
                    .relative()
                    .pt(px(top))
                    .pb(px(6.))
                    .text_size(px(size))
                    .line_height(relative(1.25))
                    .font_weight(weight)
                    .when(*level <= 2, |d| d.border_b_1().border_color(t.separator))
                    .mb(px(8.))
                    .child(text.clone())
                    .child(scope.control("heading", text, true))
                    .into_any_element()
            }
            Block::Para(spans) => frame
                .pb(px(10.))
                .child(self.words(spans, links, scope, cx))
                .into_any_element(),
            Block::Bullet(spans) => self
                .item("\u{2022}".into(), spans, links, scope, cx)
                .into_any_element(),
            Block::Numbered { n, inlines } => self
                .item(format!("{n}.").into(), inlines, links, scope, cx)
                .into_any_element(),
        }
    }

    fn item(
        &self,
        mark: SharedString,
        spans: &[Inline],
        links: &mut usize,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = tokens();
        div()
            .w_full()
            .max_w(px(PAGE_WIDTH))
            .flex_none()
            .flex()
            .flex_row()
            .pb(px(4.))
            .pl(px(6.))
            .child(
                div()
                    .flex_none()
                    .w(px(22.))
                    .text_color(rgb(t.text_secondary))
                    .child(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.words(spans, links, scope, cx)),
            )
    }

    /// A line of spans, wrapped between words: a link or a command
    /// reference stays with the punctuation around it.
    fn words(
        &self,
        spans: &[Inline],
        links: &mut usize,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut words: Vec<Vec<AnyElement>> = Vec::new();
        let mut word: Vec<AnyElement> = Vec::new();
        for s in spans {
            match s {
                Inline::Text(x) | Inline::Bold(x) | Inline::Italic(x) | Inline::Code(x) => {
                    for (i, part) in x.split(char::is_whitespace).enumerate() {
                        if i > 0 && !word.is_empty() {
                            words.push(std::mem::take(&mut word));
                        }
                        if !part.is_empty() {
                            word.push(styled_text(s, part));
                        }
                    }
                }
                Inline::Link { text, target } => {
                    *links += 1;
                    word.push(self.link(*links, text, target, scope, cx));
                }
                Inline::Cmd(id) => {
                    *links += 1;
                    word.push(self.command(*links, id, scope, cx));
                }
            }
        }
        if !word.is_empty() {
            words.push(word);
        }
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_baseline()
            .gap_x(px(WORD_GAP))
            .children(words.into_iter().map(|w| {
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_baseline()
                    .whitespace_nowrap()
                    .children(w)
            }))
            .into_any_element()
    }

    fn link(
        &self,
        n: usize,
        text: &str,
        target: &str,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens();
        let target = target.to_owned();
        div()
            .id(("manual-link", n))
            .relative()
            .text_color(rgb(t.accent))
            .cursor_pointer()
            .hover(|d| d.underline())
            .child(text.to_owned())
            .child(scope.control("link", text, true))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if target.contains("://") {
                    cx.open_url(&target);
                } else {
                    this.go(&target, cx);
                }
            }))
            .into_any_element()
    }

    /// A `[[cmd:id]]` reference: the command's title as a link (Show ›)
    /// and its key now.
    fn command(
        &self,
        n: usize,
        id: &str,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens();
        let Some(spec) = core_control::registry::find(id) else {
            return div().child(id.to_owned()).into_any_element();
        };
        let id = spec.id;
        div()
            .flex()
            .flex_row()
            .items_baseline()
            .gap(px(WORD_GAP))
            .child(
                div()
                    .id(("manual-cmd", n))
                    .relative()
                    .text_color(rgb(t.accent))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|d| d.underline())
                    .child(spec.title)
                    .child(scope.control_doing(
                        "link",
                        spec.title,
                        true,
                        false,
                        Some(Does::Command("help.show")),
                    ))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.show(id, CopyAnchor::Link(n), cx)
                    }))
                    .children(self.copy_at(Some(CopyAnchor::Link(n)), scope, cx)),
            )
            .child(key_chip(id, spec.title, &self.key_of(id), scope))
            .into_any_element()
    }
}

/// A word of text, in its span's style.
fn styled_text(span: &Inline, text: &str) -> AnyElement {
    let t = tokens();
    let d = div().child(text.to_owned());
    match span {
        Inline::Bold(_) => d.font_weight(FontWeight::BOLD),
        Inline::Italic(_) => d.italic(),
        Inline::Code(_) => d
            .font_family(crate::fonts::MONO)
            .text_size(px(BODY - 1.))
            .px(px(3.))
            .rounded(px(3.))
            .bg(rgb(t.surface_panel)),
        _ => d,
    }
    .into_any_element()
}

/// A command's key, as a chip; recorded `key` with the command's title as
/// its label and the key as its value.
fn key_chip(_id: &str, title: &str, key: &str, scope: &mut RegistryScope) -> AnyElement {
    let t = tokens();
    div()
        .relative()
        .flex_none()
        .px(px(5.))
        .rounded(px(t.radius))
        .border_1()
        .border_color(t.separator)
        .bg(rgb(t.surface_raised))
        .text_color(rgb(t.text_secondary))
        .text_size(px(12.))
        .line_height(relative(1.4))
        .font_family(crate::fonts::MONO)
        .child(key.to_owned())
        .child(scope.control_with("key", title, true, Some(key), false))
        .into_any_element()
}

/// A small tag (Upcoming).
fn tag(label: &'static str, selected: bool, scope: &mut RegistryScope) -> AnyElement {
    let t = tokens();
    let colour = if selected {
        t.on_accent
    } else {
        t.state_warning
    };
    div()
        .relative()
        .flex_none()
        .px(px(5.))
        .rounded(px(t.radius))
        .border_1()
        .border_color(rgb(colour))
        .text_color(rgb(colour))
        .text_size(px(10.))
        .child(label)
        .child(scope.control("text", label, true))
        .into_any_element()
}

/// A list row's look, selected or not.
fn selected_look(d: gpui::Stateful<gpui::Div>, selected: bool) -> gpui::Stateful<gpui::Div> {
    let t = tokens();
    if selected {
        d.bg(rgb(t.accent)).text_color(rgb(t.on_accent))
    } else {
        d.text_color(rgb(t.text_primary))
            .hover(|h| h.bg(rgb(t.surface_raised)))
    }
}

impl Focusable for ManualWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ManualWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens();
        let mut scope = RegistryScope::root(&self.registry);
        let side = self.side(&mut scope, window, cx);
        let page = self.page(&mut scope, cx);
        let copy = self.copy_at(None, &mut scope.container(), cx);
        crate::co_producer::probe::watch_input(div())
            .id("manual")
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            // Any key closes Show ›'s menu copy; Escape goes no further.
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if this.close_copy(cx) && e.keystroke.key == "escape" {
                    cx.stop_propagation();
                }
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|this, _: &ManualPreviousResult, _, cx| {
                this.move_selection(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &ManualNextResult, _, cx| {
                this.move_selection(1, cx);
            }))
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(crate::settings_window::background()))
            .text_color(rgb(t.text_primary))
            .text_size(px(13.))
            .child(side)
            .child(page)
            .children(copy)
    }
}

/// The copy's rows for a menu's `items`; `lit` the highlighted item's
/// rows from this list down. Choosing an item runs it as its menu would.
fn copy_entries(items: &[ItemSpec], lit: Option<&[usize]>) -> Vec<CascadeEntry> {
    items
        .iter()
        .enumerate()
        .map(|(row, item)| match item {
            ItemSpec::Separator => CascadeEntry::Separator,
            ItemSpec::Heading(title) => CascadeEntry::Heading(title.clone()),
            ItemSpec::Command {
                id,
                title,
                keys,
                enabled,
                checked,
            } => {
                let id = *id;
                CascadeEntry::Command {
                    title: title.clone(),
                    keys: keys.clone(),
                    checked: *checked,
                    enabled: *enabled,
                    lit: lit == Some(&[row][..]),
                    command: id,
                    pick: Rc::new(move |_, cx| run_menu_action(menus::action_for(id), cx)),
                }
            }
            ItemSpec::Template { name, enabled } => {
                let action = menus::RunModifyTemplate {
                    name: name.clone().into(),
                };
                CascadeEntry::Command {
                    title: name.clone(),
                    keys: None,
                    checked: None,
                    enabled: *enabled,
                    lit: false,
                    command: "modify.template",
                    pick: Rc::new(move |_, cx| run_menu_action(Box::new(action.clone()), cx)),
                }
            }
            ItemSpec::Submenu {
                title,
                enabled,
                items,
            } => CascadeEntry::Submenu {
                title: title.clone(),
                enabled: *enabled,
                help: None,
                items: copy_entries(
                    items,
                    lit.filter(|l| l.len() > 1 && l[0] == row).map(|l| &l[1..]),
                ),
            },
        })
        .collect()
}

/// Dispatches `action` app-wide on a later turn: the pick runs inside the
/// Manual's own update, and the active window (the Manual) cannot be
/// updated again until it ends.
fn defer_dispatch(action: Box<dyn gpui::Action>, cx: &mut App) {
    cx.defer(move |cx| cx.dispatch_action(action.as_ref()));
}

/// Runs a menu item's `action` as the app's menu would: in the front
/// document's window, or app-wide with none.
fn run_menu_action(action: Box<dyn gpui::Action>, cx: &mut App) {
    let app = AppState::global(cx).read(cx);
    let front = app
        .store
        .front()
        .and_then(|d| app.window_of(d))
        .and_then(|w| w.document_window());
    match front {
        Some(w) => {
            let ran = w.update(cx, |_, window, cx| {
                window.activate_window();
                window.dispatch_action(action.boxed_clone(), cx);
            });
            if ran.is_err() {
                defer_dispatch(action, cx);
            }
        }
        None => defer_dispatch(action, cx),
    }
}

/// Show › found a menu item (spec ruling 7): the Manual, opened or
/// fronted, draws a copy of `path`'s menu from `model` with the item
/// highlighted, under `anchor` (else near the page's top left).
pub(crate) fn show_menu_copy(
    model: &MenuModel,
    path: &ItemPath,
    anchor: Option<CopyAnchor>,
    cx: &mut App,
) {
    let Some(spec) = model.menus.get(path.menu) else {
        return;
    };
    let Some(h) = front(cx) else { return };
    // The submenus down to the item's list open (in the copy's rows).
    let open: Vec<usize> = path
        .rows
        .iter()
        .take(path.rows.len().saturating_sub(1))
        .enumerate()
        .map(|(depth, r)| if depth == 0 { r + COPY_LEAD } else { *r })
        .collect();
    let copy = MenuCopy {
        path: path.clone(),
        items: spec.items.clone(),
        anchor,
        open,
        pointed: false,
    };
    h.update(cx, |v, _, cx| {
        v.copy = Some(copy);
        cx.notify();
    })
    .ok();
}

/// The Manual's status line, when it is open: `text`, or none.
pub(crate) fn set_status(text: Option<&str>, cx: &mut App) {
    let Some(h) = open_window(cx) else { return };
    h.update(cx, |v, _, cx| {
        let text = text.map(str::to_owned);
        if v.status != text {
            v.status = text;
            cx.notify();
        }
    })
    .ok();
}

/// Opens the Manual or brings the open one to the front: its handle, or
/// `None` when the window could not open (an alert says why). Call it
/// outside `AppState::update`.
fn front(cx: &mut App) -> Option<WindowHandle<ManualWindow>> {
    let app = AppState::global(cx);
    if let Some(h) = app.read(cx).manual_window {
        if h.update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return Some(h);
        }
        // The window is gone and its handle stale: forget it, open anew.
        app.update(cx, |s, _| s.manual_window = None);
    }
    let bounds = Bounds::centered(None, size(px(OPEN_WIDTH), px(OPEN_HEIGHT)), cx);
    let opened = crate::open_app_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
            titlebar: Some(TitlebarOptions {
                title: Some(TITLE.into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| ManualWindow::new(window, cx)),
    );
    match opened {
        Ok(h) => {
            app.update(cx, |s, cx| {
                s.manual_window = Some(h);
                cx.notify();
            });
            Some(h)
        }
        Err(e) => {
            app.update(cx, |s, cx| {
                s.store.post_alert(vizdaw_app::alerts::AlertItem::new(
                    "Window Failed",
                    e.to_string(),
                ));
                cx.notify();
            });
            crate::alerts::present(cx);
            None
        }
    }
}

/// Help › VizDAW Manual (`help.manual`): opens the Manual, or fronts the
/// open one, at `page` (`slug` or `slug#anchor`) when given.
pub fn open_manual(page: Option<&str>, cx: &mut App) {
    let Some(h) = front(cx) else { return };
    if let Some(page) = page {
        h.update(cx, |v, _, cx| {
            v.go(page, cx);
        })
        .ok();
    }
}

/// Help › Search… (`help.search`): opens the Manual, or fronts the open
/// one, with the cursor in the search field and `query` typed when given.
pub fn open_search(query: Option<&str>, cx: &mut App) {
    let Some(h) = front(cx) else { return };
    h.update(cx, |v, window, cx| v.focus_search(query, window, cx))
        .ok();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use core_control::bindings::Keymap;
    use gpui::{TestAppContext, VisualTestContext, px, size};
    use vizdaw_app::testing::{FakeSession, demo_fake};
    use vizdaw_app::{DocumentModel, DocumentStore};

    use super::{MIN_WIDTH, OPEN_WIDTH, open_manual, open_window, show_menu_copy};
    use crate::help_show::CopyAnchor;
    use crate::menus::{ItemPath, ItemSpec, MenuModel, find_item, menu_model};
    use crate::registry::Element;

    /// The app with the Manual open at `page`, and the menus of a song (the
    /// copy has them on macOS, which draws it with a song open too).
    fn setup(page: &str, cx: &mut TestAppContext) -> MenuModel {
        let store = DocumentStore::new(
            Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
            Box::new(|| Ok(Arc::new(demo_fake()))),
            Box::new(|_| Ok(Arc::new(demo_fake()))),
        );
        cx.update(|cx| {
            crate::install(store, cx);
            open_manual(Some(page), cx);
        });
        let song = DocumentModel::new(Arc::new(demo_fake())).expect("a song");
        menu_model(Some(&song), &Keymap::default())
    }

    /// The commands in a submenu that opens.
    fn nested(model: &MenuModel) -> Vec<(&'static str, ItemPath)> {
        let opens = |path: &ItemPath| {
            let row = &model.menus[path.menu].items[path.rows[0]];
            path.rows.len() > 1 && matches!(row, ItemSpec::Submenu { enabled: true, .. })
        };
        (core_control::registry::COMMANDS.iter())
            .filter_map(|c| Some((c.title, find_item(model, c.id)?)))
            .filter(|(_, path)| opens(path))
            .collect()
    }

    fn resize(wide: f32, high: f32, cx: &mut TestAppContext) {
        let h = cx.update(|cx| open_window(cx)).unwrap();
        VisualTestContext::from_window(h.into(), cx).simulate_resize(size(px(wide), px(high)));
    }

    /// The elements the Manual draws with the copy of `path`'s menu.
    fn copy(
        model: &MenuModel,
        path: &ItemPath,
        anchor: Option<CopyAnchor>,
        cx: &mut TestAppContext,
    ) -> Vec<Element> {
        cx.update(|cx| show_menu_copy(model, path, anchor, cx));
        elements(cx)
    }

    fn elements(cx: &mut TestAppContext) -> Vec<Element> {
        let h = cx.update(|cx| open_window(cx)).unwrap();
        let mut vcx = VisualTestContext::from_window(h.into(), cx);
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
        h.read_with(cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    /// Checks that the item at `path` shows highlighted, whole in a window
    /// `wide` wide, in a list beside its menu or under a heading that says
    /// which it is. Whether it has the heading.
    fn check(els: &[Element], path: &ItemPath, wide: f32) -> bool {
        let titles = &path.titles;
        let (title, of) = (&titles[titles.len() - 1], &titles[titles.len() - 2]);
        // (An item can have its submenu's name.)
        let row = |label: &str, lit: bool| {
            let mut rows = els.iter().filter(|e| e.role == "menuitem");
            rows.find(|e| e.label == label && e.selected == lit)
                .unwrap_or_else(|| panic!("{wide}: no {label} of {titles:?}, lit {lit}"))
        };
        let (item, parent) = (row(title, true), row(of, false));
        let (at, from) = (item.bounds, parent.bounds);
        let inside = at.left() >= px(0.) && at.right() <= px(wide);
        assert!(inside, "{wide}: {titles:?} at {at:?}");
        let beside = at.left() >= from.right() - px(2.) || at.right() <= from.left() + px(2.);
        let heading = els.iter().any(|e| e.role == "text" && &e.label == of);
        assert!(beside != heading, "{wide}: {titles:?} {at:?} {from:?}");
        heading
    }

    /// The copy shows an item in a submenu also where its list has no room
    /// at the menu's right, or (narrower than the window gets with this
    /// typeface) on neither side.
    #[gpui::test]
    fn a_copy_shows_an_item_in_a_submenu_at_any_width(cx: &mut TestAppContext) {
        let model = setup("help", cx);
        let nested = nested(&model);
        assert!(nested.len() > 15, "{}", nested.len());
        for wide in [420., MIN_WIDTH, OPEN_WIDTH] {
            resize(wide, 680., cx);
            let mut headings = 0;
            for (_, path) in &nested {
                headings += usize::from(check(&copy(&model, path, None, cx), path, wide));
            }
            assert_eq!(headings > 0, wide < MIN_WIDTH, "{wide}: {headings}");
        }
    }

    /// The same for a copy that hangs from a link far right in the page.
    #[gpui::test]
    fn a_copy_at_a_link_far_right_shows_its_item(cx: &mut TestAppContext) {
        let model = setup("import-and-export", cx);
        let nested = nested(&model);
        for wide in [MIN_WIDTH, OPEN_WIDTH] {
            resize(wide, 6000., cx);
            let els = elements(cx);
            let links: Vec<&Element> = els.iter().filter(|e| e.role == "link").collect();
            let mut far = 0;
            for (n, link) in links.iter().enumerate() {
                let Some((_, path)) = nested.iter().find(|(title, _)| *title == link.label) else {
                    continue;
                };
                far += usize::from(link.bounds.left() > px(wide * 0.6));
                // (Links count from 1.)
                let els = copy(&model, path, Some(CopyAnchor::Link(n + 1)), cx);
                check(&els, path, wide);
                // It hangs from that link.
                let text = path.text();
                let top = els.iter().find(|e| e.label == text).unwrap().bounds.top();
                let below = top - link.bounds.bottom();
                assert!(below >= px(0.) && below < px(20.), "{below:?}");
            }
            assert!(far > 0 || wide < OPEN_WIDTH, "{wide}: a link far right");
        }
    }
}
