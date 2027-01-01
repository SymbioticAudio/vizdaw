//! The looper's panel (looper design, "The panel"; `docs/mockups/looper.html`):
//! two cards with a ring each and a bar with Stop and the options. What it
//! shows is `vizdaw_app::looper`'s [`LooperPanel`]; this draws it, in the
//! current theme's colours, corners and typefaces at each draw.
//!
//! - **A ring** is its loop's button. It sends at the press, not at the
//!   click, so that the loop is not late by the length of a click.
//! - **Stop** sends at the press too; held for
//!   [`HOLD_TO_CLEAR`](model::HOLD_TO_CLEAR) it then clears both loops.
//!   Letting go, leaving the button, and losing the window or the panel
//!   end the hold.
//! - **A level** drags along its track, a double-click sets 0 dB, and the
//!   arrow keys step it when it is focused (⇧ ten steps).
//! - **Output**, at a card's foot, opens its menu upward.
//! - Every control sends its command through [`PluginWindowView::send`].
//! - **For screen readers** each control has a role, a name and a state,
//!   in `ui.tree` and in the system's tree; [`Status`] says a loop's new
//!   state.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Context, Element, ElementId, FocusHandle,
    FontWeight, GlobalElementId, Hsla, InspectorElementId, InteractiveElement, IntoElement,
    KeyDownEvent, LayoutId, LineCap, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    PathBuilder, PathStyle, Pixels, Point, Role, SharedString, Stateful,
    StatefulInteractiveElement, StrokeOptions, Style, Styled, Task, Toggled, WeakEntity, Window,
    accesskit, canvas, div, fill, point, px, relative, rgb, size,
};
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::looper::{
    self as model, Action, BODY, Choice, Control, Ink, Level, LoopCard, LoopId, LoopOutput,
    LooperCommand, LooperPanel, OutputEntry, RING, RingShape,
};
use vizdaw_app::mixer::MixerMath;
use vizdaw_app::theme::{Color, Theme};

use super::view::{Drag, Menu, PluginWindowView, popup_menu, popup_menu_above};
use crate::appearance::{ThemedCorners as _, corner, current, legend_on};
use crate::arrangement::colors::paint;
use crate::cascade_menu::CascadeEntry;
use crate::controls::STEP;
use crate::icons::{SIZE, icon};
use crate::legend::Typed as _;
use crate::popup_list::MARGIN;
use crate::registry::{Does, RegistryScope};
use crate::sheet_host::with_help;

/// A control that is off (the mockup's).
const OFF: f32 = 0.42;
/// The space between the panel's parts and round them.
const GAP: f32 = 8.;
/// The space inside a card.
const PAD: f32 = 12.;
/// A button's corners.
const CORNER: f32 = 3.;

/// What the panel keeps between draws.
#[derive(Default)]
pub(super) struct LooperState {
    /// Counts [`HOLD_TO_CLEAR`](model::HOLD_TO_CLEAR) while Stop is held.
    hold: Option<Task<()>>,
    /// Each level's focus.
    focus: [Option<FocusHandle>; 2],
    /// Where each output was drawn last: its menu has the room above it.
    outputs: [Rc<Cell<Bounds<Pixels>>>; 2],
}

/// What the pointer holds on the panel.
#[derive(Debug, Clone, Copy)]
pub(super) enum LooperDrag {
    /// Stop, which is there.
    Stop(Bounds<Pixels>),
    /// Loop `card`'s level, now at `position` of `track`.
    Level {
        card: usize,
        track: Bounds<Pixels>,
        position: f64,
    },
}

/// The place of `x` on `track`, 0 to 1.
fn place_on(track: Bounds<Pixels>, x: Pixels) -> f64 {
    // The thumb stays inside the track.
    let width = f32::from(track.size.width) - THUMB;
    let at = f32::from(x - track.origin.x) - THUMB / 2.;
    if width > 0. {
        f64::from((at / width).clamp(0., 1.))
    } else {
        0.
    }
}

impl PluginWindowView {
    /// Runs a control's command: the one way out of the panel.
    fn send(&mut self, action: Action, at: Instant, more: bool, cx: &mut Context<Self>) {
        let Some(slot) = self.slot() else {
            return;
        };
        let command = LooperCommand {
            more,
            ..model::command(slot, action, at)
        };
        self.with_plugin(cx, |_, d| model::run(&command, d));
    }

    fn send_now(&mut self, action: Action, cx: &mut Context<Self>) {
        self.send(action, Instant::now(), false, cx);
    }

    /// For a mouse press: it counts from the click.
    fn send_clicked(&mut self, action: Action, cx: &mut Context<Self>) {
        self.send(action, crate::press_time::clicked_at(cx), false, cx);
    }

    fn stop_down(&mut self, place: Bounds<Pixels>, cx: &mut Context<Self>) {
        self.param_up(cx);
        self.send_clicked(Action::Stop, cx);
        self.drag = Some(Drag::Looper(LooperDrag::Stop(place)));
        self.looper.hold = Some(cx.spawn(async move |view, cx| {
            let clock = cx.background_executor().clone();
            clock.timer(model::HOLD_TO_CLEAR).await;
            // If the app stalled, a release may still wait to be handled.
            // It has been once the app ran for a moment without a stall.
            loop {
                let from = clock.now();
                clock.timer(SEEN).await;
                if clock.now().duration_since(from) <= 2 * SEEN {
                    break;
                }
            }
            view.update(cx, |v, cx| {
                if v.stop_held() && v.looper_panel(cx).is_some() {
                    v.drag = None;
                    v.send_now(Action::ClearAll, cx);
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn stop_held(&self) -> bool {
        matches!(self.drag, Some(Drag::Looper(LooperDrag::Stop(_))))
    }

    /// Stop is no longer held, whatever the button does next.
    pub(super) fn end_hold(&mut self, cx: &mut Context<Self>) {
        if self.stop_held() {
            self.drag = None;
            self.looper.hold = None;
            cx.notify();
        }
    }

    /// Loop `card`'s level goes to `position`; the drag goes on if `more`.
    fn set_level(&mut self, card: usize, position: f64, more: bool, cx: &mut Context<Self>) {
        let level = |p: &LooperPanel| p.cards.get(card).map(|c| c.level.action(position));
        if let Some(action) = self.looper_panel(cx).as_deref().and_then(level) {
            self.send(action, Instant::now(), more, cx);
        }
    }

    fn level_down(
        &mut self,
        card: usize,
        track: Bounds<Pixels>,
        x: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.param_up(cx);
        let position = place_on(track, x);
        self.drag = Some(Drag::Looper(LooperDrag::Level {
            card,
            track,
            position,
        }));
        self.set_level(card, position, true, cx);
        cx.notify();
    }

    /// The pointer moved with `drag` held.
    pub(super) fn looper_moved(
        &mut self,
        drag: LooperDrag,
        e: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let (card, track, position) = match drag {
            LooperDrag::Stop(place) => {
                if !place.contains(&e.position) {
                    self.end_hold(cx);
                }
                return;
            }
            LooperDrag::Level {
                card,
                track,
                position,
            } => (card, track, position),
        };
        let to = place_on(track, e.position.x);
        if to != position {
            self.drag = Some(Drag::Looper(LooperDrag::Level {
                card,
                track,
                position: to,
            }));
            self.set_level(card, to, true, cx);
            cx.notify();
        }
    }

    /// The mouse-up of `drag`.
    pub(super) fn looper_up(&mut self, drag: LooperDrag, cx: &mut Context<Self>) {
        match drag {
            LooperDrag::Stop(_) => self.looper.hold = None,
            LooperDrag::Level { card, position, .. } => self.set_level(card, position, false, cx),
        }
        cx.notify();
    }

    /// The looper's panel; `news` is what changed last.
    pub(super) fn looper_view(
        &mut self,
        mut panel: LooperPanel,
        news: &str,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(Drag::Looper(LooperDrag::Level { card, position, .. })) = self.drag
            && let Some(c) = panel.cards.get_mut(card)
        {
            c.level.show(position);
        }
        // A menu that has nothing to offer any more is closed, not hidden.
        if let Some(Menu::LoopOutput(i)) = self.menu
            && panel.cards.get(i).is_none_or(|c| c.output.menu.is_empty())
        {
            self.menu = None;
        }
        let focus = self
            .looper
            .focus
            .each_mut()
            .map(|f| f.get_or_insert_with(|| cx.focus_handle()).clone());
        let mut inner = scope.container();
        let mut d = Draw {
            view: cx.entity().downgrade(),
            t: current(),
            menu: self.menu,
            stop_held: self.stop_held(),
            outputs: self.looper.outputs.clone(),
            scope: &mut inner,
            window,
        };
        let header = d.header(&panel);
        let cards: Vec<AnyElement> = panel
            .cards
            .iter()
            .zip(focus)
            .enumerate()
            .map(|(i, (c, f))| d.card(i, c, f))
            .collect();
        let bar = d.bar(&panel);
        let status = d.status(news);
        div()
            .id("looper-panel")
            .relative()
            .flex_none()
            .w(px(BODY.0 as f32))
            .h(px(BODY.1 as f32))
            .p(px(GAP))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .bg(paint(current().surface.window))
            .text_color(paint(current().text.primary))
            .child(header)
            .child(div().flex_none().flex().gap(px(GAP)).children(cards))
            .child(bar)
            .child(status)
            .into_any_element()
    }
}

/// The theme's colour of `ink`.
fn colour(ink: Ink, t: &Theme) -> Color {
    match ink {
        Ink::Back => t.readout.background,
        Ink::Lit => t.readout.text,
        Ink::Dim => t.text.disabled,
        Ink::Record => t.state.record,
        Ink::Overdub => t.meter.high,
        Ink::Loop(LoopId::One) => t.control.send,
        Ink::Loop(LoopId::Two) => t.control.pan,
    }
}

/// A display's face: the readout's colours in bold capitals of one width.
fn lcd(text_size: f32, t: &Theme) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .bg(paint(t.readout.background))
        .text_color(paint(t.readout.text))
        .font_family(crate::fonts::MONO)
        .font_weight(FontWeight::BOLD)
        .text_size(px(text_size))
        .round_px(CORNER)
}

/// A small heading in the theme's legend face.
fn heading(text: &str, points: f32, t: &Theme) -> gpui::Div {
    let style = vizdaw_app::theme::TypeStyle {
        size: points,
        ..t.type_scale.label
    };
    div()
        .flex_none()
        .whitespace_nowrap()
        .legend_type(style, Some(FontWeight::BOLD))
        .child(text.to_owned())
}

/// `el` as the system's screen reader knows it.
fn said(el: Stateful<gpui::Div>, role: Role, c: &Control) -> Stateful<gpui::Div> {
    let el = el.role(role).aria_label(c.name.clone());
    let el = match role {
        Role::CheckBox | Role::RadioButton => el.aria_toggled(Toggled::from(c.on)),
        _ => el,
    };
    if c.enabled {
        el
    } else {
        el.aria_description("Not available")
    }
}

/// How long the app must run without a stall after the hold's second.
const SEEN: Duration = Duration::from_millis(50);

/// A place that is known once an element is laid out, and what fills the
/// element to learn it.
fn measured() -> (Rc<Cell<Bounds<Pixels>>>, impl IntoElement) {
    let place = Rc::new(Cell::new(Bounds::default()));
    let measure = measure(place.clone());
    (place, measure)
}

/// What fills an element to keep its place in `place`.
fn measure(place: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    let measure = canvas(move |b, _, _| place.set(b), |_, _, _, _| {});
    measure.absolute().top_0().left_0().size_full()
}

/// A level's slider as the system's screen reader knows it: its way from
/// 0 to 1, and the value in words.
fn said_level(el: Stateful<gpui::Div>, l: &Level) -> Stateful<gpui::Div> {
    el.role(Role::Slider)
        .aria_label(l.name.clone())
        .aria_value(l.text.clone())
        .aria_numeric_value(l.position)
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(1.)
        .aria_numeric_value_step(STEP)
}

/// The button that opens an output's menu as the system's screen reader
/// knows it.
fn said_output(el: Stateful<gpui::Div>, o: &LoopOutput, open: bool) -> Stateful<gpui::Div> {
    el.role(Role::Button)
        .aria_label(o.name.clone())
        .aria_value(o.title.clone())
        .aria_expanded(open)
}

/// The ink on a badge of `fill`.
fn ink_on(fill: Color, t: &Theme) -> Hsla {
    rgb(legend_on(t, fill.rgb)).into()
}

/// A menu's least width (`menu_list`).
const MENU_WIDTH: f32 = 160.;
/// Between an output and its menu.
const MENU_GAP: f32 = 3.;
/// The level slider's thumb.
const THUMB: f32 = 16.;

/// One draw of the panel.
struct Draw<'a> {
    view: WeakEntity<PluginWindowView>,
    t: &'static Theme,
    menu: Option<Menu>,
    stop_held: bool,
    outputs: [Rc<Cell<Bounds<Pixels>>>; 2],
    scope: &'a mut RegistryScope,
    window: &'a mut Window,
}

impl Draw<'_> {
    /// A text in a display.
    fn readout(&mut self, name: &str, text: &str, height: f32) -> gpui::Div {
        lcd(12., self.t)
            .h(px(height))
            .px(px(9.))
            .child(text.to_uppercase())
            .child(
                self.scope
                    .control_with("text", name, true, Some(text), false),
            )
    }

    /// A button `c` with a display's face on `ground`, lit while it is on.
    /// Off, face and text fade into the ground as one: `opacity` would fade
    /// the text into the faded face, too weak to read in some themes.
    fn face(&self, c: &Control, height: f32, text_size: f32, ground: Color) -> Stateful<gpui::Div> {
        let (mut text, mut back) = (paint(self.t.readout.text), paint(self.t.readout.background));
        if c.on {
            std::mem::swap(&mut text, &mut back);
        }
        if !c.enabled {
            let ground = paint(ground);
            text = ground.blend(text.opacity(OFF));
            back = ground.blend(back.opacity(OFF));
        }
        let el = lcd(text_size, self.t)
            .id(ElementId::Name(format!("looper:{}", c.name).into()))
            .h(px(height))
            .bg(back)
            .text_color(text);
        if c.enabled { el.cursor_pointer() } else { el }
    }

    /// `el`, sending `c`'s action when clicked.
    fn sending(&self, el: Stateful<gpui::Div>, c: &Control) -> Stateful<gpui::Div> {
        if !c.enabled {
            return el;
        }
        let (view, action) = (self.view.clone(), c.action);
        el.on_click(move |_, _, cx| {
            view.update(cx, |v, cx| v.send_now(action, cx)).ok();
        })
    }

    /// A push button.
    fn button(&mut self, c: &Control) -> Stateful<gpui::Div> {
        let el = self
            .face(c, 26., 12., self.t.surface.panel)
            .px(px(9.))
            .child(c.text.to_uppercase())
            .child(self.scope.control("button", &c.name, c.enabled));
        said(self.sending(el, c), Role::Button, c)
    }

    /// A switch.
    fn toggle(&mut self, c: &Control) -> AnyElement {
        let el = self
            .face(c, 26., 12., self.t.surface.panel)
            .w_full()
            .child(c.text.to_uppercase())
            .child(
                self.scope
                    .control_selected("checkbox", &c.name, c.enabled, None, c.on),
            );
        said(self.sending(el, c), Role::CheckBox, c).into_any_element()
    }

    /// Buttons in one frame, the chosen one lit.
    fn choice(&mut self, c: &Choice) -> AnyElement {
        let mut group = self.scope.container();
        let items: Vec<AnyElement> = c
            .items
            .iter()
            .map(|item| {
                let el = self
                    .face(item, 22., 11., self.t.readout.background)
                    .px(px(7.))
                    .child(item.text.to_uppercase())
                    .child(group.control_selected(
                        "radio",
                        &item.name,
                        item.enabled,
                        None,
                        item.on,
                    ));
                // The one that is lit has nothing to choose.
                let el = if item.on { el } else { self.sending(el, item) };
                said(el, Role::RadioButton, item).into_any_element()
            })
            .collect();
        div()
            .id(ElementId::Name(format!("looper:{}", c.name).into()))
            .role(Role::RadioGroup)
            .aria_label(c.name.clone())
            .relative()
            .flex_none()
            .flex()
            .p(px(2.))
            .bg(paint(self.t.readout.background))
            .round_px(CORNER)
            .children(items)
            .child(group.this("radiogroup", &c.name, true))
            .into_any_element()
    }

    fn header(&mut self, p: &LooperPanel) -> AnyElement {
        let mut row = div()
            .flex_none()
            .h(px(26.))
            .flex()
            .items_center()
            .gap(px(GAP))
            .child(heading("Looper", 15., self.t))
            .child(self.readout("Loops Meet", &p.meet, 26.))
            .child(self.readout("Song Tempo", &p.tempo, 26.))
            .child(div().flex_1());
        if let Some(text) = &p.message {
            let line = div()
                .id("looper:message")
                .relative()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .child(text.clone())
                .child(self.scope.control("text", text, true));
            // It may be cut off: a save error can be long.
            row = row.child(with_help(line, text.clone()));
        }
        if let Some(c) = &p.listen {
            row = row.child(self.button(c));
        }
        row.into_any_element()
    }

    fn card(&mut self, i: usize, c: &LoopCard, focus: FocusHandle) -> AnyElement {
        let t = self.t;
        let head = div()
            .flex_none()
            .h(px(30.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            // Clipping leaves a rounded corner square.
            .rounded_t(px(corner(CORNER)))
            .bg(paint(t.surface.raised))
            .child(
                heading(&c.number, 11., t)
                    .px(px(7.))
                    .py(px(1.))
                    .round_px(2.)
                    .bg(paint(colour(Ink::Loop(c.loop_), t)))
                    .text_color(ink_on(colour(Ink::Loop(c.loop_), t), t)),
            )
            .child(heading(&c.title.to_uppercase(), 11., t))
            .child(div().flex_1())
            .children(c.notice.as_ref().map(|n| {
                div()
                    .relative()
                    .flex_none()
                    .text_size(px(11.))
                    .child(n.clone())
                    .child(self.scope.control_with(
                        "text",
                        &format!("{} Notice", c.title),
                        true,
                        Some(n),
                        false,
                    ))
            }))
            .child(self.readout(&format!("{} Layers", c.title), &c.layers, 20.));
        let ring = self.ring(c);
        let to_track = self.track_button(i, c);
        let side = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(self.button(&c.undo).w_full())
            .child(self.button(&c.redo).w_full())
            .child(self.toggle(&c.reverse))
            .child(self.toggle(&c.half))
            .child(to_track)
            .child(self.button(&c.clear).w_full())
            .child(self.level(i, &c.level, Ink::Loop(c.loop_), focus));
        let units = self.choice(&c.units);
        let line = div()
            .flex_none()
            .h(px(26.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(units)
            .child(div().flex_1())
            .child(self.step(&c.shorter))
            .child(
                self.readout(&format!("{} Length", c.title), &c.length, 26.)
                    .w(px(112.)),
            )
            .child(self.step(&c.longer));
        let output = self.output(i, &c.output);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(paint(t.surface.panel))
            .round_px(CORNER)
            .overflow_hidden()
            .child(head)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(PAD))
                    .py(px(10.))
                    .gap(px(GAP))
                    .child(div().flex().gap(px(PAD)).child(ring).child(side))
                    .child(line)
                    .child(output),
            )
            .children(c.armed.then(|| {
                // The one pressed last: pedals act on it.
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .border_2()
                    .border_color(paint(t.surface.focus_ring))
                    .round_px(CORNER)
            }))
            .into_any_element()
    }

    /// The loop button.
    fn ring(&mut self, c: &LoopCard) -> AnyElement {
        let t = self.t;
        let shapes = c.ring.clone();
        let mut el = div()
            .id(ElementId::Name(format!("looper:{}", c.press.name).into()))
            .relative()
            .flex_none()
            .size(px(RING))
            .rounded_full()
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, _| {
                        for s in &shapes {
                            paint_ring(s, b.origin, t, window);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .text_color(paint(t.readout.text))
                    .font_family(crate::fonts::MONO)
                    .font_weight(FontWeight::BOLD)
                    .child(icon(self.scope, c.icon, 34.))
                    .child(
                        div()
                            .mt(px(5.))
                            .text_size(px(13.))
                            .line_height(px(16.))
                            .child(c.state.to_uppercase()),
                    )
                    .child(
                        div()
                            .mt(px(3.))
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .opacity(0.85)
                            .child(c.hint.to_lowercase()),
                    ),
            )
            .child(self.scope.control_with(
                "button",
                &c.press.name,
                c.press.enabled,
                Some(&c.value()),
                false,
            ));
        el = said(el, Role::Button, &c.press).aria_value(c.value());
        if c.press.enabled {
            let (place, measure) = measured();
            let action = c.press.action;
            let (pressed, asked) = (self.view.clone(), self.view.clone());
            el = el
                .cursor_pointer()
                .child(measure)
                .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
                    let at = e.position - place.get().origin;
                    if model::on_ring((at.x.into(), at.y.into())) {
                        pressed.update(cx, |v, cx| v.send_clicked(action, cx)).ok();
                    }
                })
                .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                    asked.update(cx, |v, cx| v.send_now(action, cx)).ok();
                });
        }
        el.into_any_element()
    }

    /// To Track: with one layer it sends, with more it opens its menu.
    fn track_button(&mut self, i: usize, c: &LoopCard) -> AnyElement {
        if c.track_menu.is_empty() {
            return self.button(&c.to_track).w_full().into_any_element();
        }
        let menu = Menu::LoopToTrack(i);
        let opening = self.view.clone();
        let el = self
            .face(&c.to_track, 26., 12., self.t.surface.panel)
            .w_full()
            .child(c.to_track.text.to_uppercase())
            .child(self.scope.control("button", &c.to_track.name, true))
            .on_click(move |_, _, cx| {
                opening.update(cx, |v, cx| v.toggle_menu(menu, cx)).ok();
            });
        let el = said(el, Role::Button, &c.to_track).aria_expanded(self.menu == Some(menu));
        if self.menu != Some(menu) {
            return el.into_any_element();
        }
        let entries = c
            .track_menu
            .iter()
            .map(|item| {
                let (view, action) = (self.view.clone(), item.action);
                CascadeEntry::item(item.text, move |_, cx: &mut App| {
                    view.update(cx, |v, cx| v.send_now(action, cx)).ok();
                })
            })
            .collect();
        el.children(popup_menu(
            &self.view,
            "looper-to-track",
            entries,
            self.scope,
        ))
        .into_any_element()
    }

    /// Where the loop goes: a display that opens its menu above it, or only
    /// says so where there is nothing to choose.
    fn output(&mut self, i: usize, o: &LoopOutput) -> AnyElement {
        let line = div()
            .relative()
            .flex_none()
            .h(px(26.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(heading("OUTPUT", 10., self.t));
        let face = lcd(12., self.t)
            .id(ElementId::Name(format!("looper:{}", o.name).into()))
            .flex_1()
            .min_w_0()
            .h(px(26.))
            .px(px(10.))
            .gap(px(8.))
            .justify_between()
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(o.text.clone()),
            );
        // It may be cut off: a bus can have a long name.
        let face = with_help(face, o.title.clone());
        if o.menu.is_empty() {
            let said = (self.scope).control_with("text", &o.name, true, Some(&o.title), false);
            return line.child(face.child(said)).into_any_element();
        }
        let menu = Menu::LoopOutput(i);
        let open = self.menu == Some(menu);
        let opening = self.view.clone();
        let place = self.outputs[i].clone();
        let face = face
            .cursor_pointer()
            .child(measure(place.clone()))
            .child(icon(self.scope, AppIcon::MenuDown, SIZE))
            .child(self.scope.control_valued_doing(
                "button",
                &o.name,
                true,
                Some(&o.title),
                Does::Opens,
            ))
            .on_click(move |_, _, cx| {
                opening.update(cx, |v, cx| v.toggle_menu(menu, cx)).ok();
            });
        let face = said_output(face, o, open);
        let list = open.then(|| {
            let entries = o.menu.iter().map(|e| self.output_entry(e)).collect();
            // The room from the window's edge to the face: over the face, a
            // row would take the second click of two.
            let edge = px(MARGIN) + self.window.client_inset().unwrap_or(Pixels::ZERO);
            let room = (place.get().top() - px(MENU_GAP) - edge).max(Pixels::ZERO);
            let list = popup_menu_above(&self.view, "looper-output", entries, room, self.scope);
            // At the face's right end, a little above it, and not in it: its
            // rows have the letters of a menu, not of a display.
            div()
                .absolute()
                .top(px(-MENU_GAP))
                .right_0()
                .w(px(MENU_WIDTH))
                .children(list)
        });
        line.child(face).children(list).into_any_element()
    }

    fn output_entry(&self, e: &OutputEntry) -> CascadeEntry {
        match e {
            OutputEntry::Separator => CascadeEntry::Separator,
            OutputEntry::Choice {
                title,
                on,
                why_not,
                action,
            } => {
                let (view, action) = (self.view.clone(), *action);
                // A bus by its ID: the buses can change while the menu is open.
                let id = match action {
                    Action::SetOutput { to, .. } => format!("loop-output:{to:?}"),
                    _ => "loop-output:new".to_owned(),
                };
                CascadeEntry::Choice {
                    id: ElementId::Name(id.into()),
                    title: title.clone(),
                    checked: *on,
                    why_not: why_not.clone(),
                    pick: Rc::new(move |_, cx: &mut App| {
                        view.update(cx, |v, cx| v.send_now(action, cx)).ok();
                    }),
                }
            }
        }
    }

    /// − or + beside the length.
    fn step(&mut self, c: &Control) -> AnyElement {
        let el = div()
            .id(ElementId::Name(format!("looper:{}", c.name).into()))
            .relative()
            .flex_none()
            .w(px(22.))
            .h(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(17.))
            .opacity(if c.enabled { 1. } else { OFF })
            .child(c.text)
            .child(self.scope.control("button", &c.name, c.enabled));
        let el = if c.enabled { el.cursor_pointer() } else { el };
        said(self.sending(el, c), Role::Button, c).into_any_element()
    }

    fn level(&mut self, i: usize, l: &Level, ink: Ink, focus: FocusHandle) -> AnyElement {
        let t = self.t;
        let share = l.position.clamp(0., 1.) as f32;
        let hue = paint(colour(ink, t));
        let focused = focus.is_focused(self.window);
        let line = |width: gpui::DefiniteLength, back: Hsla| {
            div()
                .absolute()
                .left_0()
                .top(px(6.))
                .h(px(4.))
                .w(width)
                .round_px(2.)
                .bg(back)
        };
        let mut track = div()
            .id(ElementId::Name(format!("looper:{}", l.name).into()))
            .relative()
            .w_full()
            .h(px(THUMB))
            .track_focus(&focus)
            .child(line(relative(1.), paint(t.readout.background)))
            .child(line(relative(share), hue))
            .child(
                // The thumb's way: the track less its own width.
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right(px(THUMB))
                    .h_full()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(relative(share))
                            .size(px(THUMB))
                            .rounded_full()
                            .bg(hue),
                    ),
            )
            .child(
                self.scope
                    .control_with("slider", &l.name, l.enabled, Some(&l.text), focused),
            );
        track = said_level(track, l);
        if focused {
            track = track.child(
                div()
                    .absolute()
                    .top(px(-2.))
                    .left(px(-2.))
                    .right(px(-2.))
                    .bottom(px(-2.))
                    .border_2()
                    .border_color(paint(t.surface.focus_ring))
                    .round_px(CORNER),
            );
        }
        if l.enabled {
            let (view, stepped, position) = (self.view.clone(), self.view.clone(), l.position);
            let step = Rc::new(move |by: f64, cx: &mut App| {
                stepped
                    .update(cx, |v, cx| v.set_level(i, position + by, false, cx))
                    .ok();
            });
            let (up, down) = (step.clone(), step.clone());
            let (place, measure) = measured();
            track = track
                .cursor_pointer()
                .child(measure)
                .on_a11y_action(AccessibleAction::Increment, move |_, _, cx| up(STEP, cx))
                .on_a11y_action(AccessibleAction::Decrement, move |_, _, cx| down(-STEP, cx))
                .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, window, cx| {
                    window.focus(&focus, cx);
                    let (x, twice) = (e.position.x, e.click_count == 2);
                    view.update(cx, |v, cx| {
                        if twice {
                            v.param_up(cx);
                            v.set_level(i, MixerMath::fader_position(0.), false, cx);
                        } else {
                            v.level_down(i, place.get(), x, cx);
                        }
                    })
                    .ok();
                    cx.stop_propagation();
                })
                .on_key_down(move |e: &KeyDownEvent, _, cx| {
                    let m = &e.keystroke.modifiers;
                    if m.control || m.alt || m.platform || m.function {
                        return;
                    }
                    let sign = match e.keystroke.key.as_str() {
                        "up" | "right" => 1.,
                        "down" | "left" => -1.,
                        _ => return,
                    };
                    let by = sign * STEP * if m.shift { 10. } else { 1. };
                    step(by, cx);
                    cx.stop_propagation();
                });
        }
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(3.))
            .opacity(if l.enabled { 1. } else { OFF })
            .child(track)
            .child(heading("LEVEL", 10., t).line_height(px(12.)))
            .into_any_element()
    }

    fn bar(&mut self, p: &LooperPanel) -> AnyElement {
        let t = self.t;
        let (down, asked) = (self.view.clone(), self.view.clone());
        let (place, measure) = measured();
        let stop = div()
            .id("looper:Stop")
            .relative()
            .flex_none()
            .w(px(96.))
            .h(px(62.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .round_px(6.)
            .bg(paint(if self.stop_held {
                t.readout.text
            } else {
                t.readout.background
            }))
            .text_color(paint(if self.stop_held {
                t.readout.background
            } else {
                t.readout.text
            }))
            .font_family(crate::fonts::MONO)
            .font_weight(FontWeight::BOLD)
            .text_size(px(13.))
            .line_height(px(16.))
            .cursor_pointer()
            .child(icon(self.scope, AppIcon::Stop, 22.))
            .child(p.stop.text.to_uppercase())
            .child(self.scope.control_with(
                "button",
                &p.stop.name,
                p.stop.enabled,
                Some(HOLD_HELP),
                false,
            ))
            .child(measure)
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down.update(cx, |v, cx| v.stop_down(place.get(), cx)).ok();
            })
            .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                asked.update(cx, |v, cx| v.send_now(Action::Stop, cx)).ok();
            });
        let stop = said(stop, Role::Button, &p.stop).aria_description(HOLD_HELP);
        let groups = [&p.turns, &p.stop_at, &p.with_song].map(|c| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.))
                .child(self.choice(c))
                .child(heading(&c.name.to_uppercase(), 10., t).line_height(px(12.)))
        });
        div()
            .flex_none()
            .h(px(78.))
            .px(px(PAD))
            .flex()
            .items_center()
            .gap(px(14.))
            .bg(paint(t.surface.panel))
            .round_px(CORNER)
            .child(stop)
            .children(groups)
            .into_any_element()
    }

    /// Says `news` to a screen reader; nothing to see.
    fn status(&mut self, news: &str) -> AnyElement {
        div()
            .absolute()
            .left_0()
            .top_0()
            .size(px(1.))
            .child(Status(news.to_owned().into()))
            .child(self.scope.control("status", news, true))
            .into_any_element()
    }
}

/// Stop's help.
const HOLD_HELP: &str = "Hold for one second to clear both loops";

/// A text the system's screen reader says when it changes.
struct Status(SharedString);

impl Element for Status {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some("looper-status".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(px(1.).into(), px(1.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(Role::Status)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_live(accesskit::Live::Polite);
        node.set_label(self.0.to_string());
        node.set_value(self.0.to_string());
    }
}

fn paint_ring(s: &RingShape, o: Point<Pixels>, t: &Theme, window: &mut Window) {
    let at = |p: model::Pt| point(o.x + px(p.0), o.y + px(p.1));
    // A circle's square round the middle.
    let square = |r: f32| {
        let corner = at((RING / 2. - r, RING / 2. - r));
        Bounds::new(corner, size(px(2. * r), px(2. * r)))
    };
    let stroke = |width: f32, round: bool| {
        let mut p = PathBuilder::stroke(px(width));
        if round {
            p.style = PathStyle::Stroke(StrokeOptions {
                line_width: width,
                line_cap: LineCap::Round,
                ..Default::default()
            });
        }
        p
    };
    match s {
        RingShape::Disc { radius, ink } => {
            let disc = fill(square(*radius), paint(colour(*ink, t)));
            window.paint_quad(disc.corner_radii(px(*radius)));
        }
        RingShape::Rim {
            radius,
            width,
            ink,
            dashed: false,
        } => {
            let outer = radius + width / 2.;
            window.paint_quad(
                gpui::outline(
                    square(outer),
                    paint(colour(*ink, t)),
                    gpui::BorderStyle::Solid,
                )
                .corner_radii(px(outer))
                .border_widths(px(*width)),
            );
        }
        RingShape::Rim {
            radius, width, ink, ..
        } => {
            // The mockup's 2 on, 8 off, from the right, clockwise.
            let mut p = stroke(*width, false).dash_array(&[px(2.), px(8.)]);
            let steps = 180;
            for i in 0..=steps {
                let (sin, cos) = (i as f32 / steps as f32 * std::f32::consts::TAU).sin_cos();
                let to = at((RING / 2. + cos * radius, RING / 2. + sin * radius));
                if i == 0 {
                    p.move_to(to);
                } else {
                    p.line_to(to);
                }
            }
            if let Ok(path) = p.build() {
                window.paint_path(path, paint(colour(*ink, t)));
            }
        }
        RingShape::Lines {
            lines,
            width,
            ink,
            alpha,
            round,
        } => {
            let mut p = stroke(*width, *round);
            for [from, to] in lines {
                p.move_to(at(*from));
                p.line_to(at(*to));
            }
            if let Ok(path) = p.build() {
                window.paint_path(path, paint(colour(*ink, t)).opacity(*alpha));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Console's loop 2 is yellow, its loop 1 green.
    #[test]
    fn a_badges_number_can_be_read() {
        let themes = vizdaw_app::theme::themes();
        let t = themes.iter().find(|t| t.id == "console").unwrap();
        let two = colour(Ink::Loop(LoopId::Two), t);
        assert_eq!(ink_on(two, t), paint(t.keys.black));
    }

    #[test]
    fn a_level_has_its_value_range_and_step() {
        let row = vizdaw_app::looper::Level::at("Loop 1 Level", LoopId::One, -6.);
        let el = said_level(div().id("level"), &row);
        let mut node = accesskit::Node::new(Role::Slider);
        el.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some("Loop 1 Level"));
        assert_eq!(node.value(), Some("\u{2212}6.0 dB"));
        assert_eq!(node.numeric_value(), Some(row.position));
        assert_eq!(node.min_numeric_value(), Some(0.));
        assert_eq!(node.max_numeric_value(), Some(1.));
        assert_eq!(node.numeric_value_step(), Some(STEP));
    }

    #[test]
    fn an_output_has_its_name_value_and_state() {
        let o = LoopOutput {
            name: "Loop 1 output".into(),
            title: "Echo".into(),
            text: "\u{2192} Echo".into(),
            menu: vec![],
        };
        for open in [false, true] {
            let el = said_output(div().id("output"), &o, open);
            assert_eq!(el.a11y_role(), Some(Role::Button));
            let mut node = accesskit::Node::new(Role::Button);
            el.write_a11y_info(&mut node);
            assert_eq!(node.label(), Some("Loop 1 output"));
            assert_eq!(node.value(), Some("Echo"));
            assert_eq!(node.is_expanded(), Some(open));
        }
    }

    /// The system's screen reader is told to say the text when it changes.
    #[test]
    fn the_status_is_said_when_it_changes() {
        let mut node = accesskit::Node::new(Role::Status);
        Status("Loop 1 playing".into()).write_a11y_info(&mut node);
        assert_eq!(node.live(), Some(accesskit::Live::Polite));
        assert_eq!(node.value(), Some("Loop 1 playing"));
    }
}
