//! The built-in plug-ins' panels (design 2026-12-21): knobs, switches and
//! pictures over the same parameters the list shows. What each picture
//! holds is `vizdaw_app::plugin_panel`'s; this draws it.
//!
//! Every colour, corner, knob, label case and typeface is read from the
//! current theme at each draw, so a panel follows the theme the user
//! picked, also while it is open.
//!
//! - **A knob** drags up and down (200 points its whole range, ⌥ ten times
//!   finer), a double-click sets its default, and the arrow keys step it
//!   when it is focused (⇧ ten steps). In the tree: a `slider`.
//! - **A handle** on a picture drags the parameters it stands for; one drag
//!   is one undo step. A double-click sets the default of its height, or of
//!   its place.
//! - **A choice** is a `radiogroup` of `radio`s, or a pop-up; a switch is a
//!   `checkbox`.

use std::collections::HashMap;
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, ContentMask, Context, ElementId, FocusHandle, FontWeight, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, PathBuilder, Pixels, Point, SharedString, StatefulInteractiveElement, Styled,
    TextAlign, TextRun, WeakEntity, Window, canvas, div, fill, point, px, size,
};
use vizdaw_app::mixer::gesture::{DRAG_TRAVEL, FINE_DIVISOR};
use vizdaw_app::plugin_panel::{
    self as model, Anchor, Axis, DIVISION_ROWS, EQ_BANDS, EQ_RANGES, Handle, Ink, PanelKind,
    Picture, Pt, Shape, Values, eq_band_param,
};
use vizdaw_app::plugin_window::PluginWindowModel;
use vizdaw_app::theme::{Color, Theme, TypeStyle};
use vizdaw_ffi::snapshot::ParamRow;

use super::view::{Drag, Menu, PluginWindowView, choice_popup};
use crate::appearance::{ThemedCorners as _, current, legend_on};
use crate::arrangement::colors::paint;
use crate::controls::STEP;
use crate::controls::knob::{KnobSize, plain_knob};
use crate::legend::Typed as _;
use crate::registry::RegistryScope;

/// The opacity of a control that changes nothing at the current settings.
const UNUSED: f32 = 0.45;
/// A handle's hit square.
const HANDLE_HIT: f32 = 24.;
/// The space round a panel and between its parts.
const PAD: f32 = 14.;
/// A division button's width.
const DIVISION_WIDTH: f32 = 36.;

/// What a panel keeps between draws.
#[derive(Default)]
pub(super) struct PanelState {
    /// The EQ graph's range, an index of [`EQ_RANGES`].
    range: usize,
    /// The EQ band chosen last.
    band: usize,
    /// The reverb graph's seconds, held through a drag.
    span: Option<f64>,
    /// Each knob's focus.
    focus: HashMap<u64, FocusHandle>,
}

/// A knob's or a handle's drag.
#[derive(Debug, Clone, Copy)]
pub(super) enum PanelDrag {
    Knob {
        id: u64,
        y: Pixels,
        share: f64,
    },
    Handle {
        x: Option<Axis>,
        y: Option<Axis>,
        /// The handle's place at the press, and the pointer's.
        at: Pt,
        press: Point<Pixels>,
        /// The directions it has moved in: the other parameter is left
        /// alone.
        moved: (bool, bool),
    },
}

impl PanelDrag {
    /// The parameters it holds.
    fn params(&self) -> Vec<u64> {
        match self {
            PanelDrag::Knob { id, .. } => vec![*id],
            PanelDrag::Handle { x, y, .. } => {
                [x, y].into_iter().flatten().map(|a| a.param).collect()
            }
        }
    }
}

impl PluginWindowView {
    fn panel_begin(&mut self, drag: PanelDrag, cx: &mut Context<Self>) {
        // A press whose mouse-up was lost ends first.
        self.param_up(cx);
        let ids = drag.params();
        self.drag = Some(Drag::Panel(drag));
        self.with_plugin(cx, |m, _| ids.into_iter().for_each(|id| m.begin_param(id)));
    }

    /// The pointer moved with `drag` held.
    pub(super) fn panel_moved(
        &mut self,
        mut drag: PanelDrag,
        e: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        match &mut drag {
            PanelDrag::Knob { id, y, share } => {
                let up = f64::from(f32::from(*y - e.position.y));
                if up == 0. {
                    return;
                }
                let fine = if e.modifiers.alt { FINE_DIVISOR } else { 1. };
                *y = e.position.y;
                *share = (*share + up / DRAG_TRAVEL / fine).clamp(0., 1.);
                let (id, share) = (*id, *share);
                self.with_plugin(cx, |m, d| {
                    if let Some(v) = plain_at(m, id, share) {
                        m.set_param(d, id, v, now);
                    }
                });
            }
            PanelDrag::Handle {
                x,
                y,
                at,
                press,
                moved,
            } => {
                let by = e.position - *press;
                moved.0 |= by.x != px(0.);
                moved.1 |= by.y != px(0.);
                let to = (at.0 + f32::from(by.x), at.1 + f32::from(by.y));
                let sets = [
                    x.filter(|_| moved.0).map(|a| (a.param, a.plain(to.0))),
                    y.filter(|_| moved.1).map(|a| (a.param, a.plain(to.1))),
                ];
                self.with_plugin(cx, |m, d| {
                    for (id, v) in sets.into_iter().flatten() {
                        m.set_param(d, id, v, now);
                    }
                });
            }
        }
        self.drag = Some(Drag::Panel(drag));
    }

    /// The mouse-up of `drag`.
    pub(super) fn panel_up(&mut self, drag: PanelDrag, cx: &mut Context<Self>) {
        self.panel.span = None;
        let ids = drag.params();
        self.with_plugin(cx, |m, d| {
            for id in ids {
                m.commit_param(d, id, Instant::now());
            }
        });
    }

    /// Sets `id` to its default, one undo step.
    fn panel_reset(&mut self, id: u64, cx: &mut Context<Self>) {
        self.param_up(cx);
        self.with_plugin(cx, |m, d| {
            if let Some(v) = m.params().iter().find(|p| p.id == id).map(|p| p.default) {
                m.set_param(d, id, v, Instant::now());
            }
        });
    }

    /// Moves `id` by `by` of its range, one undo step (not during a drag).
    fn panel_step(&mut self, id: u64, by: f64, cx: &mut Context<Self>) {
        if self.drag.is_some() {
            return;
        }
        self.with_plugin(cx, |m, d| {
            let Some(p) = m.params().iter().find(|p| p.id == id) else {
                return;
            };
            let share = (PluginWindowModel::normalised(p.value, p) + by).clamp(0., 1.);
            let v = PluginWindowModel::plain_at(share, p);
            m.set_param(d, id, v, Instant::now());
        });
    }

    fn choose_band(&mut self, band: Option<usize>, cx: &mut Context<Self>) {
        if let Some(b) = band {
            self.panel.band = b;
            cx.notify();
        }
    }

    /// Panel `kind` showing `params`.
    pub(super) fn panel_view(
        &mut self,
        kind: PanelKind,
        params: Vec<ParamRow>,
        scope: &mut RegistryScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        for p in &params {
            self.panel
                .focus
                .entry(p.id)
                .or_insert_with(|| cx.focus_handle());
        }
        let mut inner = scope.container();
        let v = Values::new(&params);
        if kind == PanelKind::ChannelEq
            && (0..EQ_BANDS.len()).any(|i| v.get(eq_band_param(i) + 1).abs() > EQ_RANGES[0])
        {
            // A gain outside the graph: the wider one, until the user says.
            self.panel.range = 1;
        }
        if kind == PanelKind::Reverb {
            let decay = v.get(4) + v.get(3) / 1000.;
            let span = self.panel.span.unwrap_or_else(|| model::reverb_span(decay));
            self.panel.span = self.drag.is_some().then_some(span);
        }
        let mut d = Draw {
            view: cx.entity().downgrade(),
            kind,
            params: &params,
            v,
            t: current(),
            menu: self.menu(),
            state: &self.panel,
            scope: &mut inner,
            window,
        };
        let body = match kind {
            PanelKind::ChannelEq => d.channel_eq(),
            PanelKind::Compressor => d.compressor(),
            PanelKind::Limiter => d.limiter(),
            PanelKind::Gate => d.gate(),
            PanelKind::Reverb => d.reverb(),
            PanelKind::Delay => d.delay(),
            PanelKind::Modulation => d.modulation(),
            PanelKind::Saturator => d.saturator(),
            PanelKind::Utility => d.utility(),
        };
        let (w, h) = kind.body();
        div()
            .relative()
            .flex_none()
            .w(px(w as f32))
            .h(px(h as f32))
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(PAD))
            .bg(paint(current().surface.panel))
            .children(body)
            .into_any_element()
    }
}

fn plain_at(m: &PluginWindowModel, id: u64, share: f64) -> Option<f64> {
    let p = m.params().iter().find(|p| p.id == id)?;
    Some(PluginWindowModel::plain_at(share, p))
}

/// The theme's colour of `ink`.
pub fn colour(ink: Ink, t: &Theme) -> Color {
    let s = &t.swatch;
    match ink {
        Ink::Line => t.graph.line,
        Ink::Fill => t.graph.fill,
        Ink::Grid => t.graph.grid,
        Ink::Axis => t.text.disabled,
        Ink::Text => t.text.primary,
        Ink::Dim => t.text.secondary,
        Ink::Gain => t.control.gain,
        Ink::Dynamics => t.control.dynamics,
        Ink::Filter => t.control.filter,
        Ink::Send => t.control.send,
        Ink::Pan => t.control.pan,
        Ink::Band(i) => [s.red, s.orange, s.teal, s.green, s.blue][i.min(4)],
        Ink::Limit => t.state.error,
        Ink::MeterBack => t.meter.background,
        Ink::Meter => t.meter.high,
    }
}

fn caption(t: &Theme) -> TypeStyle {
    TypeStyle {
        size: 11.,
        ..t.type_scale.caption
    }
}

/// A row or column of parts.
fn row(gap: f32, parts: Vec<AnyElement>) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(gap))
        .children(parts)
}

fn column(gap: f32, parts: Vec<AnyElement>) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(gap))
        .children(parts)
}

/// `text` as the theme writes its legends.
fn legend(text: &str, t: &Theme) -> gpui::Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .legend_type(caption(t), Some(FontWeight::MEDIUM))
        .line_height(px(14.))
        .child(t.legend(text).into_owned())
}

/// A button's face, lit while `on`.
fn face(on: bool, t: &Theme) -> gpui::Div {
    let (back, ink) = if on {
        (t.accent.accent, t.accent.on_accent)
    } else {
        (t.surface.raised, t.text.primary)
    };
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .legend_type(caption(t), Some(FontWeight::MEDIUM))
        .bg(paint(back))
        .text_color(paint(ink))
}

/// Buttons in one frame, the chosen one lit: a `radiogroup` `name`. `pick`
/// takes the index clicked.
pub(super) fn segments(
    name: &str,
    items: &[&str],
    on: Option<usize>,
    scope: &mut RegistryScope,
    pick: impl Fn(usize, &mut App) + Clone + 'static,
) -> AnyElement {
    let t = current();
    let mut group = scope.container();
    let parts: Vec<AnyElement> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let pick = pick.clone();
            let lit = on == Some(i);
            let mut part = face(lit, t)
                .id(ElementId::Name(format!("segment:{name}:{i}").into()))
                .h(px(22.))
                .px(px(10.))
                .cursor_pointer();
            if i > 0 {
                part = part.border_l_1().border_color(paint(t.surface.separator));
            }
            // A number keeps its unit as written ("12 dB").
            let text = if item.contains(|c: char| c.is_ascii_digit()) {
                (*item).to_owned()
            } else {
                t.legend(item).into_owned()
            };
            part.child(text)
                .child(group.control_selected("radio", item, true, None, lit))
                .on_click(move |_, _, cx| pick(i, cx))
                .into_any_element()
        })
        .collect();
    div()
        .relative()
        .flex_none()
        .flex()
        .flex_row()
        .border_1()
        .border_color(paint(t.surface.separator))
        .round_px(4.)
        .overflow_hidden()
        .children(parts)
        .child(group.this("radiogroup", name, true))
        .into_any_element()
}

/// One draw of a panel.
struct Draw<'a> {
    view: WeakEntity<PluginWindowView>,
    kind: PanelKind,
    params: &'a [ParamRow],
    v: Values<'a>,
    t: &'static Theme,
    menu: Option<Menu>,
    state: &'a PanelState,
    scope: &'a mut RegistryScope,
    window: &'a mut Window,
}

impl Draw<'_> {
    fn param(&self, id: u32) -> Option<&ParamRow> {
        self.params.iter().find(|p| p.id == u64::from(id))
    }

    fn opacity(&self, id: u32) -> f32 {
        if model::is_used(self.kind, &self.v, id) {
            1.
        } else {
            UNUSED
        }
    }

    // Parts.

    /// Parameter `id` as a knob of 48 points under `label`, its value below.
    fn knob(&mut self, id: u32, label: &str, ink: Ink) -> AnyElement {
        self.sized_knob(id, label, ink, KnobSize::Large, None)
    }

    fn sized_knob(
        &mut self,
        id: u32,
        label: &str,
        ink: Ink,
        size: KnobSize,
        band: Option<usize>,
    ) -> AnyElement {
        let Some(p) = self.param(id) else {
            return div().into_any_element();
        };
        let t = self.t;
        let share = PluginWindowModel::normalised(p.value, p);
        // From the middle where the middle means "nothing".
        let origin = if (self.kind, id) == (PanelKind::Utility, 3) {
            0.5
        } else if p.min < 0. && p.max > 0. {
            PluginWindowModel::normalised(0., p)
        } else {
            0.
        };
        let (name, text) = (p.name.clone(), PluginWindowModel::value_text(p));
        let id = p.id;
        let opacity = self.opacity(id as u32);
        let Some(focus) = self.state.focus.get(&id).cloned() else {
            return div().into_any_element();
        };
        let focused = focus.is_focused(self.window);
        let (pressed, keyed) = (self.view.clone(), self.view.clone());
        let side = px(size.hit() as f32);
        let knob = div()
            .id(ElementId::Name(format!("panel-knob:{id}").into()))
            .relative()
            .flex_none()
            .size(side)
            .track_focus(&focus)
            .child(plain_knob(
                share,
                origin,
                size,
                paint(colour(ink, t)).into(),
                focused,
            ))
            .child(
                self.scope
                    .control_with("slider", &name, true, Some(&text), focused),
            )
            .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, window, cx| {
                window.focus(&focus, cx);
                let (y, twice) = (e.position.y, e.click_count == 2);
                pressed
                    .update(cx, |v, cx| {
                        v.choose_band(band, cx);
                        if twice {
                            v.panel_reset(id, cx);
                        } else {
                            v.panel_begin(PanelDrag::Knob { id, y, share }, cx);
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
                keyed.update(cx, |v, cx| v.panel_step(id, by, cx)).ok();
                cx.stop_propagation();
            });
        let value = div()
            .flex_none()
            .w(px(62.))
            .h(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .border_1()
            .border_color(paint(t.surface.separator))
            .round_px(2.)
            .bg(paint(t.readout.background))
            .text_color(paint(t.readout.text))
            .type_size(caption(t))
            .digits()
            .child(text);
        div()
            .flex_none()
            .w(px(78.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.))
            .opacity(opacity)
            .child(legend(label, t))
            .child(knob)
            .child(value)
            .into_any_element()
    }

    fn knobs(&mut self, all: &[(u32, &str, Ink)]) -> Vec<AnyElement> {
        all.iter()
            .map(|(id, l, ink)| self.knob(*id, l, *ink))
            .collect()
    }

    /// An off/on parameter as a button lit while it is on.
    fn toggle(&mut self, id: u32, label: &str) -> AnyElement {
        let Some(name) = self.param(id).map(|p| p.name.clone()) else {
            return div().into_any_element();
        };
        let on = self.v.on(id);
        let t = self.t;
        let view = self.view.clone();
        let id = u64::from(id);
        face(on, t)
            .id(ElementId::Name(format!("panel-toggle:{id}").into()))
            .h(px(24.))
            .px(px(12.))
            .border_1()
            .border_color(paint(t.surface.separator))
            .round_px(4.)
            .cursor_pointer()
            .child(t.legend(label).into_owned())
            .child(
                self.scope
                    .control_selected("checkbox", &name, true, None, on),
            )
            .on_click(move |_, _, cx| {
                view.update(cx, |v, cx| v.pick_choice(id, usize::from(!on), cx))
                    .ok();
            })
            .into_any_element()
    }

    /// A choice parameter as buttons in a row.
    fn choice(&mut self, id: u32, label: &str) -> AnyElement {
        let Some(p) = self.param(id) else {
            return div().into_any_element();
        };
        let (name, items) = (p.name.clone(), p.choices.clone());
        let on = PluginWindowModel::choice_index(p);
        let names: Vec<&str> = items.iter().map(String::as_str).collect();
        let view = self.view.clone();
        let id = u64::from(id);
        let buttons = segments(&name, &names, on, self.scope, move |i, cx| {
            view.update(cx, |v, cx| v.pick_choice(id, i, cx)).ok();
        });
        self.labelled(label, buttons)
    }

    fn labelled(&self, label: &str, part: AnyElement) -> AnyElement {
        if label.is_empty() {
            return part;
        }
        row(8., vec![legend(label, self.t).into_any_element(), part])
            .flex_none()
            .into_any_element()
    }

    /// A choice parameter as a pop-up.
    fn popup(&mut self, id: u32, label: &str) -> AnyElement {
        let Some(p) = self.param(id).cloned() else {
            return div().into_any_element();
        };
        let opacity = self.opacity(id);
        let face = choice_popup(&self.view, &p, self.menu, self.scope);
        let part = self.labelled(label, face);
        div()
            .flex_none()
            .opacity(opacity)
            .child(part)
            .into_any_element()
    }

    /// A picture in its frame, with its handles.
    fn picture(&mut self, p: Picture) -> AnyElement {
        self.picture_as(p, None)
    }

    /// `level`: the name and value it is recorded with as a read-only
    /// slider (a meter), else it is an `image`.
    fn picture_as(&mut self, p: Picture, level: Option<(String, String)>) -> AnyElement {
        let t = self.t;
        let Picture {
            label,
            size: (w, h),
            shapes,
            mut handles,
        } = p;
        let record = match level {
            Some((name, value)) => self
                .scope
                .control_with("slider", &name, false, Some(&value), false)
                .into_any_element(),
            None => self.scope.control("image", label, true).into_any_element(),
        };
        // The chosen band's handle on top.
        handles.sort_by_key(|h| h.band == Some(self.state.band));
        let handles: Vec<AnyElement> = handles.into_iter().map(|h| self.handle(h)).collect();
        div()
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .round_px(4.)
            .overflow_hidden()
            .bg(paint(t.surface.inset))
            .child(record)
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, cx| {
                        window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                            for s in &shapes {
                                paint_shape(s, b.origin, t, window, cx);
                            }
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children(handles)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .border_1()
                    .border_color(paint(t.surface.separator))
                    .round_px(4.),
            )
            .into_any_element()
    }

    fn handle(&mut self, h: Handle) -> AnyElement {
        let t = self.t;
        let back = colour(h.ink, t);
        let chosen = h.band.is_some() && h.band == Some(self.state.band);
        let across = if h.mark.is_empty() { 12. } else { 16. };
        let centred = |across: f32| {
            div()
                .absolute()
                .top(px((HANDLE_HIT - across) / 2.))
                .left(px((HANDLE_HIT - across) / 2.))
                .size(px(across))
                .rounded_full()
        };
        let mut el = div()
            .id(ElementId::Name(format!("panel-{}", h.label).into()))
            .absolute()
            .left(px(h.at.0 - HANDLE_HIT / 2.))
            .top(px(h.at.1 - HANDLE_HIT / 2.))
            .size(px(HANDLE_HIT));
        if chosen {
            el = el.child(
                centred(HANDLE_HIT)
                    .border_2()
                    .border_color(paint(t.graph.handle_selected)),
            );
        }
        el = el
            .child(
                centred(across)
                    .bg(paint(back))
                    .border_1()
                    .border_color(paint(t.surface.inset))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(9.))
                    .line_height(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(gpui::rgb(legend_on(t, back.rgb)))
                    .child(h.mark),
            )
            .child(
                self.scope
                    .control_with("slider", &h.label, h.enabled, Some(&h.value), false),
            );
        if h.enabled {
            let view = self.view.clone();
            let (x, y, at, band) = (h.x, h.y, h.at, h.band);
            el = el.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                move |e: &MouseDownEvent, _, cx| {
                    let (press, twice) = (e.position, e.click_count == 2);
                    view.update(cx, |v, cx| {
                        v.choose_band(band, cx);
                        match (twice, y.or(x)) {
                            (true, Some(axis)) => v.panel_reset(axis.param, cx),
                            _ => v.panel_begin(
                                PanelDrag::Handle {
                                    x,
                                    y,
                                    at,
                                    press,
                                    moved: (false, false),
                                },
                                cx,
                            ),
                        }
                    })
                    .ok();
                    cx.stop_propagation();
                },
            );
        }
        el.into_any_element()
    }

    /// The gain-reduction meter of parameter `id`.
    fn meter(&mut self, id: u32, height: f32) -> AnyElement {
        let Some(p) = self.param(id) else {
            return div().into_any_element();
        };
        let level = (p.name.clone(), PluginWindowModel::accessibility_value(p));
        let picture = model::reduction(p.value, p.min, height);
        self.picture_as(picture, Some(level))
    }

    // The panels.

    fn channel_eq(&mut self) -> Vec<AnyElement> {
        let (range, chosen) = (self.state.range.min(1), self.state.band);
        let view = self.view.clone();
        let names = ["\u{b1}12 dB", "\u{b1}24 dB"];
        let switch = segments("Graph", &names, Some(range), self.scope, move |i, cx| {
            view.update(cx, |v, cx| {
                v.panel.range = i;
                cx.notify();
            })
            .ok();
        });
        let switch = self.labelled("Graph", switch);
        let graph = self.picture(model::eq(&self.v, EQ_RANGES[range], chosen));
        let mut columns = vec![self.eq_pass("High-Pass", 2, (1, "Input"))];
        for i in 0..EQ_BANDS.len() {
            columns.push(self.eq_band(i, chosen == i));
        }
        columns.push(self.eq_pass("Low-Pass", 20, (23, "Output")));
        vec![
            row(0., vec![switch]).justify_end().into_any_element(),
            graph,
            div()
                .flex()
                .flex_row()
                .justify_between()
                .children(columns)
                .into_any_element(),
        ]
    }

    fn eq_column(&self, chosen: bool, parts: Vec<AnyElement>) -> AnyElement {
        let mut edge = paint(self.t.graph.handle_selected);
        if !chosen {
            edge = edge.alpha(0.);
        }
        div()
            .flex_none()
            .w(px(88.))
            .py(px(6.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .round_px(4.)
            .border_1()
            .border_color(edge)
            .children(parts)
            .into_any_element()
    }

    /// The high- or low-pass from its switch `on` (Freq and Slope follow),
    /// with the input or output gain under it.
    fn eq_pass(&mut self, name: &str, on: u32, gain: (u32, &str)) -> AnyElement {
        let parts = vec![
            self.toggle(on, name),
            self.sized_knob(on + 1, "Freq", Ink::Filter, KnobSize::Medium, None),
            self.popup(on + 2, ""),
            self.sized_knob(gain.0, gain.1, Ink::Gain, KnobSize::Medium, None),
        ];
        self.eq_column(false, parts)
    }

    fn eq_band(&mut self, i: usize, chosen: bool) -> AnyElement {
        let (id, ink, name) = (eq_band_param(i), Ink::Band(i), EQ_BANDS[i]);
        let t = self.t;
        let view = self.view.clone();
        let head = div()
            .id(("panel-band", i))
            .relative()
            .h(px(24.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .child(
                div()
                    .flex_none()
                    .size(px(9.))
                    .rounded_full()
                    .bg(paint(colour(ink, t))),
            )
            .child(legend(name, t))
            .child(
                self.scope
                    .control_selected("button", name, true, None, chosen),
            )
            .on_click(move |_, _, cx| {
                view.update(cx, |v, cx| v.choose_band(Some(i), cx)).ok();
            })
            .into_any_element();
        let mut parts = vec![head];
        for (k, label) in ["Freq", "Gain", "Q"].into_iter().enumerate() {
            parts.push(self.sized_knob(id + k as u32, label, ink, KnobSize::Medium, Some(i)));
        }
        self.eq_column(chosen, parts)
    }

    fn compressor(&mut self) -> Vec<AnyElement> {
        let d = Ink::Dynamics;
        let curve = self.picture(model::compressor(&self.v));
        let meter = self.meter(11, 250.);
        let first = self.knobs(&[
            (1, "Threshold", d),
            (2, "Ratio", d),
            (3, "Knee", d),
            (6, "Makeup", Ink::Gain),
        ]);
        let second = self.knobs(&[
            (4, "Attack", d),
            (5, "Release", d),
            (9, "SC High-Pass", Ink::Filter),
            (10, "Mix", Ink::Send),
        ]);
        let switches = vec![self.choice(8, "Detector"), self.toggle(7, "Auto Makeup")];
        let right = column(
            14.,
            vec![
                row(10., first).into_any_element(),
                row(10., second).into_any_element(),
                row(14., switches).into_any_element(),
            ],
        );
        vec![row(14., vec![curve, meter, right.into_any_element()]).into_any_element()]
    }

    fn limiter(&mut self) -> Vec<AnyElement> {
        let curve = self.picture(model::limiter(&self.v));
        let meter = self.meter(5, 214.);
        let knobs = self.knobs(&[
            (1, "Input Gain", Ink::Gain),
            (2, "Ceiling", Ink::Dynamics),
            (3, "Release", Ink::Dynamics),
        ]);
        let switch = vec![self.toggle(4, "True Peak")];
        let right = column(
            22.,
            vec![
                row(10., knobs).into_any_element(),
                row(10., switch).into_any_element(),
            ],
        );
        vec![row(14., vec![curve, meter, right.into_any_element()]).into_any_element()]
    }

    fn gate(&mut self) -> Vec<AnyElement> {
        let d = Ink::Dynamics;
        let curve = self.picture(model::gate(&self.v));
        let meter = self.meter(10, 250.);
        let first = self.knobs(&[
            (1, "Threshold", d),
            (2, "Hysteresis", d),
            (3, "Ratio", d),
            (4, "Range", d),
        ]);
        let second = self.knobs(&[
            (5, "Attack", d),
            (6, "Hold", d),
            (7, "Release", d),
            (8, "SC High-Pass", Ink::Filter),
            (9, "SC Low-Pass", Ink::Filter),
        ]);
        let right = column(
            26.,
            vec![
                row(9., first).into_any_element(),
                row(9., second).into_any_element(),
            ],
        );
        vec![row(14., vec![curve, meter, right.into_any_element()]).into_any_element()]
    }

    fn reverb(&mut self) -> Vec<AnyElement> {
        let (s, f) = (Ink::Send, Ink::Filter);
        let span = self
            .state
            .span
            .unwrap_or_else(|| model::reverb_span(self.v.get(4) + self.v.get(3) / 1000.));
        let model_row = vec![self.choice(1, "Model")];
        let graph = self.picture(model::reverb(&self.v, span));
        let knobs = self.knobs(&[
            (3, "Pre-Delay", s),
            (4, "Decay", s),
            (5, "Size", s),
            (7, "Diffusion", s),
            (6, "HF Damping", f),
            (9, "Low Cut", f),
            (8, "Width", Ink::Pan),
            (2, "Mix", s),
        ]);
        vec![
            row(10., model_row).into_any_element(),
            graph,
            row(4., knobs).into_any_element(),
        ]
    }

    fn delay(&mut self) -> Vec<AnyElement> {
        let (s, f) = (Ink::Send, Ink::Filter);
        let graph = self.picture(model::delay(&self.v));
        let grid = self.divisions();
        let switches = column(
            8.,
            vec![self.toggle(1, "Sync"), self.toggle(6, "Ping-Pong")],
        )
        .items_start()
        .into_any_element();
        let knobs = self.knobs(&[(3, "Time", s), (4, "Feedback", s), (5, "Mix", s)]);
        let under = self.knobs(&[
            (7, "Low Cut", f),
            (8, "High Cut", f),
            (9, "Mod Rate", Ink::Pan),
            (10, "Mod Depth", Ink::Pan),
        ]);
        vec![
            graph,
            row(14., vec![grid, switches, row(2., knobs).into_any_element()]).into_any_element(),
            row(20., under).justify_center().into_any_element(),
        ]
    }

    /// The Division choices as a grid: dotted, straight and triplet notes.
    fn divisions(&mut self) -> AnyElement {
        let Some(p) = self.param(2) else {
            return div().into_any_element();
        };
        let (name, choices) = (p.name.clone(), p.choices.clone());
        let on = PluginWindowModel::choice_index(p);
        let t = self.t;
        let mut group = self.scope.container();
        let mut rows = vec![];
        for (title, cells) in DIVISION_ROWS {
            let mut parts = vec![legend(title, t).w(px(56.)).into_any_element()];
            for cell in cells {
                let Some((i, text)) = cell.and_then(|i| Some((i, choices.get(i)?.clone()))) else {
                    parts.push(div().flex_none().w(px(DIVISION_WIDTH)).into_any_element());
                    continue;
                };
                let lit = on == Some(i);
                let view = self.view.clone();
                let short = text.split(' ').next().unwrap_or_default().to_owned();
                parts.push(
                    face(lit, t)
                        .id(("panel-division", i))
                        .w(px(DIVISION_WIDTH))
                        .h(px(24.))
                        .border_1()
                        .border_color(paint(t.surface.separator))
                        .round_px(3.)
                        .cursor_pointer()
                        .child(short)
                        .child(group.control_selected("radio", &text, true, None, lit))
                        .on_click(move |_, _, cx| {
                            view.update(cx, |v, cx| v.pick_choice(2, i, cx)).ok();
                        })
                        .into_any_element(),
                );
            }
            rows.push(row(4., parts).into_any_element());
        }
        div()
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .opacity(self.opacity(2))
            .children(rows)
            .child(group.this("radiogroup", &name, true))
            .into_any_element()
    }

    fn modulation(&mut self) -> Vec<AnyElement> {
        let (s, p) = (Ink::Send, Ink::Pan);
        let top = vec![
            self.choice(1, "Mode"),
            self.toggle(3, "Sync"),
            self.popup(4, "Division"),
            self.popup(8, "Stages"),
        ];
        let graph = self.picture(model::modulation(&self.v));
        let knobs = self.knobs(&[
            (2, "Rate", p),
            (5, "Depth", p),
            (6, "Delay", s),
            (7, "Feedback", s),
            (9, "Centre", Ink::Filter),
            (10, "Spread", p),
            (11, "Mix", s),
        ]);
        vec![
            row(14., top).into_any_element(),
            graph,
            row(0., knobs).justify_between().into_any_element(),
        ]
    }

    fn saturator(&mut self) -> Vec<AnyElement> {
        let top = vec![self.choice(2, "Curve"), self.choice(7, "Oversampling")];
        let pictures = vec![
            self.picture(model::saturator_curve(&self.v)),
            self.picture(model::saturator_wave(&self.v)),
        ];
        let knobs = self.knobs(&[
            (1, "Drive", Ink::Band(1)),
            (3, "Asymmetry", Ink::Band(1)),
            (4, "Tone", Ink::Filter),
            (5, "Mix", Ink::Send),
            (6, "Output", Ink::Gain),
        ]);
        [top, pictures, knobs]
            .into_iter()
            .map(|parts| row(0., parts).justify_between().into_any_element())
            .collect()
    }

    fn utility(&mut self) -> Vec<AnyElement> {
        let fan = self.picture(model::utility(&self.v));
        let knobs = self.knobs(&[
            (1, "Gain", Ink::Gain),
            (2, "Balance", Ink::Pan),
            (3, "Width", Ink::Pan),
        ]);
        let mode = vec![self.choice(8, "")];
        let first = vec![
            self.toggle(4, "Mono"),
            self.toggle(7, "Swap"),
            self.toggle(9, "DC Filter"),
        ];
        let second = vec![
            self.toggle(5, "Invert Left"),
            self.toggle(6, "Invert Right"),
        ];
        let right = column(
            10.,
            vec![
                row(10., knobs).into_any_element(),
                row(0., mode).into_any_element(),
                row(6., first).into_any_element(),
                row(6., second).into_any_element(),
            ],
        );
        vec![row(16., vec![fan, right.into_any_element()]).into_any_element()]
    }
}

// Drawing a picture's shapes.

fn place(o: Point<Pixels>, p: Pt) -> Point<Pixels> {
    point(o.x + px(p.0), o.y + px(p.1))
}

fn faded(ink: Ink, alpha: f32, t: &Theme) -> Hsla {
    paint(colour(ink, t)).opacity(alpha)
}

fn paint_shape(s: &Shape, o: Point<Pixels>, t: &Theme, window: &mut Window, cx: &mut App) {
    match s {
        Shape::Path {
            points,
            ink,
            width,
            dashed,
        } => {
            let mut p = PathBuilder::stroke(px(*width));
            if *dashed {
                p = p.dash_array(&[px(4.), px(3.)]);
            }
            p.add_polygon(
                &points.iter().map(|at| place(o, *at)).collect::<Vec<_>>(),
                false,
            );
            if let Ok(path) = p.build() {
                window.paint_path(path, faded(*ink, 1., t));
            }
        }
        Shape::Area { points, ink, alpha } => {
            let flat = points.iter().all(|p| (p.1 - points[0].1).abs() < 0.05);
            if flat {
                return;
            }
            let mut p = PathBuilder::fill();
            p.add_polygon(
                &points.iter().map(|at| place(o, *at)).collect::<Vec<_>>(),
                true,
            );
            if let Ok(path) = p.build() {
                window.paint_path(path, faded(*ink, *alpha, t));
            }
        }
        Shape::Rect {
            at,
            size: (w, h),
            ink,
            alpha,
        } => {
            let b = Bounds::new(place(o, *at), size(px(*w), px(*h)));
            window.paint_quad(fill(b, faded(*ink, *alpha, t)));
        }
        Shape::Text {
            at,
            text,
            ink,
            anchor,
            strong,
        } => {
            let mut font = window.text_style().font();
            if *strong {
                font.weight = FontWeight::SEMIBOLD;
            }
            font.features = crate::legend::digits_features();
            let run = TextRun {
                len: text.len(),
                font,
                color: faded(*ink, 1., t),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let points = px(if *strong { 11. } else { 10. });
            let line = window.text_system().shape_line(
                SharedString::from(text.clone()),
                points,
                &[run],
                None,
            );
            let mut from = place(o, *at);
            match anchor {
                Anchor::Left => {}
                Anchor::Middle => from.x -= line.width / 2.,
                Anchor::Right => from.x -= line.width,
            }
            line.paint(from, px(14.), TextAlign::Left, None, window, cx)
                .ok();
        }
    }
}
