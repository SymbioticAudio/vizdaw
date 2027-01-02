//! The piano roll's expression pane (Swift `ExpressionPaneView.draw`,
//! `E/ExpressionPaneView.swift:73-115`), under the audio region strip: a
//! 96-point canvas with a 64-point side column holding the kind's short
//! title, and over the time area each edit-track note's shade and the
//! steps of its per-note values as one line. Pitch bend also draws its
//! centre line.
//!
//! The layout and the values are the model's (`vizdaw_app::piano_roll`);
//! this draws them. The tree is a `group` labelled with the kind, holding a
//! `button` (the kind's short title) over the side column. Nothing reads
//! the session while drawing: the notes are the roll's, held in the state.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{
    AnyElement, Bounds, ContentMask, Context, DispatchPhase, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels,
    Point, Styled, Window, canvas, div, fill, point, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::arrangement::{self, TimeAxis};
use vizdaw_app::editor::DetailSlot;
use vizdaw_app::piano_roll::{
    ExpressionFrame, ExpressionKind, ExpressionStroke, PANE_HEIGHT, SIDE, ValueAxis, group_label,
    steps,
};
use vizdaw_ffi::events::EventRow;

pub use vizdaw_app::piano_roll::EXPRESSION;

use crate::arrangement::{canvas_rect, colors, paint_text, with_alpha};
use crate::list_editor::{Entry, bar_menu};
use crate::piano_roll::{PianoRoll, RollMenu, close_roll_menu};
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;

/// A note's shade over the pane (`E/ExpressionPaneView.swift:98`).
const SHADE_ALPHA: f32 = 0.08;
/// The pitch-bend centre line's height (`:89`).
const CENTRE_HEIGHT: f32 = 0.5;

/// What the pane draws of the document this frame.
#[derive(Debug, Clone)]
pub(crate) struct ExpressionState {
    kind: ExpressionKind,
    /// The edit track's colour index.
    colour: usize,
    /// The edit track's notes (none with no edit track).
    notes: Arc<[EventRow]>,
    selected: HashSet<u64>,
}

impl ExpressionState {
    /// The pane of `slot`'s roll; `None` while it is hidden in the layout.
    /// It shows with no edit track too, with no notes (Swift draws its
    /// title and centre line then).
    pub(crate) fn of(d: &DocumentModel, slot: DetailSlot) -> Option<ExpressionState> {
        if !d.layout().piano_roll.show_expression {
            return None;
        }
        let lane = d.roll_edit_lane_in(slot);
        Some(ExpressionState {
            kind: d.layout().piano_roll.expression_kind(),
            colour: lane.map_or(0, |l| d.roll_color_index(l)),
            notes: lane.map_or_else(|| Arc::from(vec![]), |l| d.roll_notes_in(slot, l)),
            selected: d.selection().events.iter().copied().collect(),
        })
    }
}

/// One note on screen: its x span, the corners of its steps, whether it
/// is selected.
struct NoteDraw {
    x0: f32,
    x1: f32,
    line: Vec<(f32, f32)>,
    selected: bool,
    /// Hidden by its region's edge: drawn faint.
    hidden: bool,
}

/// One frame of the pane, laid out in pane points.
struct Prepared {
    title: String,
    centre: Option<f32>,
    colour: usize,
    notes: Vec<NoteDraw>,
}

/// Lays out the frame in a pane `width` × `height`.
fn prepare(state: &ExpressionState, axis: &TimeAxis, width: f32, height: f32) -> Prepared {
    let values = ValueAxis::new(height, ValueAxis::INSET);
    let from = axis.tick_at(0.);
    let to = axis.tick_at((width - SIDE).max(0.));
    let row = state.kind.row();
    let neutral = state.kind.neutral();
    let notes = state
        .notes
        .iter()
        .filter(|n| n.tick <= to && n.tick + n.duration >= from)
        .map(|n| {
            let mut line = vec![];
            for s in steps(n, row, neutral) {
                let y = values.y(s.value);
                line.push((SIDE + axis.x(s.from), y));
                line.push((SIDE + axis.x(s.to), y));
            }
            NoteDraw {
                x0: SIDE + axis.x(n.tick),
                x1: SIDE + axis.x(n.tick + n.duration),
                line,
                selected: state.selected.contains(&n.id),
                hidden: n.hidden,
            }
        })
        .collect();
    Prepared {
        title: format!("{} \u{25be}", state.kind.short_title()),
        centre: (state.kind == ExpressionKind::PitchBend).then(|| values.y(state.kind.neutral())),
        colour: state.colour,
        notes,
    }
}

impl Prepared {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut gpui::App) {
        let o = bounds.origin;
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, rgb(colors::canvas())));
            window.paint_quad(fill(canvas_rect(o, 0., 0., SIDE, h), rgb(colors::ruler())));
            window.paint_quad(fill(canvas_rect(o, 0., 0., w, 1.), colors::separator()));
            paint_text(
                &self.title,
                o.x + px(6.),
                o.y + px(6.),
                colors::label(),
                window,
                cx,
            );
            let area = canvas_rect(o, SIDE, 0., (w - SIDE).max(0.), h);
            window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                if let Some(y) = self.centre {
                    window.paint_quad(fill(
                        canvas_rect(o, SIDE, y, w, CENTRE_HEIGHT),
                        colors::separator(),
                    ));
                }
                let colour = colors::swatch(self.colour);
                for n in &self.notes {
                    let faint = if n.hidden { colors::MUTED_ALPHA } else { 1. };
                    window.paint_quad(fill(
                        canvas_rect(o, n.x0, 0., (n.x1 - n.x0).max(1.), h),
                        with_alpha(colour, SHADE_ALPHA * faint),
                    ));
                    let (ink, width) = if n.selected {
                        (colors::selected_ink(), 2.5)
                    } else {
                        (colour, 1.5)
                    };
                    let mut p = PathBuilder::stroke(px(width));
                    for (i, &(x, y)) in n.line.iter().enumerate() {
                        let at = point(o.x + px(x), o.y + px(y));
                        if i == 0 {
                            p.move_to(at);
                        } else {
                            p.line_to(at);
                        }
                    }
                    if let Ok(path) = p.build() {
                        window.paint_path(path, with_alpha(ink, faint));
                    }
                }
            });
        });
    }
}

/// The pane under the strip: one canvas the roll's full width, recorded in
/// `scope` (the group, then its kind button).
pub(crate) fn render(
    roll: &PianoRoll,
    state: ExpressionState,
    axis: TimeAxis,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let weak = cx.entity().downgrade();
    let mut recorder = scope.children();
    let layout_cell = roll.expression_layout.clone();
    let kind = state.kind;
    let menu = (roll.menu == Some(RollMenu::Expression)).then(|| {
        // Swift's checkmark is the toggle's on.
        let entries = ExpressionKind::CHOICES
            .iter()
            .map(|&k| {
                let entry = Entry::toggle(&k.title(), k == kind, move |this, cx| {
                    this.with_model(cx, |d| d.set_roll_expression_kind(k));
                });
                if k == ExpressionKind::PitchBend {
                    entry.with_icon(AppIcon::LaneBend)
                } else {
                    entry
                }
            })
            .collect();
        bar_menu(
            "roll-expression-menu",
            entries,
            close_roll_menu,
            &mut scope.container(),
            window,
            cx,
        )
    });
    let painter = canvas(
        move |bounds, _, _| {
            layout_cell.set(bounds);
            recorder.record(
                "button",
                &kind.short_title(),
                canvas_rect(bounds.origin, 0., 0., SIDE, f32::from(bounds.size.height)),
                true,
                false,
            );
            prepare(
                &state,
                &axis,
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            )
        },
        move |bounds, prepared, window, cx| {
            prepared.paint(bounds, window, cx);
            // A press follows the pointer anywhere in the window.
            let moved = weak.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.pressed_button == Some(MouseButton::Left) {
                    moved
                        .update(cx, |this, cx| this.expression_drag_to(e.position, cx))
                        .ok();
                }
            });
            let released = weak.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                    released
                        .update(cx, |this, cx| this.expression_release(cx))
                        .ok();
                }
            });
        },
    )
    .size_full();
    let pane = div()
        .id("piano-roll-expression")
        .size_full()
        .overflow_hidden()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                this.expression_press(e, window, cx)
            }),
        )
        .child(painter)
        .child(scope.this("group", &group_label(kind), true));
    // The menu hangs from the side column, outside the pane's clip; the
    // anchor keeps it inside the window at the bottom edge.
    div()
        .relative()
        .flex_none()
        .w_full()
        .h(px(PANE_HEIGHT))
        .child(pane)
        .children(menu.map(|m| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(SIDE))
                .h_full()
                .children(m)
        }))
        .into_any_element()
}

impl DocumentWindow {
    /// Runs `f` on the document with the pane's stroke and its frame now
    /// (the roll's axis, the pane's height as drawn).
    fn with_expression_stroke(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentModel, &mut ExpressionStroke, &ExpressionFrame),
    ) {
        let frame = ExpressionFrame {
            axis: *self.piano_roll.axis(),
            height: f32::from(self.piano_roll.expression_layout.get().size.height),
        };
        let mut stroke = std::mem::take(&mut self.piano_roll.expression_stroke);
        self.with_model(cx, |d| f(d, &mut stroke, &frame));
        self.piano_roll.expression_stroke = stroke;
        cx.notify();
    }

    /// Window point `at` in pane points.
    fn expression_point(&self, at: Point<Pixels>) -> arrangement::Point {
        let o = self.piano_roll.expression_layout.get().origin;
        arrangement::Point {
            x: f32::from(at.x - o.x),
            y: f32::from(at.y - o.y),
        }
    }

    /// A press on the pane: the roll's canvas takes the keyboard (so
    /// Escape reaches it), then the stroke begins.
    pub(crate) fn expression_press(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.piano_roll.focus, cx);
        // The side column opens the kind menu and starts no stroke
        // (`E/ExpressionPaneView.swift:186-189`).
        if f32::from(e.position.x - self.piano_roll.expression_layout.get().origin.x) < SIDE {
            self.toggle_roll_menu(RollMenu::Expression, cx);
            cx.stop_propagation();
            return;
        }
        let slot = self.piano_roll.slot;
        let at = self.expression_point(e.position);
        self.with_expression_stroke(cx, |d, s, _| d.expression_began_in(slot, s, at));
        cx.stop_propagation();
    }

    /// The pointer moved with the button down.
    pub(crate) fn expression_drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.piano_roll.expression_stroke.pressing() {
            return;
        }
        let slot = self.piano_roll.slot;
        let at = self.expression_point(at);
        self.with_expression_stroke(cx, |d, s, f| d.expression_moved_in(slot, s, f, at));
    }

    /// The button is up: the stroke ends, or a tap.
    pub(crate) fn expression_release(&mut self, cx: &mut Context<Self>) {
        if !self.piano_roll.expression_stroke.pressing() {
            return;
        }
        let slot = self.piano_roll.slot;
        self.with_expression_stroke(cx, |d, s, f| d.expression_ended_in(slot, s, f));
    }

    /// Escape or the roll leaving: the stroke is dropped and its gesture
    /// aborted. Whether anything was held.
    pub(crate) fn cancel_expression(&mut self, cx: &mut Context<Self>) -> bool {
        let slot = self.piano_roll.slot;
        let mut stroke = std::mem::take(&mut self.piano_roll.expression_stroke);
        let cancelled = self
            .with_model(cx, |d| d.expression_cancel_in(slot, &mut stroke))
            .unwrap_or(false);
        self.piano_roll.expression_stroke = stroke;
        if cancelled {
            cx.notify();
        }
        cancelled
    }
}
