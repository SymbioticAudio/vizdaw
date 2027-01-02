//! The sheet host (slice 7 inventory §7.2-4): one modal sheet per window,
//! drawn over a dimmed window as a centred card with Swift's sheet chrome
//! (the body, then the buttons at the bottom right, the default one
//! highlighted). Esc presses the cancel button, Return the default one,
//! Tab and Shift-Tab move between the sheet's fields, and no key reaches
//! the window while a sheet is up (the focus stays in the sheet; the
//! sheet is drawn outside the window's key context, so no window binding
//! or key handler sees what is typed into its fields). While a sheet's
//! text field edits, the document's bare transport keys are off in every
//! window of the document (Swift `beginTextEditing`). Clicks never reach
//! the window under the dimmed backdrop. The sheet and its buttons are
//! registry elements with Swift's labels. Under the control channel no
//! sheet shows ([`crate::control::channel_on`]).
//!
//! The same card shows an [`Ask`] (a question with buttons): in a sheet
//! ([`AskSheet`]), as the app-level dialog window when no window is open
//! ([`crate::alerts`]), and as GPUI's prompt off macOS
//! ([`use_sheet_prompts`]: GPUI's own Linux prompt has no keys and no
//! theme).

use crate::appearance::ThemedCorners as _;
use futures::channel::oneshot;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, ClickEvent, Context, Div, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, Keystroke, MouseButton,
    ParentElement, PromptButton, PromptHandle, PromptLevel, PromptResponse, Render,
    RenderablePromptHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    div, px, rgb,
};

use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;
use crate::transport_bar::colors;

/// The text-editing owner a sheet's field in window `token` uses (Swift
/// `beginTextEditing`): the document's bare transport keys wait. One per
/// window, so a document's two windows never end each other's.
pub fn sheet_owner(token: vizdaw_app::WindowToken) -> String {
    format!("sheet-{}", token.0)
}

/// The card's width (Swift's sheets are about this wide).
const CARD_WIDTH: f32 = 460.;

/// The colours a sheet or alert card draws, all the current theme's.
/// Swift's sheets and alerts use the system backgrounds, so the card is
/// `surface.window` and its text `text.primary`; the default button takes
/// the accent, a destructive one `state.error` text, and the dimmed document
/// behind is `meter.background` (the one dark token every theme has) at
/// 0.6.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardColours {
    pub background: u32,
    pub text: u32,
    pub border: gpui::Hsla,
    pub default_button: u32,
    pub default_button_text: u32,
    /// A destructive button's text (Swift `role: .destructive`: red text,
    /// the normal face).
    pub destructive_text: u32,
    pub scrim: gpui::Hsla,
}

/// The card's colours now (read at each draw, never kept).
pub fn card_colours() -> CardColours {
    let t = crate::appearance::current();
    CardColours {
        background: t.surface.window.rgb,
        text: t.text.primary.rgb,
        border: crate::arrangement::colors::paint(t.surface.separator),
        default_button: t.accent.accent.rgb,
        default_button_text: t.accent.on_accent.rgb,
        destructive_text: t.state.error.rgb,
        scrim: gpui::Hsla::from(rgb(t.meter.background.rgb)).opacity(0.6),
    }
}

/// What a button does when a key presses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonRole {
    /// Return presses it (Swift `.defaultAction`); drawn highlighted.
    Default,
    /// Esc presses it (Swift `.cancelAction`, `role: .cancel`).
    Cancel,
    /// Return and Esc both press it, drawn as the default: a replace
    /// question's Cancel (controller ruling, slice 7c).
    DefaultCancel,
    /// Drawn as destructive (Swift `role: .destructive`).
    Destructive,
    Plain,
}

/// One button of a sheet or an [`Ask`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetButton {
    pub label: String,
    pub role: ButtonRole,
    pub enabled: bool,
    /// The button's help (Swift `.help`): its tooltip, and its `value` in
    /// the tree.
    pub help: Option<String>,
    /// Its accessibility label when it is not the title (Swift
    /// `.accessibilityLabel`): its label in the tree.
    pub a11y: Option<String>,
}

impl SheetButton {
    pub fn new(label: impl Into<String>, role: ButtonRole) -> Self {
        SheetButton {
            label: label.into(),
            role,
            enabled: true,
            help: None,
            a11y: None,
        }
    }

    /// The same button with `label` as its accessibility label.
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.a11y = Some(label.into());
        self
    }

    /// The same button with `help` as its tooltip.
    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// The same button, shown disabled.
    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }
}

/// The button Return presses: the enabled default one.
pub fn default_index(buttons: &[SheetButton]) -> Option<usize> {
    buttons.iter().position(|b| {
        matches!(b.role, ButtonRole::Default | ButtonRole::DefaultCancel) && b.enabled
    })
}

/// The button Esc presses: the enabled cancel one, or a lone button (an
/// alert's OK).
pub fn cancel_index(buttons: &[SheetButton]) -> Option<usize> {
    buttons
        .iter()
        .position(|b| matches!(b.role, ButtonRole::Cancel | ButtonRole::DefaultCancel) && b.enabled)
        .or_else(|| (buttons.len() == 1 && buttons[0].enabled).then_some(0))
}

/// A sheet a window shows in its [`SheetHost`] (Tasks 4–6 put Project
/// Settings, Relink and Bounce here). Its state lives in the sheet (or in
/// entities it holds); a press answers whether it closes.
pub trait Sheet: 'static {
    /// The sheet's accessibility label (Swift's sheet title): the
    /// registry's `sheet` element.
    fn label(&self) -> String;
    /// The body, above the buttons. Record its controls in `scope`.
    fn render(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
    /// The buttons, in Swift's order (drawn left to right at the bottom
    /// right).
    fn buttons(&self, cx: &App) -> Vec<SheetButton>;
    /// The fields Tab moves between, in order (none: Tab does nothing).
    fn focus_order(&self, _cx: &App) -> Vec<FocusHandle> {
        vec![]
    }
    /// Button `index` was pressed (clicked, or by Return or Esc); true
    /// closes the sheet.
    fn press(&mut self, index: usize, window: &mut Window, cx: &mut App) -> bool;
    /// What its buttons answer now, when that can change while it shows: in
    /// a [`SheetDialog`] a click that began on another question counts for
    /// nothing.
    fn question(&self, _cx: &App) -> String {
        String::new()
    }
    /// The card's width (Swift's sheets are about 460 wide; Relink 540).
    fn width(&self) -> f32 {
        CARD_WIDTH
    }
    /// The card's least height (0: as tall as its body).
    fn min_height(&self) -> f32 {
        0.
    }
    /// The size of its window when it shows in one of its own
    /// ([`SheetDialog`]).
    fn dialog_size(&self, _cx: &App) -> (f32, f32) {
        DIALOG_SIZE
    }
}

/// A window's sheet, if one is up.
pub struct SheetHost {
    sheet: Option<Box<dyn Sheet>>,
    /// The card's focus: the sheet keeps the keyboard inside it.
    focus: FocusHandle,
    /// A field of the sheet has the keyboard (the document's transport
    /// keys are off).
    editing: bool,
}

impl SheetHost {
    pub fn new(cx: &mut App) -> Self {
        SheetHost {
            sheet: None,
            focus: cx.focus_handle(),
            editing: false,
        }
    }

    /// A field of the sheet has the keyboard (its window's owner holds the
    /// document's keys off).
    pub fn editing(&self) -> bool {
        self.editing
    }

    pub fn is_up(&self) -> bool {
        self.sheet.is_some()
    }

    /// The label of the sheet showing.
    pub fn label(&self) -> Option<String> {
        self.sheet.as_ref().map(|s| s.label())
    }

    /// The card's focus handle (a sheet with no field keeps it).
    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }
}

impl DocumentWindow {
    /// Shows `sheet` over this window. Refused (handed back) while another
    /// sheet is up (one per window) or while the control channel is on (no
    /// sheet ever shows then).
    pub fn show_sheet(
        &mut self,
        sheet: Box<dyn Sheet>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Box<dyn Sheet>> {
        if self.sheet.is_up() || crate::control::channel_on(cx) {
            return Err(sheet);
        }
        // What the keyboard was doing in the window ends here.
        self.cancel_field(window, cx);
        self.sheet_opened(cx);
        self.sheet.sheet = Some(sheet);
        window.focus(&self.sheet.focus, cx);
        cx.notify();
        Ok(())
    }

    /// The label of the sheet showing in this window.
    pub fn sheet_label(&self) -> Option<String> {
        self.sheet.label()
    }

    /// Presses the sheet's button `index` (an enabled one): the sheet
    /// answers, and closes if it says so.
    pub fn press_sheet_button(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sheet.press(index, window, cx) {
            self.sheet_closed(window, cx);
        }
        cx.notify();
    }

    /// Takes the sheet down without a press (the app's own: the Relink
    /// sheet goes once nothing is left to relink).
    pub fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.sheet.take().is_some() {
            self.sheet_closed(window, cx);
            cx.notify();
        }
    }

    fn sheet_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_sheet_editing(false, cx);
        window.focus(&self.focus, cx);
        // What waited for the window (an alert, another offer) shows.
        cx.defer(crate::alerts::present);
    }

    /// A key while a sheet is up (the keystroke interceptor's call): Esc
    /// and Return press the cancel and default buttons, Tab moves between
    /// the sheet's fields; any other key goes on only when the sheet has
    /// the keyboard (to its field). True: the key stops here.
    pub(crate) fn sheet_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.sheet.key(key, window, cx) {
            SheetKey::Press(i) => {
                // The Return that closes a sheet, still held, turns no step
                // on or off in the Step Editor behind it.
                if key.key == "enter" {
                    self.step_key_down = Some("pattern.toggle_step".into());
                }
                self.press_sheet_button(i, window, cx);
                true
            }
            SheetKey::Stop => true,
            SheetKey::Pass => false,
        }
    }

    fn set_sheet_editing(&mut self, editing: bool, cx: &mut Context<Self>) {
        if self.sheet.editing == editing {
            return;
        }
        self.sheet.editing = editing;
        let doc = self.doc();
        let owner = sheet_owner(self.token());
        crate::app_state::AppState::global(cx).update(cx, |s, cx| {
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

    /// The sheet over the window, if one is up: a dimmed backdrop that
    /// takes every click, and the card. Recorded in `scope` (the root's
    /// last container, so the window's own paths stay put).
    pub(crate) fn render_sheet(
        &mut self,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sheet.sheet.as_ref()?;
        // A field inside the card has the keyboard: the document's keys
        // are off.
        let editing =
            self.sheet.focus.contains_focused(window, cx) && !self.sheet.focus.is_focused(window);
        self.set_sheet_editing(editing, cx);
        render_card(
            |v: &mut Self| &mut v.sheet,
            self,
            scope,
            window,
            cx,
            |v, i, window, cx| v.press_sheet_button(i, window, cx),
        )
    }
}

/// What a key does while a sheet is up.
pub(crate) enum SheetKey {
    /// It goes on (to the sheet's field, or no sheet is up).
    Pass,
    /// It stops here, having done what it does (Tab moved the focus).
    Stop,
    /// It presses this button (Esc's or Return's).
    Press(usize),
}

impl SheetHost {
    /// Presses the sheet's button `index` (an enabled one): the sheet
    /// answers; true when it closed (it is taken down then).
    pub(crate) fn press(&mut self, index: usize, window: &mut Window, cx: &mut App) -> bool {
        let Some(mut sheet) = self.sheet.take() else {
            return false;
        };
        let enabled = sheet.buttons(cx).get(index).is_some_and(|b| b.enabled);
        let close = enabled && sheet.press(index, window, cx);
        if !close {
            self.sheet = Some(sheet);
        }
        close
    }

    /// Records whether a field of the sheet has the keyboard; true when
    /// that changed.
    pub(crate) fn set_editing(&mut self, editing: bool) -> bool {
        let changed = self.editing != editing;
        self.editing = editing;
        changed
    }

    /// A field inside the card has the keyboard (not the card itself).
    pub(crate) fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.sheet.is_some()
            && self.focus.contains_focused(window, cx)
            && !self.focus.is_focused(window)
    }

    /// Takes the sheet down without a press; true if one was up.
    pub(crate) fn take_down(&mut self) -> bool {
        self.sheet.take().is_some()
    }

    /// Puts `sheet` up and gives it the keyboard.
    pub(crate) fn put_up(&mut self, sheet: Box<dyn Sheet>, window: &mut Window, cx: &mut App) {
        self.sheet = Some(sheet);
        window.focus(&self.focus, cx);
    }

    /// A key while a sheet is up: Esc and Return press the cancel and
    /// default buttons, Tab moves between the sheet's fields; any other
    /// key goes on only when the sheet has the keyboard (to its field).
    pub(crate) fn key(&self, key: &Keystroke, window: &mut Window, cx: &mut App) -> SheetKey {
        let Some(sheet) = &self.sheet else {
            return SheetKey::Pass;
        };
        // A prompt drawn over the sheet has the keyboard.
        if window.has_active_prompt() {
            return SheetKey::Pass;
        }
        let m = &key.modifiers;
        let bare = !(m.control || m.alt || m.platform || m.function);
        match key.key.as_str() {
            "escape" if bare && !m.shift => {
                cancel_index(&sheet.buttons(cx)).map_or(SheetKey::Stop, SheetKey::Press)
            }
            "enter" if bare && !m.shift => {
                default_index(&sheet.buttons(cx)).map_or(SheetKey::Stop, SheetKey::Press)
            }
            "tab" if bare => {
                let order = sheet.focus_order(cx);
                if !order.is_empty() {
                    let at = order.iter().position(|f| f.is_focused(window));
                    let n = order.len();
                    let next = match (at, m.shift) {
                        (Some(i), false) => (i + 1) % n,
                        (Some(i), true) => (i + n - 1) % n,
                        (None, false) => 0,
                        (None, true) => n - 1,
                    };
                    window.focus(&order[next], cx);
                    window.refresh();
                }
                SheetKey::Stop
            }
            _ => {
                if self.focus.contains_focused(window, cx) {
                    return SheetKey::Pass;
                }
                // The keyboard got out of the sheet: back in, and the key
                // does nothing.
                window.focus(&self.focus, cx);
                SheetKey::Stop
            }
        }
    }
}

/// The sheet of `view`'s host (`host` finds it), if one is up: a dimmed
/// backdrop that takes every click, and the card, its buttons wired to
/// `press`. Recorded in `scope` (the root's last container, so the
/// window's own paths stay put).
pub(crate) fn render_card<V: 'static>(
    host: fn(&mut V) -> &mut SheetHost,
    view: &mut V,
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut Context<V>,
    press: fn(&mut V, usize, &mut Window, &mut Context<V>),
) -> Option<AnyElement> {
    let mut sheet = host(view).sheet.take()?;
    let width = sheet.width();
    let min_height = sheet.min_height();
    let buttons = sheet.buttons(cx);
    let mut card_scope = scope.container();
    let body = sheet.render(&mut card_scope.container(), window, cx);
    // After the body: a sheet's title can follow what it drew (the
    // report sheet's).
    let label = sheet.label();
    let mut row_scope = card_scope.container();
    let row = buttons_row(&buttons, &mut row_scope, |i, b| {
        b.on_click(cx.listener(move |this, _, window, cx| {
            press(this, i, window, cx);
            cx.stop_propagation();
        }))
    });
    let h = host(view);
    h.sheet = Some(sheet);
    let card = card()
        .w(px(width))
        .min_h(px(min_height))
        .id("sheet-card")
        .track_focus(&h.focus)
        .child(body)
        .child(row)
        .child(card_scope.this("sheet", &label, true));
    Some(backdrop().child(card).into_any_element())
}

/// The dimmed backdrop over a window, taking every click.
fn backdrop() -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .bg(card_colours().scrim)
        .flex()
        .items_center()
        .justify_center()
}

/// The card's look.
fn card() -> Div {
    div()
        .relative()
        .w(px(CARD_WIDTH))
        .max_w_full()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .round_lg()
        .border_1()
        .border_color(card_colours().border)
        .bg(rgb(card_colours().background))
        .text_color(rgb(card_colours().text))
        .text_sm()
        .cursor_default()
}

/// The buttons at the card's bottom right, each recorded in `scope` and
/// wired by `wire` (an enabled one only).
fn buttons_row(
    buttons: &[SheetButton],
    scope: &mut RegistryScope,
    mut wire: impl FnMut(usize, Stateful<Div>) -> Stateful<Div>,
) -> Div {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .children(buttons.iter().enumerate().map(|(i, b)| {
            let face = button_face(i, b).child(scope.control_with(
                "button",
                b.a11y.as_deref().unwrap_or(&b.label),
                b.enabled,
                b.help.as_deref(),
                false,
            ));
            if b.enabled { wire(i, face) } else { face }
        }))
}

pub(crate) fn button_face(i: usize, b: &SheetButton) -> Stateful<Div> {
    let k = card_colours();
    let (background, face_text) = match b.role {
        ButtonRole::Default | ButtonRole::DefaultCancel if b.enabled => {
            (k.default_button, k.default_button_text)
        }
        ButtonRole::Destructive if b.enabled => (colors::button(), k.destructive_text),
        _ => (colors::button(), colors::text()),
    };
    div()
        .id(("sheet-button", i))
        .relative()
        .h(px(28.))
        .min_w(px(80.))
        .px_3()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .round_md()
        .bg(rgb(background))
        .text_color(rgb(if b.enabled {
            face_text
        } else {
            colors::disabled()
        }))
        .when(b.enabled, |d| d.cursor_pointer())
        .when_some(b.help.clone(), with_help)
        .child(b.label.clone())
}

/// `d` with `help` as its tooltip (Swift `.help`).
pub(crate) fn with_help(d: Stateful<Div>, help: impl Into<SharedString>) -> Stateful<Div> {
    let help = help.into();
    d.tooltip(move |_, cx| {
        let help = help.clone();
        cx.new(|_| HelpTip(help)).into()
    })
}

/// A button's help, shown while the pointer rests on it.
struct HelpTip(SharedString);

impl Render for HelpTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        help_tip(self.0.clone())
    }
}

/// What a tooltip that says `help` looks like.
pub(crate) fn help_tip(help: SharedString) -> Div {
    div()
        .max_w(px(280.))
        .px_2()
        .py_1()
        .round_md()
        .border_1()
        .border_color(colors::border())
        .bg(rgb(card_colours().background))
        .text_color(rgb(colors::text()))
        .text_xs()
        .child(help)
}

// ---------------------------------------------------------------------
// Asks: a question with buttons

/// A question with buttons (Swift's `NSAlert`s and SwiftUI `.alert`s):
/// the bold message, the informative text, the buttons in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub level: PromptLevel,
    pub message: String,
    pub detail: Option<String>,
    pub buttons: Vec<SheetButton>,
}

impl Ask {
    /// An alert: its title, its message, and OK.
    pub fn alert(level: PromptLevel, title: &str, message: &str) -> Ask {
        Ask {
            level,
            message: title.to_owned(),
            detail: (!message.is_empty()).then(|| message.to_owned()),
            buttons: vec![SheetButton::new("OK", ButtonRole::Default)],
        }
    }

    /// A question with `labels` as its buttons: the first the default, a
    /// "Cancel" the cancel one (as GPUI's prompt takes them).
    pub fn with_labels(
        level: PromptLevel,
        message: &str,
        detail: Option<&str>,
        labels: &[&str],
    ) -> Ask {
        let buttons: Vec<PromptButton> = labels.iter().map(|l| PromptButton::from(*l)).collect();
        Ask::from_prompt(level, message, detail, &buttons)
    }

    /// A replace question (`message`, `detail`): Cancel first, the
    /// default (Return) and Esc's; Replace destructive, so it must be
    /// clicked. Read the answer with [`Ask::replaces`].
    pub fn replace(message: &str, detail: Option<&str>) -> Ask {
        let [cancel, replace] = vizdaw_app::panels::REPLACE_ANSWERS;
        Ask {
            level: PromptLevel::Warning,
            message: message.to_owned(),
            detail: detail.map(str::to_owned),
            buttons: vec![
                SheetButton::new(cancel, ButtonRole::DefaultCancel),
                SheetButton::new(replace, ButtonRole::Destructive),
            ],
        }
    }

    /// The role of button `i` (an answer), if there is one.
    pub fn role_of(&self, i: usize) -> Option<ButtonRole> {
        self.buttons.get(i).map(|b| b.role)
    }

    /// Whether answer `i` is a replace question's Replace (by its role,
    /// never by its place).
    pub fn replaces(&self, i: usize) -> bool {
        self.role_of(i) == Some(ButtonRole::Destructive)
    }

    /// A disabled button cannot be shown by the platform's prompt: the
    /// ask shows as a sheet.
    pub fn needs_sheet(&self) -> bool {
        self.buttons.iter().any(|b| !b.enabled)
    }

    /// The buttons as GPUI's prompt takes them (the cancel one is Esc's on
    /// macOS; the first is Return's). A default Cancel comes first: for
    /// macOS's own prompt (`native`) as a plain button, so it keeps
    /// Return (NSAlert gives Esc to a button titled Cancel); for the
    /// sheet card as the cancel one, which [`Ask::from_prompt`] reads back
    /// as the default Cancel.
    pub fn prompt_buttons(&self, native: bool) -> Vec<PromptButton> {
        self.buttons
            .iter()
            .map(|b| match b.role {
                ButtonRole::Cancel => PromptButton::cancel(b.label.clone()),
                ButtonRole::DefaultCancel if !native => PromptButton::cancel(b.label.clone()),
                _ => PromptButton::new(b.label.clone()),
            })
            .collect()
    }

    /// The ask GPUI's prompt builder is handed (the first button is the
    /// default, a Cancel one the cancel).
    pub fn from_prompt(
        level: PromptLevel,
        message: &str,
        detail: Option<&str>,
        buttons: &[PromptButton],
    ) -> Ask {
        Ask {
            level,
            message: message.to_owned(),
            detail: detail.map(str::to_owned),
            buttons: buttons
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    // A Cancel first is the default too (a replace
                    // question, [`Ask::prompt_buttons`]).
                    let role = if b.is_cancel() && i == 0 && buttons.len() > 1 {
                        ButtonRole::DefaultCancel
                    } else if b.is_cancel() {
                        ButtonRole::Cancel
                    } else if i == 0 {
                        ButtonRole::Default
                    } else {
                        ButtonRole::Plain
                    };
                    SheetButton::new(b.label().to_string(), role)
                })
                .collect(),
        }
    }

    /// The message and informative text, recorded as texts.
    fn body(&self, scope: &mut RegistryScope) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .relative()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(self.message.clone())
                    .child(scope.control("text", &self.message, true)),
            )
            .children(self.detail.as_ref().map(|d| {
                div()
                    .relative()
                    .text_color(rgb(colors::dim()))
                    .child(d.clone())
                    .child(scope.control("text", d, true))
            }))
    }
}

/// An [`Ask`] in a window's sheet: a press answers its index and closes
/// it. Dropped unanswered (its window closed), the answer is cancelled.
pub struct AskSheet {
    ask: Ask,
    answer: Option<oneshot::Sender<usize>>,
}

impl AskSheet {
    pub fn new(ask: Ask) -> (AskSheet, oneshot::Receiver<usize>) {
        let (tx, rx) = oneshot::channel();
        (
            AskSheet {
                ask,
                answer: Some(tx),
            },
            rx,
        )
    }
}

impl Sheet for AskSheet {
    fn label(&self) -> String {
        self.ask.message.clone()
    }

    fn render(&mut self, scope: &mut RegistryScope, _: &mut Window, _: &mut App) -> AnyElement {
        self.ask.body(scope).into_any_element()
    }

    fn buttons(&self, _: &App) -> Vec<SheetButton> {
        self.ask.buttons.clone()
    }

    fn press(&mut self, index: usize, _: &mut Window, _: &mut App) -> bool {
        if let Some(tx) = self.answer.take() {
            tx.send(index).ok();
        }
        true
    }
}

/// The key an [`Ask`] card answers to: Return its default button, Esc
/// its cancel one.
fn ask_key(ask: &Ask, key: &Keystroke) -> Option<usize> {
    let m = &key.modifiers;
    if m.control || m.alt || m.platform || m.function || m.shift {
        return None;
    }
    match key.key.as_str() {
        "enter" => default_index(&ask.buttons),
        "escape" => cancel_index(&ask.buttons),
        _ => None,
    }
}

// ---------------------------------------------------------------------
// The app-level dialog window (no window is open)

/// A small window showing one [`Ask`] when no window is open (GPUI has no
/// window-less alert; Swift's store alerts were app-modal `NSAlert`s).
/// A press answers and closes it; closing it presses the cancel button
/// (an alert's OK), or answers nothing.
pub struct AskDialog {
    ask: Ask,
    answer: Option<oneshot::Sender<usize>>,
    focus: FocusHandle,
}

/// The dialog window's size.
pub const DIALOG_SIZE: (f32, f32) = (480., 220.);

impl AskDialog {
    /// Opens the dialog window for `ask`: its handle and the answer.
    pub fn open(
        ask: Ask,
        cx: &mut App,
    ) -> Option<(gpui::WindowHandle<AskDialog>, oneshot::Receiver<usize>)> {
        let (tx, rx) = oneshot::channel();
        let bounds =
            gpui::Bounds::centered(None, gpui::size(px(DIALOG_SIZE.0), px(DIALOG_SIZE.1)), cx);
        let title = ask.message.clone();
        let handle = crate::open_app_window(
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                is_resizable: false,
                ..Default::default()
            },
            move |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                let weak_ok = cx.new(|_| AskDialog {
                    ask,
                    answer: Some(tx),
                    focus,
                });
                let weak = weak_ok.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, |d, _| {
                        if let Some(i) = cancel_index(&d.ask.buttons)
                            && let Some(tx) = d.answer.take()
                        {
                            tx.send(i).ok();
                        }
                    })
                    .ok();
                    true
                });
                weak_ok
            },
        )
        .ok()?;
        handle
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        Some((handle, rx))
    }

    /// The ask it shows.
    pub fn ask(&self) -> &Ask {
        &self.ask
    }

    /// Presses button `index` (an enabled one): answers, and the window
    /// closes.
    pub fn press(&mut self, index: usize, window: &mut Window) {
        if !self.ask.buttons.get(index).is_some_and(|b| b.enabled) {
            return;
        }
        if let Some(tx) = self.answer.take() {
            tx.send(index).ok();
        }
        window.remove_window();
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = ask_key(&self.ask, &e.keystroke) {
            self.press(i, window);
            cx.stop_propagation();
        }
    }
}

impl Render for AskDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let registry = crate::registry::SharedRegistry::default();
        let mut scope = RegistryScope::root(&registry);
        let row = buttons_row(&self.ask.buttons, &mut scope.container(), |i, b| {
            b.on_click(cx.listener(move |this, _, window, _| this.press(i, window)))
        });
        crate::co_producer::probe::watch_input(div())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .p_4()
            .bg(rgb(card_colours().background))
            .text_color(rgb(colors::text()))
            .text_sm()
            .child(self.ask.body(&mut scope.container()))
            .child(row)
    }
}

// ---------------------------------------------------------------------
// A sheet in a dialog window of its own (no window is open)

/// A [`Sheet`] in a small window of its own, for when no document window
/// is open (the New Project format panel, shown before its window
/// exists): the sheet's body and buttons, its keys as over a window
/// ([`SheetHost::key`]). A press that closes the sheet closes the window;
/// closing the window presses the cancel button.
pub struct SheetDialog {
    host: SheetHost,
    /// The question that showed when the mouse went down on a button.
    pressed: Option<String>,
    registry: crate::registry::SharedRegistry,
    /// It draws again when the app's state changes.
    _state: Option<gpui::Subscription>,
}

impl SheetDialog {
    /// Opens the dialog window showing `sheet`.
    pub fn open(sheet: Box<dyn Sheet>, cx: &mut App) -> Option<gpui::WindowHandle<SheetDialog>> {
        let (width, height) = sheet.dialog_size(cx);
        let bounds = gpui::Bounds::centered(None, gpui::size(px(width), px(height)), cx);
        let title = sheet.label();
        let handle = crate::open_app_window(
            cx,
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                is_resizable: false,
                ..Default::default()
            },
            move |window, cx| {
                let mut host = SheetHost::new(cx);
                host.put_up(sheet, window, cx);
                let dialog = cx.new(|cx| SheetDialog {
                    host,
                    pressed: None,
                    registry: Default::default(),
                    _state: crate::app_state::AppState::try_global(cx)
                        .map(|s| cx.observe(&s, |_, _, cx| cx.notify())),
                });
                let weak = dialog.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |d, cx| {
                        if let Some(mut sheet) = d.host.sheet.take()
                            && let Some(i) = cancel_index(&sheet.buttons(cx))
                        {
                            sheet.press(i, window, cx);
                        }
                    })
                    .ok();
                    true
                });
                dialog
            },
        )
        .ok()?;
        handle
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        Some(handle)
    }

    /// The label of the sheet it shows.
    pub fn label(&self) -> Option<String> {
        self.host.label()
    }

    /// What it drew last frame.
    pub fn registry(&self) -> &crate::registry::SharedRegistry {
        &self.registry
    }

    /// Presses the sheet's button `index` (an enabled one); the window
    /// closes when the sheet does.
    pub fn press(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.host.press(index, window, cx) {
            window.remove_window();
        }
        cx.notify();
    }

    /// A click on button `index`. Only the first of a multiple click counts,
    /// and only on the question it began on: the button may say something
    /// else by now.
    fn clicked(
        &mut self,
        index: usize,
        click: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let began = self.pressed.take();
        let now = self.host.sheet.as_ref().map(|s| s.question(cx));
        if click.click_count() <= 1 && began == now {
            self.press(index, window, cx);
        }
    }

    /// A key, before any binding or field sees it ([`install`]). True: it
    /// stops here.
    fn sheet_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.host.key(key, window, cx) {
            SheetKey::Press(i) => {
                self.press(i, window, cx);
                true
            }
            SheetKey::Stop => true,
            SheetKey::Pass => false,
        }
    }
}

impl Render for SheetDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = RegistryScope::root(&self.registry);
        let mut card = root.container();
        let mut body = None;
        let mut buttons = vec![];
        let mut label = String::new();
        let mut question = String::new();
        if let Some(mut sheet) = self.host.sheet.take() {
            label = sheet.label();
            question = sheet.question(cx);
            buttons = sheet.buttons(cx);
            body = Some(sheet.render(&mut card.container(), window, cx));
            self.host.sheet = Some(sheet);
        }
        let row = buttons_row(&buttons, &mut card.container(), |i, b| {
            let question = question.clone();
            b.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| this.pressed = Some(question.clone())),
            )
            .on_click(cx.listener(move |this, e, window, cx| this.clicked(i, e, window, cx)))
        });
        crate::co_producer::probe::watch_input(div())
            .relative()
            .track_focus(&self.host.focus)
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .p_4()
            .bg(rgb(card_colours().background))
            .text_color(rgb(colors::text()))
            .text_sm()
            .children(body)
            .child(row)
            .child(card.this("sheet", &label, true))
    }
}

// ---------------------------------------------------------------------
// GPUI's prompts off macOS

/// GPUI's prompts drawn as the sheet card (off macOS, where the platform
/// has no prompt and GPUI's own fallback has no keys): Return presses the
/// first button, Esc the Cancel one.
pub fn use_sheet_prompts(cx: &mut App) {
    cx.set_prompt_builder(prompt_card);
    cx.set_global(SheetPrompts);
}

/// GPUI's prompts are drawn as the sheet card ([`use_sheet_prompts`]).
struct SheetPrompts;

impl gpui::Global for SheetPrompts {}

/// Whether GPUI's prompts go to macOS's own prompt (not the sheet card).
pub(crate) fn native_prompts(cx: &App) -> bool {
    cfg!(target_os = "macos") && !cx.has_global::<SheetPrompts>()
}

fn prompt_card(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    buttons: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let ask = Ask::from_prompt(level, message, detail, buttons);
    let view = cx.new(|cx| PromptCard {
        ask,
        focus: cx.focus_handle(),
    });
    handle.with_view(view, window, cx)
}

/// A GPUI prompt drawn as the sheet card.
pub struct PromptCard {
    ask: Ask,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for PromptCard {}

impl Focusable for PromptCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PromptCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let registry = crate::registry::SharedRegistry::default();
        let mut scope = RegistryScope::root(&registry);
        let row = buttons_row(&self.ask.buttons, &mut scope.container(), |i, b| {
            b.on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(PromptResponse(i));
                cx.stop_propagation();
            }))
        });
        let body = self.ask.body(&mut scope.container());
        backdrop().child(
            card()
                .id("prompt-card")
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    if let Some(i) = ask_key(&this.ask, &e.keystroke) {
                        cx.emit(PromptResponse(i));
                        cx.stop_propagation();
                    }
                }))
                .child(body)
                .child(row),
        )
    }
}

/// Whether `window` is still open and still shows the sheet `label`: a
/// panel answered from a sheet starts its work only then (the window, or
/// its sheet, may have gone while the panel was up).
pub(crate) fn sheet_is(window: AnyWindowHandle, label: &str, cx: &App) -> bool {
    window
        .downcast::<DocumentWindow>()
        .and_then(|w| w.read(cx).ok())
        .is_some_and(|v| v.sheet_label().as_deref() == Some(label))
}

/// Keeps every key of a window with a sheet up inside the sheet
/// ([`DocumentWindow::sheet_key`], and the Settings and Media Pool windows'
/// and [`SheetDialog`]'s). Interceptors run before any binding matches.
pub fn install(cx: &mut App) {
    cx.intercept_keystrokes(|e, window, cx| {
        // The Settings window's sheet (Add Surface) keeps its keys the
        // same way.
        if let Some(Some(root)) = window.root::<crate::settings_window::SettingsWindow>() {
            if crate::file_panels::is_up(cx) {
                if root.read(cx).sheet_label().is_some() {
                    cx.stop_propagation();
                }
                return;
            }
            if root.update(cx, |v, cx| v.sheet_key(&e.keystroke, window, cx)) {
                cx.stop_propagation();
            }
            return;
        }
        // The Media Pool window's sheets (Rename Media, the Delete question,
        // the copies offer) keep theirs the same way.
        if let Some(Some(root)) = window.root::<crate::media_pool::window::MediaPoolWindow>() {
            if crate::file_panels::is_up(cx) {
                if root.read(cx).sheet_label().is_some() {
                    cx.stop_propagation();
                }
                return;
            }
            if root.update(cx, |v, cx| v.sheet_key(&e.keystroke, window, cx)) {
                cx.stop_propagation();
            }
            return;
        }
        // A sheet in a dialog window of its own.
        if let Some(Some(root)) = window.root::<SheetDialog>() {
            if crate::file_panels::is_up(cx)
                || root.update(cx, |v, cx| v.sheet_key(&e.keystroke, window, cx))
            {
                cx.stop_propagation();
            }
            return;
        }
        let Some(Some(root)) = window.root::<DocumentWindow>() else {
            return;
        };
        // A file panel is up: GPUI runs every interceptor, so the keys the
        // panel's stopped (and its own Esc) still arrive here. The sheet
        // under it presses nothing; its keys stay in it.
        if crate::file_panels::is_up(cx) {
            if root.read(cx).sheet_label().is_some() {
                cx.stop_propagation();
            }
            return;
        }
        if root.update(cx, |v, cx| v.sheet_key(&e.keystroke, window, cx)) {
            cx.stop_propagation();
        }
    })
    .detach();
}
