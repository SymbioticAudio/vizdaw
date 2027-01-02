//! The Step Editor (step sequencer design, "What you see"; its mockup): a
//! header, the whole pattern small, the rows with their steps to scale in
//! time, the selected row's velocity or repeats, and a bottom bar. What it
//! shows is `vizdaw_app::step_editor`'s [`StepFrame`]; this draws it in the
//! current theme and passes presses and commands on.
//!
//! No state rests on colour. A step that is on has a body as high as its
//! velocity, a repeated one a bar for each hit, a step over the bar line no
//! side there, a later pass a dashed outline and no ground, a muted hit an
//! outline and no body, the step that sounds a ring, and the selected one a
//! line round it and a filled corner.
//!
//! The rows scroll under their ruler. In a pane too low for everything,
//! what does not fit keeps its place in the order and scrolls with them,
//! and a scroll bar shows that there is more. In a narrow one a row's head
//! keeps its name and mute, and its menu (a secondary click) has the rest.

mod controls;
mod layout;
mod painting;
mod presses;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Role, ScrollHandle, StatefulInteractiveElement, Styled, Window, canvas, div, px,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::editor::DetailSlot;
use vizdaw_app::step_editor::{self as model, StepFrame, StepOffer};
use vizdaw_app::theme::Theme;
use vizdaw_app::transport::{ReadoutBox, TransportModel};

use crate::appearance::current;
use crate::arrangement::colors::paint;
use crate::icons::{self, steps as signs};
use crate::legend::cased;
use crate::plugin_windows::lcd;
use crate::popup_list;
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;

use controls::Draw;
use layout::{Fit, Marks, Span};
use presses::Press;

pub use layout::{Drawn, DrawnCell, Look};
pub use painting::{dashes, ink, selected_line, text_pairs};

/// The editor's parts in the tree.
pub const GROUP: &str = "Step Editor";
pub const HEADER: &str = "Pattern";
pub const OVERVIEW: &str = "Pattern in the Song";
pub const ROWS: &str = "Rows";
pub const STEPS: &str = "Steps";
pub const LANE: &str = "Velocity and Repeats";

/// The space between the parts and round them.
const GAP: f32 = 8.;
const CORNER: f32 = 3.;
const HEADER_HEIGHT: f32 = 26.;
const OVERVIEW_HEIGHT: f32 = 84.;
const RULER_HEIGHT: f32 = 22.;
/// A row and the line over it.
const ROW_HEIGHT: f32 = 42.;
const LANE_HEIGHT: f32 = 92.;
const BAR_HEIGHT: f32 = 69.;
/// A row's head, and the left of the overview and the lane.
const HEAD_WIDTH: f32 = 320.;
/// Under this width the heads are narrow.
const WIDE: f32 = 700.;
/// Room at the right of the bar for the ends of rows that fill it.
const SPARE: f32 = 16.;
/// How near a press takes a row's end.
const GRIP: f32 = 4.;
/// The lane's highest bar, over this much ground.
const LANE_BAR: f32 = 64.;
const LANE_FOOT: f32 = 6.;

/// The open menu, of row `row` in pattern `region`: the pieces of a split
/// pattern share their rows' IDs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StepMenu {
    region: u64,
    row: u64,
    kind: MenuKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum MenuKind {
    /// The step sizes.
    Size,
    /// The row's own menu, where it was pressed.
    Row(Point<Pixels>),
}

/// One Step Editor's view state, owned by its window. What is selected is
/// the model's.
pub struct StepEditorPane {
    pub(crate) slot: DetailSlot,
    pub(crate) focus: FocusHandle,
    scroll: ScrollHandle,
    pub(crate) menu: Option<StepMenu>,
    press: Option<Press>,
    /// The editor's bounds at the last draw (zero before the first).
    area: Rc<Cell<Bounds<Pixels>>>,
    /// The parts of the last draw.
    laid: Cell<Option<Fit>>,
    lane: Rc<Cell<(Bounds<Pixels>, Span)>>,
    song: Rc<Cell<Span>>,
    drawn: Rc<RefCell<Drawn>>,
    marks: Rc<RefCell<Marks>>,
    /// The theme last drawn in.
    theme: Rc<Cell<Option<&'static Theme>>>,
    mounted: bool,
    /// It left its pane since the last draw.
    detach_pending: bool,
    /// The region and row last brought into view.
    shown_row: Option<(u64, u64)>,
    /// The playhead's bar last shown while playing.
    followed: Option<i64>,
}

impl StepEditorPane {
    pub fn new(slot: DetailSlot, cx: &mut Context<DocumentWindow>) -> Self {
        StepEditorPane {
            slot,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            menu: None,
            press: None,
            area: Rc::default(),
            laid: Cell::default(),
            lane: Rc::default(),
            song: Rc::default(),
            drawn: Rc::default(),
            marks: Rc::default(),
            theme: Rc::default(),
            mounted: false,
            detach_pending: false,
            shown_row: None,
            followed: None,
        }
    }

    /// The steps the last frame drew.
    pub fn drawn(&self) -> Drawn {
        self.drawn.borrow().clone()
    }

    /// Where the last frame drew a hit in the overview.
    pub fn overview_marks(&self) -> Vec<Bounds<Pixels>> {
        let marks = self.marks.borrow();
        marks.marks.iter().map(|m| m.bounds).collect()
    }

    /// The theme of the last frame.
    pub fn theme_drawn(&self) -> Option<String> {
        self.theme.get().map(|t| t.id.clone())
    }

    /// Closes its menu; false when none was open.
    pub(crate) fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    /// How far down the scrolled content the rows' ruler is: under what
    /// scrolls above them.
    fn above(&self, fit: &Fit) -> f32 {
        let at = usize::from(!fit.header) + usize::from(!fit.overview);
        let block = self.scroll.bounds_for_item(at);
        block.map_or(0., |b| f32::from(b.top() - self.scroll.bounds().top()))
    }

    /// Before drawing: whether the editor shows. Leaving the pane sets a
    /// detach the window acts on.
    pub(crate) fn prepare(&mut self, d: &DocumentModel) -> bool {
        let shows = d.step_showing_in(self.slot);
        self.detach_pending |= self.mounted && !shows;
        self.mounted = shows;
        shows
    }
}

/// What the editor draws of the document this frame.
pub struct StepEditorState {
    frame: Option<Rc<StepFrame>>,
    offer: Option<StepOffer>,
    /// "96.0 BPM".
    tempo: Option<String>,
    /// The transport's tick, on the pattern's sequence.
    playhead: Option<f64>,
    playing: bool,
    /// The playhead's bar of the pattern, while playing with Follow on.
    follows: Option<i64>,
}

impl StepEditorState {
    pub fn of(
        doc: &DocumentModel,
        slot: DetailSlot,
        transport: Option<&TransportModel>,
        now: Instant,
    ) -> Option<Self> {
        let seq = doc.detail_in(slot).filter(|_| doc.step_showing_in(slot))?;
        let seq = seq.target.seq();
        let here = transport.filter(|t| t.state().seq == Some(seq));
        let playhead = here.map(|t| match t.clock().last() {
            Some(_) => t.clock().tick_at(now),
            None => t.state().tick,
        });
        let playing = here.is_some_and(|t| t.state().playing);
        // Once another sequence plays, the readout is that one's.
        let other = |t: &&TransportModel| t.state().seq.is_none_or(|s| s == seq);
        let tempo = transport.filter(other).and_then(|t| {
            // While taps go on, their speed, as the readout has it.
            if let Some(taps) = doc.tap_readout() {
                return Some(format!("{taps} BPM"));
            }
            let bpm = t.readout_of(doc).texts.text(ReadoutBox::Tempo).to_owned();
            // One place, as the header has room for.
            let bpm: f64 = bpm.parse().ok()?;
            Some(format!("{bpm:.1} BPM"))
        });
        Some(StepEditorState {
            frame: model::frame(doc, slot).map(Rc::new),
            offer: model::offer(doc, slot),
            tempo,
            playhead: playhead.map(|t| t as f64),
            playing,
            follows: playhead
                .filter(|_| playing && doc.layout().follow)
                .and_then(|t| doc.step_bar_at(slot, t)),
        })
    }

    /// The playhead moves every frame.
    pub fn playing(&self) -> bool {
        self.playing
    }
}

/// The editor in its own container `scope`.
pub(crate) fn render(
    view: &StepEditorPane,
    state: StepEditorState,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let t = current();
    view.theme.set(Some(t));
    let Some(f) = state.frame.clone() else {
        *view.drawn.borrow_mut() = Drawn::default();
        return offered(view, state.offer, scope, cx);
    };
    let fit = Fit::of(view.area.get(), f.rows.len());
    if view.laid.replace(Some(fit)) != Some(fit) {
        // Where the rows are is known once these parts are laid out.
        cx.defer_in(window, |_, _, cx| cx.notify());
    }
    // Outside the rows' container, so that their scrolling cuts no menu.
    let mut parts = scope.container();
    let mut menus = scope.container();
    let mut d = Draw {
        view,
        state: &state,
        f,
        t,
        fit,
        window,
        cx,
    };
    let header = d.header(&mut parts.container());
    let overview = d.overview(&mut parts.container());
    let ruler = d.ruler(&mut parts.container());
    let mut rows_scope = parts.container();
    let rows = d.rows(&mut rows_scope.container(), &mut menus);
    let lane = d.lane(&mut rows_scope.container());
    let bar = d.bar(&mut rows_scope.container());
    let menu = d.row_menu(&mut menus);

    // The ruler stays over the rows while what is above them scrolls.
    let space = div().flex_none().h(px(RULER_HEIGHT));
    let (in_place, over) = if fit.ruler {
        let down = view.above(&fit) + f32::from(view.scroll.offset().y);
        let over = div()
            .absolute()
            .left_0()
            .top(px(down.max(0.)))
            .w_full()
            .block_mouse_except_scroll()
            .child(ruler);
        (space.into_any_element(), Some(over))
    } else {
        (ruler, None)
    };
    let rows = div()
        .flex()
        .flex_col()
        .flex_none()
        .child(in_place)
        .child(rows)
        .into_any_element();
    let mut above = Vec::new();
    let mut scrolls = Vec::new();
    let mut below = Vec::new();
    if fit.header { &mut above } else { &mut scrolls }.push(header);
    if fit.overview {
        &mut above
    } else {
        &mut scrolls
    }
    .push(overview);
    scrolls.push(rows);
    if fit.below { &mut below } else { &mut scrolls }.extend([lane, bar]);

    let mut recorder = scope.container().children();
    let scroll = view.scroll.clone();
    let scroll_bar = canvas(
        move |bounds, _, _| {
            // In the space beside the parts.
            let beside = bounds.extend(gpui::Edges {
                right: px(GAP - 2.),
                ..gpui::Edges::default()
            });
            let thumb = popup_list::thumb(beside, &scroll);
            if let Some(b) = thumb {
                recorder.record("scrollbar", ROWS, b, true, false);
            }
            thumb
        },
        |_, thumb, window, _| {
            if let Some(b) = thumb {
                popup_list::paint_thumb(b, window);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let scrolled = div()
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .child(
            div()
                .id("step-rows")
                .flex()
                .flex_col()
                .min_h_0()
                .gap(px(GAP))
                .overflow_y_scroll()
                .track_scroll(&view.scroll)
                .children(scrolls),
        )
        .children(over)
        .child(scroll_bar)
        .child(rows_scope.this("group", ROWS, true))
        .child(rows_scope.clip());
    div()
        .id("step-editor")
        .role(Role::Group)
        .aria_label(GROUP)
        .track_focus(&view.focus)
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .px(px(GAP))
        .py(px(if fit.ruler { GAP } else { 2. }))
        .gap(px(GAP))
        .overflow_hidden()
        .bg(paint(t.surface.window))
        .text_color(paint(t.text.primary))
        .text_size(px(13.))
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
            if e.keystroke.key == "escape" && this.step_end_press(cx) {
                cx.stop_propagation();
            }
        }))
        .child(follow_pointer(view, cx))
        .children(above)
        .child(scrolled)
        .children(below)
        .children(menu)
        .child(scope.this("group", GROUP, true))
        .into_any_element()
}

/// Fills the editor: learns its size, and follows a press anywhere in the
/// window.
fn follow_pointer(view: &StepEditorPane, cx: &mut Context<DocumentWindow>) -> impl IntoElement {
    let area = view.area.clone();
    let (relayout, events) = (cx.entity().downgrade(), cx.entity().downgrade());
    canvas(
        move |bounds, _, cx| {
            // Another size fits other parts than were laid out: draw again.
            if area.replace(bounds).size != bounds.size {
                let weak = relayout.clone();
                cx.defer(move |cx| {
                    weak.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        },
        move |_, (), window, _| {
            let moved = events.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    let held = e.pressed_button == Some(MouseButton::Left);
                    moved
                        .update(cx, |this, cx| this.step_moved(e.position, held, cx))
                        .ok();
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                    events
                        .update(cx, |this, cx| this.step_released(e.position, cx))
                        .ok();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The empty editor: what it says, and its button.
fn offered(
    view: &StepEditorPane,
    offer: Option<StepOffer>,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let t = current();
    let el = div()
        .id("step-editor")
        .track_focus(&view.focus)
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .bg(paint(t.surface.window))
        .text_color(paint(t.text.primary));
    let Some(o) = offer else {
        return el
            .child(scope.this("group", GROUP, true))
            .into_any_element();
    };
    let text = |scope: &mut RegistryScope, text: &'static str| {
        div()
            .relative()
            .text_center()
            .child(text)
            .child(scope.control("text", text, true))
    };
    el.child(icons::placeholder(scope, signs::EDITOR, t.text.primary.rgb))
        .child(text(scope, o.title).font_weight(FontWeight::BOLD))
        .child(text(scope, o.text).text_xs())
        .child(
            lcd(12., t)
                .id("step-offer")
                .role(Role::Button)
                .aria_label(o.button)
                .h(px(26.))
                .px(px(9.))
                .cursor_pointer()
                .child(cased(o.button))
                .child(scope.control("button", o.button, true))
                .on_click(cx.listener(|this, _, _, cx| {
                    // On this editor's track, whichever is selected. A
                    // refusal is in the status line.
                    let slot = this.step_editor.slot;
                    this.with_model(cx, |d| model::create_in(slot, d).ok());
                })),
        )
        .child(scope.this("group", GROUP, true))
        .into_any_element()
}
