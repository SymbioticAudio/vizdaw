//! The Step Editor's parts: the header, the overview, the ruler, the rows'
//! heads with their menus, the lower lane and the bottom bar.

use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, CursorStyle, ElementId, FontWeight, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point,
    Role, ShapedLine, Stateful, StatefulInteractiveElement, Styled, StyledText, Toggled, Window,
    anchored, canvas, deferred, div, point, prelude::FluentBuilder, px, rgb, size,
};
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::step_editor::{LowerLane, RowChange, RowFrame, StepFrame};
use vizdaw_app::theme::Theme;
use vizdaw_ffi::pattern::StepSizeRow;

use super::layout::{Fit, Span, lay_out, rect};
use super::painting::{
    grip, ink_at, mono, paint_lane, paint_overview, paint_steps, put_line, record_steps, strong,
};
use super::{
    CORNER, GAP, GROUP, HEAD_WIDTH, HEADER, LANE, LANE_HEIGHT, MenuKind, OVERVIEW, OVERVIEW_HEIGHT,
    ROW_HEIGHT, RULER_HEIGHT, SPARE, STEPS, StepEditorPane, StepEditorState, StepMenu,
};
use crate::appearance::{ThemedCorners as _, corner};
use crate::arrangement::colors::paint;
use crate::arrangement::{menu_list, menu_separator};
use crate::icons::{self, Face, steps as signs};
use crate::legend::cased;
use crate::list_editor::{Entry, bar_menu};
use crate::plugin_windows::{heading, lcd};
use crate::popup_list::popup_anchor;
use crate::registry::RegistryScope;
use crate::sheet_host::with_help;
use crate::shell::DocumentWindow;
use crate::transport_bar::colors as bar_colors;

/// One draw of a pattern.
pub(super) struct Draw<'a, 'b> {
    pub(super) view: &'a StepEditorPane,
    pub(super) state: &'a StepEditorState,
    pub(super) f: Rc<StepFrame>,
    pub(super) t: &'static Theme,
    pub(super) fit: Fit,
    pub(super) window: &'a Window,
    pub(super) cx: &'a mut Context<'b, DocumentWindow>,
}

impl Draw<'_, '_> {
    fn lit(&self) -> Hsla {
        paint(self.t.readout.text)
    }

    /// A text in a display, named `name` when it needs one.
    fn chip(&self, name: Option<&str>, text: &str, scope: &mut RegistryScope) -> gpui::Div {
        let node = match name {
            Some(name) => scope
                .control_with("text", name, true, Some(text), false)
                .into_any_element(),
            None => scope.control("text", text, true).into_any_element(),
        };
        lcd(12., self.t)
            .h(px(26.))
            .px(px(9.))
            .child(cased(text))
            .child(node)
    }

    /// A push button named `name`; `press` runs on a click.
    fn button(
        &mut self,
        name: &str,
        face: Face,
        scope: &mut RegistryScope,
        press: impl Fn(&mut DocumentWindow, &mut Window, &mut Context<DocumentWindow>) + 'static,
    ) -> Stateful<gpui::Div> {
        let face = match face {
            Face::Text(text) => cased(text).into_any_element(),
            icon => icon.element(scope),
        };
        lcd(12., self.t)
            .id(ElementId::Name(format!("step:{name}").into()))
            .role(Role::Button)
            .aria_label(name.to_owned())
            .h(px(26.))
            .px(px(9.))
            .gap(px(5.))
            .cursor_pointer()
            .child(face)
            .child(scope.control("button", name, true))
            .on_click(self.cx.listener(move |this, _, window, cx| {
                press(this, window, cx);
            }))
    }

    /// A button running `command` on what is selected.
    fn runs(
        &mut self,
        name: &str,
        face: Face,
        command: &'static str,
        scope: &mut RegistryScope,
    ) -> Stateful<gpui::Div> {
        self.button(name, face, scope, move |this, window, cx| {
            this.step_command(command, window, cx);
        })
    }

    /// The bare − or + beside a number.
    fn sign(
        &mut self,
        name: &str,
        more: bool,
        scope: &mut RegistryScope,
        press: impl Fn(&mut DocumentWindow, &mut Window, &mut Context<DocumentWindow>) + 'static,
    ) -> AnyElement {
        let face = Face::Text(if more { "+" } else { "\u{2212}" });
        with_help(self.button(name, face, scope, press), name.to_owned())
            .bg(gpui::transparent_black())
            .text_color(paint(self.t.text.primary))
            .text_size(px(17.))
            .px_0()
            .w(px(18.))
            .into_any_element()
    }

    pub(super) fn header(&mut self, scope: &mut RegistryScope) -> AnyElement {
        let f = self.f.clone();
        let mut row = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(GAP))
            .when(self.fit.narrow, |d| d.flex_wrap())
            .child(
                div()
                    .relative()
                    .flex_none()
                    .text_size(px(15.))
                    .font_weight(FontWeight::BOLD)
                    .child(GROUP)
                    .child(scope.control("text", GROUP, true)),
            );
        if !f.name.is_empty() {
            row = row.child(
                self.chip(None, &f.name, scope)
                    .max_w(px(280.))
                    .flex_shrink(1.)
                    .min_w_0()
                    .justify_start()
                    .overflow_hidden(),
            );
        }
        row = row.child(self.chip(None, &f.meets, scope));
        if let Some(tempo) = &self.state.tempo {
            row = row.child(self.chip(None, tempo, scope));
        }
        if f.muted {
            row = row.child(self.chip(None, "Muted", scope));
        }
        row.child(scope.this("group", HEADER, true))
            .into_any_element()
    }

    /// A panel with words at the left and a display at the right, or over
    /// each other in a narrow editor.
    fn halves(&self, height: f32, words: gpui::Div, display: impl IntoElement) -> gpui::Div {
        let r = px(corner(CORNER));
        let words = words
            .flex()
            .flex_col()
            .flex_none()
            .justify_center()
            .px(px(12.))
            .bg(paint(self.t.surface.panel));
        let display = div()
            .relative()
            .min_w_0()
            .h(px(height))
            .bg(paint(self.t.readout.background))
            .child(display);
        let el = div().relative().flex().flex_none();
        if self.fit.narrow {
            el.flex_col()
                .child(words.py(px(6.)).rounded_t(r))
                .child(display.flex_none().w_full().rounded_b(r))
        } else {
            el.child(words.w(px(HEAD_WIDTH)).h(px(height)).rounded_l(r))
                .child(display.flex_1().rounded_r(r))
        }
    }

    pub(super) fn overview(&mut self, scope: &mut RegistryScope) -> AnyElement {
        let f = self.f.clone();
        let (number, place, count) = (f.bar.number, f.bar.index + 1, f.bar.count);
        let which = if number == place {
            format!(" of {count} is shown below.")
        } else {
            format!(" ({place} of {count}) is shown below.")
        };
        let mut words = format!("Bar {number}{which}");
        if !f.overview.meets.is_empty() {
            words.push_str(" Arrows mark where all rows start together.");
        }
        let bold = 4..4 + number.to_string().len();
        let mut bars = scope.container();
        let mut recorder = bars.children();
        let (frame, playhead) = (f.clone(), self.state.playhead);
        let (song, marks) = (self.view.song.clone(), self.view.marks.clone());
        let painter = canvas(
            move |bounds, _, _| {
                let o = &frame.overview;
                let span = Span {
                    start: o.start,
                    end: o.end,
                    x: f32::from(bounds.left()),
                    w: (f32::from(bounds.size.width) - SPARE).max(1.),
                };
                song.set(span);
                for b in &o.bars {
                    let (x, to) = (span.x(b.start as f64), span.x(b.end as f64));
                    recorder.record(
                        "button",
                        &format!("Show bar {}", b.number),
                        rect(
                            x,
                            f32::from(bounds.top()),
                            to - x,
                            f32::from(bounds.size.height),
                        ),
                        true,
                        b.index == frame.bar.index,
                    );
                }
                let marks = marks.borrow_mut().on(&frame, span, bounds);
                (frame, span, marks)
            },
            move |bounds, (frame, span, marks), window, cx| {
                paint_overview(&frame, span, &marks, playhead, bounds, window, cx);
            },
        )
        .size_full();
        let display = div()
            .id("step-overview")
            .role(Role::Group)
            .aria_label(OVERVIEW)
            .relative()
            .size_full()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                self.cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.step_show_bar(e.position, window, cx);
                }),
            )
            .child(painter)
            .child(bars.this("group", OVERVIEW, true));
        let heading_text = OVERVIEW.replace("Song", "song");
        let words = div()
            .gap(px(6.))
            .line_height(px(18.))
            .child(heading(&cased(&heading_text), 10., self.t))
            .child(
                div()
                    .relative()
                    .child(StyledText::new(words.clone()).with_highlights([(bold, strong())]))
                    .child(scope.control("text", &words, true)),
            );
        self.halves(OVERVIEW_HEIGHT, words, display)
            .into_any_element()
    }

    pub(super) fn ruler(&mut self, scope: &mut RegistryScope) -> AnyElement {
        let f = self.f.clone();
        let ink = self.t.text.primary.rgb;
        let mut heads = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .w(px(self.fit.head))
            .pl(px(if self.fit.narrow { 6. } else { 12. }))
            .child(heading(&cased("Row"), 10., self.t).w(px(130.)));
        if !self.fit.narrow {
            heads = heads
                .child(
                    heading(&cased("Steps"), 10., self.t)
                        .w(px(80.))
                        .text_center(),
                )
                .child(heading(&cased("Step size"), 10., self.t));
        }
        let mut beats = scope.container();
        let mut recorder = beats.children();
        let painter = canvas(
            move |bounds, window, _| {
                let span = Span {
                    start: f.bar.start,
                    end: f.bar.end,
                    x: f32::from(bounds.left()),
                    w: (f32::from(bounds.size.width) - SPARE).max(1.),
                };
                let mut lines: Vec<(Point<Pixels>, ShapedLine)> = Vec::new();
                for (tick, beat) in f.bar.beats.iter().zip(f.bar.first_beat..) {
                    let text = format!("{}.{beat}", f.bar.number);
                    let line = mono(&text, 11., ink, window);
                    let at = point(px(span.x(*tick as f64) + 5.), bounds.top() + px(4.));
                    // One with no room is left out.
                    let clear = lines
                        .last()
                        .is_none_or(|(p, l)| p.x + l.width + px(4.) <= at.x);
                    if clear && at.x + line.width <= bounds.right() {
                        let place = Bounds::new(at, size(line.width, px(14.)));
                        recorder.record("text", &text, place, true, false);
                        lines.push((at, line));
                    }
                }
                lines
            },
            |_, lines, window, cx| {
                for (at, line) in lines {
                    put_line(&line, at, 14., window, cx);
                }
            },
        )
        .flex_1()
        .h_full();
        div()
            .flex()
            .flex_none()
            .h(px(RULER_HEIGHT))
            .overflow_hidden()
            .rounded_t(px(corner(CORNER)))
            .bg(paint(self.t.surface.raised))
            .child(heads)
            .child(painter)
            .into_any_element()
    }

    /// The heads beside the steps.
    pub(super) fn rows(
        &mut self,
        scope: &mut RegistryScope,
        menus: &mut RegistryScope,
    ) -> AnyElement {
        let f = self.f.clone();
        let mut heads_scope = scope.container();
        let heads: Vec<AnyElement> = f
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| self.head(i, r, &mut heads_scope, menus))
            .collect();
        let steps = self.steps(&mut scope.container());
        div()
            .flex()
            .flex_none()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(self.fit.head))
                    .children(heads),
            )
            .child(steps)
            .into_any_element()
    }

    fn head(
        &mut self,
        at: usize,
        r: &RowFrame,
        scope: &mut RegistryScope,
        menus: &mut RegistryScope,
    ) -> AnyElement {
        let (t, id, narrow) = (self.t, r.id, self.fit.narrow);
        let region = self.f.view.region;
        let command = move |command: &'static str| {
            move |this: &mut DocumentWindow, window: &mut Window, cx: &mut Context<_>| {
                this.step_row_command(region, id, command, window, cx);
            }
        };
        let mute = format!("Mute {}", r.name);
        let (mut face, mut ground) = (self.lit(), paint(t.readout.background));
        if r.muted {
            std::mem::swap(&mut face, &mut ground);
        }
        let press = command("pattern.mute_row");
        let mute = with_help(
            lcd(12., t)
                .id(("step-mute", at))
                .role(Role::CheckBox)
                .aria_label(mute.clone())
                .aria_toggled(Toggled::from(r.muted))
                .size(px(26.))
                .cursor_pointer()
                .bg(ground)
                .text_color(face)
                .child("M")
                .child(scope.control_selected("checkbox", &mute, true, None, r.muted)),
            mute,
        )
        .on_click(self.cx.listener(move |this, _, window, cx| {
            press(this, window, cx);
        }));
        let state = if r.muted { ", muted" } else { "" };
        let value = format!(
            "{} ({}), {} steps of {}, {}{state}",
            r.note, r.note_name, r.steps, r.size, r.words
        );
        let rename = command("pattern.rename_row");
        let name = with_help(
            div()
                .id(("step-name", at))
                .relative()
                .flex()
                .flex_col()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .line_height(px(16.))
                .map(|d| if narrow { d.flex_1() } else { d.w(px(98.)) })
                .child(div().font_weight(FontWeight::BOLD).child(r.name.clone()))
                .child(
                    div()
                        .text_size(px(10.))
                        .line_height(px(13.))
                        .child(format!("{} \u{b7} {}", r.note, r.words)),
                ),
            format!("{}: {value}", r.name),
        )
        .on_click(
            self.cx
                .listener(move |this, e: &gpui::ClickEvent, window, cx| {
                    if e.click_count() == 2 {
                        rename(this, window, cx);
                    }
                }),
        );
        let mut el = div()
            .id(("step-row", at))
            .role(Role::Row)
            .aria_label(r.name.clone())
            .aria_value(value.clone())
            .aria_selected(r.selected)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(ROW_HEIGHT))
            .pl(px(if narrow { 6. } else { 12. }))
            .pr(px(if narrow { 4. } else { 10. }))
            .border_t_1()
            .border_color(ink_at(t.text.primary.rgb, 0.18))
            .bg(paint(if r.selected {
                t.surface.raised
            } else {
                t.surface.panel
            }))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                self.cx.listener(move |this, _, window, cx| {
                    this.step_pressed_row(id, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                self.cx
                    .listener(move |this, e: &MouseDownEvent, window, cx| {
                        this.step_pressed_row(id, window, cx);
                        this.step_editor.menu = Some(StepMenu {
                            region,
                            row: id,
                            kind: MenuKind::Row(e.position),
                        });
                    }),
            )
            .child(scope.control_selected("row", &r.name, true, Some(&value), r.selected))
            .when(r.selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(px(4.))
                        .bg(paint(t.surface.focus_ring)),
                )
            })
            .child(mute)
            .child(name);
        if !narrow {
            let fewer = self.sign(
                &format!("Fewer steps in {}", r.name),
                false,
                scope,
                command("pattern.shorter"),
            );
            let count = r.steps.to_string();
            let count = self
                .chip(Some(&format!("Steps in {}", r.name)), &count, scope)
                .px_0()
                .w(px(32.));
            let more = self.sign(
                &format!("More steps in {}", r.name),
                true,
                scope,
                command("pattern.longer"),
            );
            let size = self.size_picker(at, r, scope, menus);
            el = el.child(fewer).child(count).child(more).child(size);
        }
        el.into_any_element()
    }

    /// A row's step size, and the sizes when its menu is open.
    fn size_picker(
        &mut self,
        at: usize,
        r: &RowFrame,
        scope: &mut RegistryScope,
        menus: &mut RegistryScope,
    ) -> AnyElement {
        let (id, region) = (r.id, self.f.view.region);
        let name = format!("Step size of {}", r.name);
        let menu = StepMenu {
            region,
            row: id,
            kind: MenuKind::Size,
        };
        let open = self.view.menu == Some(menu);
        let mut el = lcd(12., self.t)
            .id(("step-size", at))
            .role(Role::ComboBox)
            .aria_label(name.clone())
            .aria_value(r.size)
            .aria_expanded(open)
            .h(px(26.))
            .w(px(70.))
            .px(px(8.))
            .justify_between()
            .cursor_pointer()
            .child(r.size)
            .child(icons::icon(scope, AppIcon::MenuDown, icons::SMALL))
            .child(scope.control_with("menu", &name, true, Some(r.size), false))
            .on_click(self.cx.listener(move |this, _, _, cx| {
                let open = this.step_editor.menu == Some(menu);
                this.step_editor.menu = (!open).then_some(menu);
                cx.notify();
            }));
        if open {
            let entries = SIZES
                .iter()
                .map(|(title, size)| {
                    let size = *size;
                    Entry::item(title, None, *title == r.size, move |this, cx| {
                        let change = RowChange {
                            size: Some(size),
                            ..RowChange::default()
                        };
                        this.with_model(cx, |d| d.change_step_row(region, id, change));
                    })
                })
                .collect();
            let close = |this: &mut DocumentWindow| this.step_editor.menu = None;
            el = el.children(bar_menu(
                "step-sizes",
                entries,
                close,
                &mut menus.container(),
                self.window,
                self.cx,
            ));
        }
        el.into_any_element()
    }

    /// The steps of the bar shown, over all rows.
    fn steps(&mut self, scope: &mut RegistryScope) -> AnyElement {
        let f = self.f.clone();
        let height = f.rows.len() as f32 * ROW_HEIGHT;
        let (playhead, playing) = (self.state.playhead, self.state.playing);
        let drawn = self.view.drawn.clone();
        let mut recorder = scope.children();
        let painter = canvas(
            move |bounds, window, _| {
                let d = lay_out(&f, bounds, playhead, playing);
                record_steps(&f, &d, &mut recorder);
                let grips: Vec<_> = d
                    .ends
                    .iter()
                    .map(|(_, b)| window.insert_hitbox(grip(*b), HitboxBehavior::Normal))
                    .collect();
                *drawn.borrow_mut() = d.clone();
                (f, d, grips)
            },
            |bounds, (f, d, grips), window, _| {
                paint_steps(&f, &d, bounds, window);
                for g in &grips {
                    window.set_cursor_style(CursorStyle::ResizeLeftRight, g);
                }
            },
        )
        .size_full();
        div()
            .id("step-grid")
            .role(Role::Grid)
            .aria_label(STEPS)
            .aria_value(self.f.lower.text.clone())
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(height))
            .bg(paint(self.t.readout.background))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                self.cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.step_press(e, window, cx);
                }),
            )
            .child(painter)
            .child(scope.this("grid", STEPS, true))
            .into_any_element()
    }

    pub(super) fn lane(&mut self, scope: &mut RegistryScope) -> AnyElement {
        let f = self.f.clone();
        let chosen = f.view.lower;
        let row = f.rows.iter().find(|r| r.selected);
        let name = row.map_or(0, |r| r.name.len());
        let mut choice = scope.container();
        let items: Vec<AnyElement> = [
            (LowerLane::Velocity, "Velocity", Face::Text("Velocity")),
            (LowerLane::Repeats, "Repeats", signs::REPEATS),
        ]
        .into_iter()
        .map(|(lane, name, face)| {
            let on = lane == chosen;
            let face = match face {
                Face::Text(text) => cased(text).into_any_element(),
                icon => icon.element(&choice),
            };
            let (mut text, mut back) = (self.lit(), paint(self.t.readout.background));
            if on {
                std::mem::swap(&mut text, &mut back);
            }
            lcd(11., self.t)
                .id(name)
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_toggled(Toggled::from(on))
                .h(px(22.))
                .px(px(10.))
                .cursor_pointer()
                .bg(back)
                .text_color(text)
                .child(face)
                .child(choice.control_selected("radio", name, true, None, on))
                .when(!on, |d| {
                    d.on_click(self.cx.listener(|this, _, window, cx| {
                        this.step_command("pattern.show_repeats", window, cx);
                    }))
                })
                .into_any_element()
        })
        .collect();
        let choice = div()
            .id("step-lane-shows")
            .role(Role::RadioGroup)
            .aria_label("Lane shows")
            .relative()
            .flex()
            .flex_none()
            .p(px(2.))
            .round_px(CORNER)
            .bg(paint(self.t.readout.background))
            .children(items)
            .child(choice.this("radiogroup", "Lane shows", true));
        let text = f.lower.text.clone();
        let words = div()
            .gap(px(9.))
            .child(
                div()
                    .relative()
                    .child(
                        StyledText::new(text.clone())
                            .with_highlights([(0..name.min(text.len()), strong())]),
                    )
                    .child(scope.control_with("text", "Selected step", true, Some(&text), false)),
            )
            .child(div().flex().child(choice));

        let mut bars = scope.container();
        let mut recorder = bars.children();
        let place = self.view.lane.clone();
        let painter = canvas(
            move |bounds, _, _| {
                let span = Span {
                    start: f.bar.start,
                    end: f.bar.end,
                    x: f32::from(bounds.left()),
                    w: (f32::from(bounds.size.width) - SPARE).max(1.),
                };
                place.set((bounds, span));
                let of = match f.view.lower {
                    LowerLane::Velocity => "Velocity",
                    LowerLane::Repeats => "Repeats",
                };
                let row = f.rows.iter().find(|r| r.selected);
                let row_name = row.map_or("", |r| r.name.as_str());
                for b in &f.lower.bars {
                    let (from, to) = (span.x(b.start as f64), span.x(b.end as f64));
                    let place = rect(
                        from,
                        f32::from(bounds.top()),
                        to - from,
                        f32::from(bounds.size.height),
                    );
                    let later = if b.later_pass { ", later pass" } else { "" };
                    let name = format!("{of} of {row_name} step {}{later}", b.step + 1);
                    recorder.record_value("slider", &name, place, false, &b.label);
                }
                (f, span)
            },
            |bounds, (f, span), window, cx| paint_lane(&f, span, bounds, window, cx),
        )
        .size_full();
        let display = div()
            .id("step-lane")
            .role(Role::Group)
            .aria_label(LANE)
            .relative()
            .size_full()
            .cursor(CursorStyle::ResizeUpDown)
            .on_mouse_down(
                MouseButton::Left,
                self.cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.step_lane_press(e.position, window, cx);
                }),
            )
            .child(painter)
            .child(bars.this("group", LANE, true));
        self.halves(LANE_HEIGHT, words, display).into_any_element()
    }

    /// `items` over their caption.
    fn group(&self, items: Vec<AnyElement>, caption: &str) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .child(div().flex().items_center().gap(px(2.)).children(items))
            .child(heading(&cased(caption), 10., self.t).line_height(px(14.)))
            .into_any_element()
    }

    pub(super) fn bar(&mut self, scope: &mut RegistryScope) -> AnyElement {
        let b = self.f.bottom.clone();
        let swing = vec![
            self.sign("Less swing", false, scope, |this, window, cx| {
                this.step_command("pattern.swing_down", window, cx);
            }),
            self.chip(Some("Swing"), &b.swing_text, scope)
                .w(px(96.))
                .into_any_element(),
            self.sign("More swing", true, scope, |this, window, cx| {
                this.step_command("pattern.swing_up", window, cx);
            }),
        ];
        let spread = vec![
            self.sign("Fewer hits", false, scope, |this, window, cx| {
                this.step_command("pattern.fewer_hits", window, cx);
            }),
            self.chip(Some("Hits to spread"), &b.hits_text, scope)
                .w(px(80.))
                .px_0()
                .into_any_element(),
            self.sign("More hits", true, scope, |this, window, cx| {
                this.step_command("pattern.more_hits", window, cx);
            }),
            with_help(
                self.runs("Spread", signs::SPREAD, "pattern.spread", scope),
                "Places this many hits in the row as evenly as they go",
            )
            .ml(px(4.))
            .into_any_element(),
            with_help(
                self.runs("Turn", signs::TURN, "pattern.turn", scope),
                "Moves the row's hits one step later",
            )
            .ml(px(4.))
            .into_any_element(),
        ];
        let add = self
            .button(
                "Add row",
                Face::Icon(AppIcon::Add),
                scope,
                |this, window, cx| {
                    this.step_command("pattern.add_row", window, cx);
                },
            )
            .child(cased("Row"))
            .into_any_element();
        let convert = with_help(
            self.runs(
                "Convert to notes",
                Face::Text("Convert to notes"),
                "pattern.to_notes",
                scope,
            ),
            "Makes this pattern a plain region of notes",
        )
        .into_any_element();
        let (swing, spread, add, convert) = (
            self.group(swing, "Swing"),
            self.group(spread, "Spread hits evenly"),
            self.group(vec![add], "Add"),
            self.group(vec![convert], "Plain region"),
        );
        let narrow = self.fit.narrow;
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .p(px(12.))
            .bg(paint(self.t.surface.panel))
            .round_px(CORNER)
            .when(narrow, |d| d.flex_wrap().gap(px(8.)).p(px(6.)))
            .child(swing)
            .child(spread)
            .when(!narrow, |d| d.child(div().flex_1()))
            .child(add)
            .child(convert)
            .into_any_element()
    }

    /// The menu of the row pressed with the other button.
    pub(super) fn row_menu(&mut self, menus: &mut RegistryScope) -> Vec<AnyElement> {
        let Some(StepMenu {
            region,
            row,
            kind: MenuKind::Row(at),
        }) = self.view.menu
        else {
            return vec![];
        };
        let view = self.window.viewport_size();
        let backdrop = deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("step-row-menu-backdrop")
                    .w(view.width)
                    .h(view.height)
                    .occlude()
                    .on_any_mouse_down(self.cx.listener(|this, _, _, cx| {
                        this.step_editor.menu = None;
                        cx.notify();
                    })),
            ),
        )
        .with_priority(1)
        .into_any_element();
        let mut scope = menus.container();
        let mut list = menu_list("step-row-menu", &scope);
        for (n, command) in ROW_COMMANDS.iter().enumerate() {
            let Some(command) = *command else {
                list = list.child(menu_separator());
                continue;
            };
            let title = core_control::registry::find(command).map_or(command, |c| c.title);
            list = list.child(
                div()
                    .id(("step-row-menu-item", n))
                    .role(Role::MenuItem)
                    .aria_label(title)
                    .relative()
                    .px_3()
                    .py_1()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(bar_colors::button())))
                    .child(title)
                    .child(scope.control("menuitem", title, true))
                    .on_click(self.cx.listener(move |this, _, window, cx| {
                        this.step_editor.menu = None;
                        this.step_row_command(region, row, command, window, cx);
                    })),
            );
        }
        let list = deferred(popup_anchor().position(at).child(list))
            .with_priority(2)
            .into_any_element();
        vec![backdrop, list]
    }
}

/// A row's menu.
const ROW_COMMANDS: &[Option<&str>] = &[
    Some("pattern.rename_row"),
    Some("pattern.change_note"),
    Some("pattern.hit_length"),
    None,
    Some("pattern.longer"),
    Some("pattern.shorter"),
    Some("pattern.next_size"),
    None,
    Some("pattern.row_up"),
    Some("pattern.row_down"),
    Some("pattern.remove_row"),
];

/// The step sizes by their titles, longest first.
const SIZES: [(&str, StepSizeRow); 8] = [
    ("1/4", StepSizeRow::Quarter),
    ("1/4T", StepSizeRow::QuarterT),
    ("1/8", StepSizeRow::Eighth),
    ("1/8T", StepSizeRow::EighthT),
    ("1/16", StepSizeRow::Sixteenth),
    ("1/16T", StepSizeRow::SixteenthT),
    ("1/32", StepSizeRow::ThirtySecond),
    ("1/32T", StepSizeRow::ThirtySecondT),
];
