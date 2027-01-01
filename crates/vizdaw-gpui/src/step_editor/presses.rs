//! The pointer and the keyboard in the Step Editor: what is pressed, how a
//! press goes on and ends, and the commands the buttons run.

use gpui::{Context, Focusable as _, MouseDownEvent, Pixels, Point, Window, point, px};
use vizdaw_app::DocumentModel;

use super::layout::Fit;
use super::painting::grip;
use super::{
    LANE_BAR, LANE_FOOT, ROW_HEIGHT, RULER_HEIGHT, StepEditorPane, StepEditorState, StepMenu,
};
use crate::menus::RunCommand;
use crate::shell::DocumentWindow;

/// What the pointer holds, on the pattern, row and bar it was pressed on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Press {
    region: u64,
    row: u64,
    bar: i64,
    /// Where it was last.
    at: Point<Pixels>,
    kind: PressKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PressKind {
    /// Painting steps, last at this tick.
    Steps(i64),
    /// In the lower lane, last at this tick and this part of its height.
    Lower(i64, f64),
    RowEnd,
}

impl DocumentWindow {
    /// This window's Step Editor.
    pub fn step_editor(&self) -> &StepEditorPane {
        &self.step_editor
    }

    /// Runs `id` on what this editor has selected.
    pub(super) fn step_command(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slot = self.step_editor.slot;
        self.with_model(cx, |d| d.step_editor_used(slot));
        self.run_command(&RunCommand::new(id), window, cx);
    }

    /// Runs `id` on row `row` of pattern `region`, which it selects.
    pub(super) fn step_row_command(
        &mut self,
        region: u64,
        row: u64,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slot = self.step_editor.slot;
        // A row that is gone, or is another pattern's now: nothing else may
        // take its command.
        let selected = self.with_model(cx, |d| {
            let here = d.step_view(slot).is_some_and(|v| v.region == region);
            here && d.select_step_row(slot, row, None)
        });
        if selected == Some(true) {
            self.step_command(id, window, cx);
        }
    }

    /// A press in the editor: it has the keyboard, and its menu closes.
    fn step_took_press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step_editor.menu = None;
        window.focus(&self.step_editor.focus, cx);
        window.prevent_default();
        cx.notify();
    }

    pub(super) fn step_pressed_row(
        &mut self,
        row: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_took_press(window, cx);
        let slot = self.step_editor.slot;
        self.with_model(cx, |d| d.select_step_row(slot, row, None));
    }

    /// A click in the overview shows the bar there.
    pub(super) fn step_show_bar(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_took_press(window, cx);
        let slot = self.step_editor.slot;
        let tick = self.step_editor.song.get().tick(at.x);
        self.with_model(cx, |d| {
            d.step_editor_used(slot);
            if let Some(bar) = d.step_bar_at(slot, tick) {
                d.show_step_bar(slot, bar);
            }
        });
    }

    /// A press on the steps: a row's end, else the step there. With ⇧ an
    /// off step turns on, and an on step gets one more repeat.
    pub(super) fn step_press(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_took_press(window, cx);
        let slot = self.step_editor.slot;
        let drawn = self.step_editor.drawn.clone();
        let drawn = drawn.borrow();
        let end = drawn
            .ends
            .iter()
            .find(|(_, b)| grip(*b).contains(&e.position));
        if let Some(row) = end.and_then(|(i, _)| drawn.rows.get(*i)) {
            self.with_model(cx, |d| d.begin_row_end_drag(slot, *row));
            self.step_hold(PressKind::RowEnd, e.position, cx);
            return;
        }
        let place = (f32::from(e.position.y) - drawn.top) / ROW_HEIGHT;
        let Some(row) = drawn.rows.get(place.max(0.) as usize).copied() else {
            return;
        };
        let tick = drawn.span.tick(e.position.x);
        let cell = drawn
            .cells
            .iter()
            .find(|c| c.row == row && (c.start..c.end).contains(&tick));
        let Some(step) = cell.map(|c| c.step) else {
            // Beside the bar: the row only.
            self.with_model(cx, |d| d.select_step_row(slot, row, None));
            return;
        };
        if e.modifiers.shift {
            self.with_model(cx, |d| d.add_step_repeat(slot, row, step));
            return;
        }
        self.with_model(cx, |d| d.begin_step_stroke(slot, row, step));
        self.step_hold(PressKind::Steps(tick), e.position, cx);
    }

    /// The pointer holds `kind` from now on, on the row just selected.
    fn step_hold(&mut self, kind: PressKind, at: Point<Pixels>, cx: &Context<Self>) {
        let slot = self.step_editor.slot;
        let view = self.read_model(cx, |d| d.step_view(slot)).flatten();
        self.step_editor.press = view.map(|v| Press {
            region: v.region,
            row: v.row,
            bar: v.bar,
            at,
            kind,
        });
    }

    /// Another pattern, row or bar shows than the press began on: it would
    /// go on over steps that nobody touched.
    fn step_press_lost(&self, cx: &Context<Self>) -> bool {
        let slot = self.step_editor.slot;
        self.step_editor.press.is_some_and(|p| {
            let view = self.read_model(cx, |d| d.step_view(slot)).flatten();
            view.is_none_or(|v| v.region != p.region || v.row != p.row || v.bar != p.bar)
        })
    }

    /// The time and the part of the highest bar at `at` in the lane.
    fn step_lane_at(&self, at: Point<Pixels>) -> (i64, f64) {
        let (bounds, span) = self.step_editor.lane.get();
        let foot = bounds.bottom() - px(LANE_FOOT);
        let value = f64::from(f32::from(foot - at.y) / LANE_BAR);
        (span.tick(at.x), value)
    }

    pub(super) fn step_lane_press(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_took_press(window, cx);
        let slot = self.step_editor.slot;
        let (tick, value) = self.step_lane_at(at);
        let row = self.read_model(cx, |d| d.step_view(slot)).flatten();
        let Some(row) = row.map(|v| v.row) else {
            return;
        };
        if let Some((step, ..)) = self.steps_between(row, tick, tick).first().copied() {
            self.with_model(cx, |d| d.begin_lower_drag(slot, step, value));
            self.step_hold(PressKind::Lower(tick, value), at, cx);
        }
    }

    /// The steps of row `row` that the pointer is on from tick `from` to
    /// tick `to`, in the order it crosses them, each with its part shown.
    fn steps_between(&self, row: u64, from: i64, to: i64) -> Vec<(u32, i64, i64)> {
        let drawn = self.step_editor.drawn.borrow();
        let on = drawn
            .cells
            .iter()
            .filter(|c| c.row == row && c.start <= from.max(to) && c.end > from.min(to));
        let mut steps: Vec<_> = on.map(|c| (c.step, c.start, c.end)).collect();
        if to < from {
            steps.reverse();
        }
        steps
    }

    /// What a drag in the lane from `from` to `to`, each a time and a
    /// value, gives the steps of row `row`: the one the pointer is on now
    /// the new value, the ones it crossed the values of the line between
    /// the two, and the one it left what that has already.
    fn lower_between(&self, row: u64, from: (i64, f64), to: (i64, f64)) -> Vec<(u32, f64)> {
        let steps = self.steps_between(row, from.0, to.0).into_iter();
        steps
            .filter_map(|(step, start, end)| {
                let on = |tick: i64| (start..end).contains(&tick);
                if on(to.0) {
                    return Some((step, to.1));
                }
                if on(from.0) {
                    return None;
                }
                let middle = (start + end) as f64 / 2. - from.0 as f64;
                let part = (middle / (to.0 - from.0) as f64).clamp(0., 1.);
                Some((step, from.1 + part * (to.1 - from.1)))
            })
            .collect()
    }

    /// The pointer moved, the button `held` or not.
    pub(super) fn step_moved(&mut self, at: Point<Pixels>, held: bool, cx: &mut Context<Self>) {
        if self.step_press_lost(cx) {
            self.step_end_press(cx);
        }
        let Some(press) = self.step_editor.press else {
            return;
        };
        if !held {
            // Its release was lost.
            self.step_let_go(cx);
            return;
        }
        let (slot, row) = (self.step_editor.slot, press.row);
        let tick = self.step_editor.drawn.borrow().span.tick(at.x);
        let kind = match press.kind {
            PressKind::Steps(was) => {
                let steps = self.steps_between(row, was, tick);
                self.with_model(cx, |d| {
                    for (step, ..) in steps {
                        d.extend_step_stroke(slot, row, step);
                    }
                });
                PressKind::Steps(tick)
            }
            PressKind::Lower(tick, value) => {
                let now = self.step_lane_at(at);
                let steps = self.lower_between(row, (tick, value), now);
                self.with_model(cx, |d| {
                    for (step, value) in steps {
                        d.extend_lower_drag(slot, step, value);
                    }
                });
                PressKind::Lower(now.0, now.1)
            }
            PressKind::RowEnd => {
                self.with_model(cx, |d| d.extend_row_end_drag(slot, tick));
                PressKind::RowEnd
            }
        };
        self.step_editor.press = Some(Press { at, kind, ..press });
        cx.notify();
    }

    /// The button came up at `at`, which the last move may not have reached.
    pub(super) fn step_released(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let moved = self.step_editor.press.is_some_and(|p| p.at != at);
        if moved {
            self.step_moved(at, true, cx);
        }
        self.step_let_go(cx);
    }

    /// The drag ends and is one undo step.
    fn step_let_go(&mut self, cx: &mut Context<Self>) {
        if self.step_press_lost(cx) {
            self.step_end_press(cx);
        } else if self.step_editor.press.take().is_some() {
            self.with_model(cx, DocumentModel::end_step_gesture);
            cx.notify();
        }
    }

    /// Drops the press; the row is as it was. Whether there was one.
    pub(crate) fn step_end_press(&mut self, cx: &mut Context<Self>) -> bool {
        let pressed = self.step_editor.press.take().is_some();
        if pressed {
            self.with_model(cx, DocumentModel::cancel_step_gesture);
            cx.notify();
        }
        pressed
    }

    /// The window closes: so does the press.
    pub(crate) fn step_closing(view: &mut StepEditorPane, d: &mut DocumentModel) {
        if view.press.take().is_some() {
            d.cancel_step_gesture();
        }
    }

    /// After a draw without the editor: one that left its pane drops its
    /// press and its menu and gives the keyboard back.
    pub(crate) fn step_detach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.step_editor.detach_pending) {
            self.step_editor.shown_row = None;
            self.step_editor.followed = None;
            self.step_editor.laid.set(None);
            self.step_hidden(window, cx);
        }
    }

    /// While drawing an editor that is mounted but out of sight: it keeps
    /// no press, no menu and no keyboard.
    pub(crate) fn step_hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.step_end_press(cx);
        self.step_editor.menu = None;
        if self.step_editor.focus.is_focused(window) {
            cx.defer_in(window, |this, window, cx| {
                if this.step_editor.focus.is_focused(window) {
                    window.focus(&this.focus_handle(cx), cx);
                }
            });
        }
    }

    /// While drawing `state`: a press or a menu whose row no longer shows
    /// goes, a row that was just selected is brought into view, and while
    /// playing with Follow on the bar shown changes with the playhead's,
    /// except under a press.
    pub(crate) fn step_follow(&mut self, state: &StepEditorState, cx: &mut Context<Self>) {
        if self.step_press_lost(cx) {
            self.step_end_press(cx);
        }
        let view = &mut self.step_editor;
        let Some(f) = &state.frame else {
            view.menu = None;
            return;
        };
        let here = |m: &StepMenu| m.region == f.view.region && f.rows.iter().any(|r| r.id == m.row);
        view.menu = view.menu.filter(here);
        let shown = (f.view.region, f.view.row);
        let fit = Fit::of(view.area.get(), f.rows.len());
        if view.shown_row != Some(shown) && view.laid.get() == Some(fit) {
            // In the scrolled content; the ruler covers its height of it.
            let first = view.above(&fit) + RULER_HEIGHT;
            let ruler = if fit.ruler { RULER_HEIGHT } else { 0. };
            let same = view.shown_row.is_some_and(|(region, _)| region == shown.0);
            view.shown_row = Some(shown);
            let at = f.rows.iter().position(|r| r.selected).unwrap_or(0) as f32;
            let top = first + at * ROW_HEIGHT;
            let high = f32::from(view.scroll.bounds().size.height);
            let was = -f32::from(view.scroll.offset().y);
            // A pattern that opens starts at its rows.
            let from = if same { was } else { first - ruler };
            let to = from.max(top + ROW_HEIGHT - high).min(top - ruler);
            let to = to.min(f32::from(view.scroll.max_offset().y)).max(0.);
            if to != was {
                view.scroll.set_offset(point(px(0.), px(-to)));
            }
        }
        if view.press.is_none() && view.followed != state.follows {
            view.followed = state.follows;
            if let Some(bar) = state.follows.filter(|b| *b != f.bar.index) {
                let (slot, weak) = (view.slot, cx.entity().downgrade());
                cx.defer(move |cx| {
                    weak.update(cx, |this, cx| {
                        this.with_model(cx, |d| d.show_step_bar(slot, bar));
                    })
                    .ok();
                });
            }
        }
    }
}
