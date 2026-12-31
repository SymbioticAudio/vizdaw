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

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, Corners, CursorStyle, DispatchPhase, ElementId,
    FocusHandle, Focusable as _, FontWeight, HighlightStyle, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Role, ScrollHandle, ShapedLine, SharedString,
    Stateful, StatefulInteractiveElement, Styled, StyledText, TextAlign, TextRun, Toggled, Window,
    anchored, canvas, deferred, div, fill, point, prelude::FluentBuilder, px, quad, rgb, size,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::drum_grid::MAX_TREE_ITEMS;
use vizdaw_app::editor::DetailSlot;
use vizdaw_app::step_editor::{
    self as model, Cell as Step, LowerLane, RowChange, RowFrame, RowInk, StepFrame, StepOffer,
};
use vizdaw_app::theme::Theme;
use vizdaw_app::transport::{ReadoutBox, TransportModel};
use vizdaw_ffi::pattern::StepSizeRow;

use crate::appearance::{ThemedCorners as _, contrast, corner, current};
use crate::arrangement::colors::paint;
use crate::arrangement::{menu_list, menu_separator};
use crate::icons::{self, Face, steps as signs};
use crate::legend::cased;
use crate::list_editor::{Entry, bar_menu};
use crate::menus::RunCommand;
use crate::plugin_windows::{heading, lcd};
use crate::popup_list::{self, popup_anchor};
use crate::registry::{ChildRecorder, RegistryScope};
use crate::sheet_host::with_help;
use crate::shell::DocumentWindow;
use crate::transport_bar::colors as bar_colors;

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

// ---- Colours ----

/// Whether `colour` shows on the steps' ground.
fn shows(colour: u32) -> bool {
    contrast(colour, current().readout.background.rgb) >= 3.
}

/// A row's colour. A drifting row has the pan colour, or the teal of the
/// swatches where that one does not show; EG13's is the mockup's own.
pub fn ink(row: RowInk) -> u32 {
    let t = current();
    match row {
        RowInk::Bar => t.readout.text.rgb,
        RowInk::Triplet => t.control.send.rgb,
        RowInk::Drifting if shows(t.control.pan.rgb) || t.id == "eg13" => t.control.pan.rgb,
        RowInk::Drifting => t.swatch.teal.rgb,
    }
}

/// The dashes round a step of a later pass: the row's colour, or the
/// steps' own light where that does not show.
pub fn dashes(ink: u32) -> u32 {
    if shows(ink) {
        ink
    } else {
        current().readout.text.rgb
    }
}

/// The line round the selected step: the theme's focus ring, or the
/// steps' own light where that ring does not show on their ground.
pub fn selected_line() -> u32 {
    let t = current();
    if shows(t.surface.focus_ring.rgb) {
        t.surface.focus_ring.rgb
    } else {
        t.readout.text.rgb
    }
}

/// Every text the editor draws: its ink and what it stands on.
pub fn text_pairs() -> Vec<(&'static str, u32, u32)> {
    let t = current();
    let (lit, back) = (t.readout.text.rgb, t.readout.background.rgb);
    let shown = crate::appearance::composite(lit, SHOWN_BAR, back);
    let text = t.text.primary.rgb;
    vec![
        ("a display", lit, back),
        ("a button that is on", back, lit),
        ("the shown bar's number", lit, shown),
        ("the header", text, t.surface.window.rgb),
        ("a row's head", text, t.surface.panel.rgb),
        ("the selected row's head", text, t.surface.raised.rgb),
    ]
}

/// The shown bar's shade in the overview.
const SHOWN_BAR: f32 = 0.16;

fn ink_at(rgb_value: u32, alpha: f32) -> Hsla {
    Hsla::from(rgb(rgb_value)).opacity(alpha)
}

// ---- What the last frame drew ----

/// How a step is drawn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    /// It has a ground of its own.
    pub ground: bool,
    /// Its outline is dashed: a later pass.
    pub dashed: bool,
    /// It goes on over the left or right edge of the bar shown: open there.
    pub open: (bool, bool),
    /// One bar for each hit.
    pub hits: Vec<Bounds<Pixels>>,
    /// The hits are outlines only: muted.
    pub hollow: bool,
    /// It sounds now.
    pub ring: bool,
    pub selected: bool,
}

/// A step as drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnCell {
    pub row: u64,
    pub step: u32,
    pub start: i64,
    pub end: i64,
    pub bounds: Bounds<Pixels>,
    pub look: Look,
    ink: u32,
    on_beat: bool,
}

/// The steps as drawn.
#[derive(Debug, Clone, Default)]
pub struct Drawn {
    pub cells: Vec<DrawnCell>,
    /// The line at the transport's tick, over every row.
    pub playhead: Option<Bounds<Pixels>>,
    /// The rows' IDs from the top.
    rows: Vec<u64>,
    /// The rows' ends that show: the row and its line.
    ends: Vec<(usize, Bounds<Pixels>)>,
    span: Span,
    top: f32,
}

/// A time on the screen: `start..end` over `w` points from `x`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Span {
    start: i64,
    end: i64,
    x: f32,
    w: f32,
}

impl Span {
    fn x(&self, tick: f64) -> f32 {
        let part = (tick - self.start as f64) / (self.end - self.start).max(1) as f64;
        self.x + part as f32 * self.w
    }

    fn tick(&self, x: Pixels) -> i64 {
        let part = f64::from((f32::from(x) - self.x) / self.w.max(1.));
        self.start + (part * (self.end - self.start) as f64).floor() as i64
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.))))
}

/// The steps of `f` on `bounds`, a row each [`ROW_HEIGHT`].
fn lay_out(f: &StepFrame, bounds: Bounds<Pixels>, playhead: Option<f64>, playing: bool) -> Drawn {
    let (left, top) = (f32::from(bounds.left()), f32::from(bounds.top()));
    let span = Span {
        start: f.bar.start,
        end: f.bar.end,
        x: left,
        w: (f32::from(bounds.size.width) - SPARE).max(1.),
    };
    let places: HashMap<u64, usize> = f.rows.iter().zip(0..).map(|(r, i)| (r.id, i)).collect();
    let cell = |c: &Step| -> Option<DrawnCell> {
        let at = *places.get(&c.row)?;
        let row = f.rows.get(at)?;
        let (from, to) = (span.x(c.start as f64), span.x(c.end as f64));
        let whole = (span.x(c.whole_start as f64), span.x(c.whole_end as f64));
        let open = (c.whole_start < c.start, c.end < c.whole_end);
        let inset = ((whole.1 - whole.0) / 6.).min(2.);
        let side = |open: bool| if open { 0. } else { inset };
        let (x, w) = (from + side(open.0), to - from - side(open.0) - side(open.1));
        let y = top + at as f32 * ROW_HEIGHT + 1. + 4.;
        let h = ROW_HEIGHT - 1. - 8.;
        let whole = (whole.0 + inset, whole.1 - inset);
        let sounds = playhead.is_some_and(|t| c.start as f64 <= t && t < c.end as f64);
        let muted = row.muted || f.muted;
        let on = c.velocity > 0;
        Some(DrawnCell {
            row: c.row,
            step: c.step,
            start: c.start,
            end: c.end,
            bounds: rect(x, y, w, h),
            look: Look {
                ground: !c.later_pass,
                dashed: c.later_pass,
                hits: if on {
                    hits(c, rect(x, y, w, h), whole)
                } else {
                    vec![]
                },
                open,
                hollow: muted && on,
                ring: playing && sounds && on && !muted,
                selected: row.selected && c.step == f.view.step,
            },
            ink: ink(row.ink),
            on_beat: f.bar.beats.contains(&c.whole_start),
        })
    };
    let ends = f.rows.iter().enumerate().filter_map(|(i, r)| {
        let end = r.end?;
        // One at the bar's end stands clear of the last step.
        let past = if end == f.bar.end { 4. } else { 0. };
        let y = top + i as f32 * ROW_HEIGHT + 2.;
        let x = span.x(end as f64) + past - 2.;
        Some((i, rect(x, y, 3., ROW_HEIGHT - 3.)))
    });
    let line = playhead
        .filter(|t| (f.bar.start as f64..f.bar.end as f64).contains(t))
        .map(|t| rect(span.x(t) - 1., top, 2., f32::from(bounds.size.height)));
    Drawn {
        cells: f.cells.iter().filter_map(cell).collect(),
        playhead: line,
        rows: f.rows.iter().map(|r| r.id).collect(),
        ends: ends.collect(),
        span,
        top,
    }
}

/// A bar for each hit of `c`, as high as its velocity. They divide the
/// `whole` step, from its left to its right; what of them is in the part
/// shown, `b`, is drawn.
fn hits(c: &Step, b: Bounds<Pixels>, whole: (f32, f32)) -> Vec<Bounds<Pixels>> {
    let n = f32::from(c.repeats.max(1));
    let (w, h) = (whole.1 - whole.0, f32::from(b.size.height));
    let gap = (w / (3. * n)).min(2.);
    let one = (w - (n - 1.) * gap) / n;
    let high = h * (0.25 + 0.75 * f32::from(c.velocity) / 127.);
    let y = f32::from(b.bottom()) - high;
    let (left, right) = (f32::from(b.left()), f32::from(b.right()));
    (0..c.repeats.max(1))
        .filter_map(|i| {
            let x = whole.0 + f32::from(i) * (one + gap);
            let (from, to) = (x.max(left), (x + one).min(right));
            (from < to).then(|| rect(from, y, to - from, high))
        })
        .collect()
}

/// A hit in the overview.
#[derive(Debug, Clone, Copy)]
struct Mark {
    bounds: Bounds<Pixels>,
    ink: u32,
    alpha: f32,
}

/// The overview's marks, kept while nothing they are made from changes.
#[derive(Default)]
struct Marks {
    /// The hits they show (kept, so that its address stays its own), where,
    /// and in which colours.
    of: Option<(model::Overview, Bounds<Pixels>, Vec<u32>)>,
    marks: Rc<Vec<Mark>>,
}

impl Marks {
    /// At most one mark on a point, the loudest hit's. A muted row's hits
    /// are left out, as in the arrangement.
    fn on(&mut self, f: &StepFrame, span: Span, bounds: Bounds<Pixels>) -> Rc<Vec<Mark>> {
        let inks: Vec<u32> = f.rows.iter().map(|r| ink(r.ink)).collect();
        let same = self.of.as_ref().is_some_and(|(o, b, i)| {
            std::sync::Arc::ptr_eq(&o.hits, &f.overview.hits)
                && (o.start, o.end) == (f.overview.start, f.overview.end)
                && *b == bounds
                && *i == inks
        });
        if same {
            return self.marks.clone();
        }
        let high = (56. / inks.len().max(1) as f32).min(10.);
        let body = if high > 4. { high - 3. } else { high };
        // By place, so that marks that overlap always lie the same way.
        let mut found: BTreeMap<(i32, i32), (u8, Mark)> = BTreeMap::new();
        for h in f.overview.hits.iter().filter(|h| !h.muted) {
            let x = span.x(h.tick as f64) + 1.;
            let y = f32::from(bounds.top()) + 20. + h.row as f32 * high;
            let w = (span.x((h.tick + h.length) as f64) - x).max(3.);
            let mark = Mark {
                bounds: rect(x, y, w, body.max(1.)),
                ink: inks.get(h.row as usize).copied().unwrap_or_default(),
                alpha: (0.45 + f32::from(h.velocity) / 231.).min(1.),
            };
            let at = (y.floor() as i32, x.floor() as i32);
            let slot = found.entry(at).or_insert((h.velocity, mark));
            if h.velocity > slot.0 {
                *slot = (h.velocity, mark);
            }
        }
        self.marks = Rc::new(found.into_values().map(|(_, m)| m).collect());
        self.of = Some((f.overview.clone(), bounds, inks));
        self.marks.clone()
    }
}

// ---- The view ----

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

/// What the pointer holds, on the pattern, row and bar it was pressed on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Press {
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

/// Which parts stand still above and below the rows; the others scroll with
/// them, in the same order.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    ruler: bool,
    header: bool,
    overview: bool,
    /// The lower lane and the bottom bar.
    below: bool,
    /// The heads' width.
    head: f32,
    narrow: bool,
}

impl Fit {
    fn of(area: Bounds<Pixels>, rows: usize) -> Fit {
        let (mut w, mut h) = (f32::from(area.size.width), f32::from(area.size.height));
        if w <= 0. || h <= 0. {
            // Not measured yet: the first frame draws all of it.
            (w, h) = (2_000., 2_000.);
        }
        let w = w - 2. * GAP;
        let narrow = w < WIDE;
        // Two rows show whatever else does.
        let ruler = h - 2. * GAP >= RULER_HEIGHT + ROW_HEIGHT;
        let mut left = h - 2. * GAP - RULER_HEIGHT - rows.min(2) as f32 * ROW_HEIGHT;
        let mut takes = |height: f32| {
            let fits = left >= height + GAP;
            if fits {
                left -= height + GAP;
            }
            fits
        };
        // Stacked, or on more lines, in a narrow one.
        let more = if narrow { 40. } else { 0. };
        Fit {
            ruler,
            header: takes(HEADER_HEIGHT + more),
            overview: takes(OVERVIEW_HEIGHT + 2. * more),
            below: takes(LANE_HEIGHT + GAP + BAR_HEIGHT + 6. * more),
            head: if narrow {
                (w * 0.42).clamp(96., 150.)
            } else {
                HEAD_WIDTH
            },
            narrow,
        }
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

/// One draw of a pattern.
struct Draw<'a, 'b> {
    view: &'a StepEditorPane,
    state: &'a StepEditorState,
    f: Rc<StepFrame>,
    t: &'static Theme,
    fit: Fit,
    window: &'a Window,
    cx: &'a mut Context<'b, DocumentWindow>,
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

    fn header(&mut self, scope: &mut RegistryScope) -> AnyElement {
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

    fn overview(&mut self, scope: &mut RegistryScope) -> AnyElement {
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

    fn ruler(&mut self, scope: &mut RegistryScope) -> AnyElement {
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
    fn rows(&mut self, scope: &mut RegistryScope, menus: &mut RegistryScope) -> AnyElement {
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

    fn lane(&mut self, scope: &mut RegistryScope) -> AnyElement {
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

    fn bar(&mut self, scope: &mut RegistryScope) -> AnyElement {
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
    fn row_menu(&mut self, menus: &mut RegistryScope) -> Vec<AnyElement> {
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

// ---- Painting ----

fn strong() -> HighlightStyle {
    HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    }
}

/// `text` in the displays' face.
fn mono(text: &str, points: f32, colour: u32, window: &Window) -> ShapedLine {
    let mut font = gpui::font(crate::fonts::MONO);
    font.weight = FontWeight::BOLD;
    let run = TextRun {
        len: text.len(),
        font,
        color: rgb(colour).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = SharedString::from(text.to_owned());
    window
        .text_system()
        .shape_line(text, px(points), &[run], None)
}

fn put_line(line: &ShapedLine, at: Point<Pixels>, high: f32, window: &mut Window, cx: &mut App) {
    line.paint(at, px(high), TextAlign::Left, None, window, cx)
        .ok();
}

/// An outline of `b`, `width` thick inside it.
fn outline(
    b: Bounds<Pixels>,
    r: f32,
    width: f32,
    colour: Hsla,
    style: BorderStyle,
) -> gpui::PaintQuad {
    quad(
        b,
        Corners::all(px(corner(r))),
        gpui::transparent_black(),
        px(width),
        colour,
        style,
    )
}

/// `line` without its left or right side where the step goes on.
fn open_side(mut line: gpui::PaintQuad, open: (bool, bool)) -> gpui::PaintQuad {
    if open.0 {
        line.border_widths.left = px(0.);
        (line.corner_radii.top_left, line.corner_radii.bottom_left) = (px(0.), px(0.));
    }
    if open.1 {
        line.border_widths.right = px(0.);
        (line.corner_radii.top_right, line.corner_radii.bottom_right) = (px(0.), px(0.));
    }
    line
}

/// A triangle in the upper left corner at `at`, `side` long.
fn paint_corner(at: Point<Pixels>, side: f32, colour: Hsla, window: &mut Window) {
    let mut path = gpui::PathBuilder::fill();
    path.move_to(at);
    path.line_to(at + point(px(side), px(0.)));
    path.line_to(at + point(px(0.), px(side)));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

/// The lines of the bar's beats but its first.
fn beat_lines(f: &StepFrame, span: Span, bounds: Bounds<Pixels>, window: &mut Window) {
    let line = ink_at(current().readout.text.rgb, 0.28);
    for t in f.bar.beats.iter().filter(|t| **t > f.bar.start) {
        let x = span.x(*t as f64);
        let high = f32::from(bounds.size.height);
        window.paint_quad(fill(rect(x, f32::from(bounds.top()), 1., high), line));
    }
}

/// Where a press takes a row's end.
fn grip(line: Bounds<Pixels>) -> Bounds<Pixels> {
    line.extend(gpui::Edges {
        left: px(GRIP - 1.5),
        right: px(GRIP - 1.5),
        ..gpui::Edges::default()
    })
}

fn record_steps(f: &StepFrame, d: &Drawn, recorder: &mut ChildRecorder) {
    for (c, step) in d.cells.iter().zip(&f.cells).take(MAX_TREE_ITEMS) {
        let state = match (step.velocity > 0, c.look.hollow) {
            (false, _) => "off",
            (true, true) => "muted",
            (true, false) => "on",
        };
        recorder.record_value("gridcell", &step.name, c.bounds, c.look.selected, state);
    }
    for (i, b) in &d.ends {
        if let Some(r) = f.rows.get(*i) {
            let steps = format!("{} steps", r.steps);
            let name = format!("End of {}", r.name);
            recorder.record_value("splitter", &name, grip(*b), false, &steps);
        }
    }
}

fn paint_steps(f: &StepFrame, d: &Drawn, bounds: Bounds<Pixels>, window: &mut Window) {
    let t = current();
    let (lit, back) = (t.readout.text.rgb, t.readout.background.rgb);
    let (left, top) = (f32::from(bounds.left()), f32::from(bounds.top()));
    beat_lines(f, d.span, bounds, window);
    for i in 0..f.rows.len() {
        let y = top + i as f32 * ROW_HEIGHT;
        let line = rect(left, y, f32::from(bounds.size.width), 1.);
        window.paint_quad(fill(line, paint(t.surface.panel)));
        window.paint_quad(fill(line, ink_at(t.text.primary.rgb, 0.18)));
    }
    let mask = window.content_mask().bounds;
    let seen = |c: &&DrawnCell| c.bounds.bottom() >= mask.top() && c.bounds.top() <= mask.bottom();
    for c in d.cells.iter().filter(seen) {
        let r = CORNER.min(f32::from(c.bounds.size.width) / 3.);
        // Square where the step goes on.
        let round = |open: bool| px(if open { 0. } else { corner(r) });
        let corners = Corners {
            top_left: round(c.look.open.0),
            bottom_left: round(c.look.open.0),
            top_right: round(c.look.open.1),
            bottom_right: round(c.look.open.1),
        };
        if c.look.ground {
            let shade = if c.on_beat { 0.24 } else { 0.13 };
            let ground = fill(c.bounds, rgb(back)).corner_radii(corners);
            window.paint_quad(ground);
            let shade = fill(c.bounds, ink_at(c.ink, shade)).corner_radii(corners);
            window.paint_quad(shade);
        }
        paint_hits(
            &c.look.hits,
            corners,
            c.ink,
            c.look.hollow,
            c.look.dashed,
            window,
        );
        if c.look.dashed {
            let line = rgb(dashes(c.ink)).into();
            window.paint_quad(open_side(
                outline(c.bounds, r, 1., line, BorderStyle::Dashed),
                c.look.open,
            ));
        }
        if c.look.selected {
            let b = c.bounds.dilate(px(2.));
            let line = rgb(selected_line()).into();
            window.paint_quad(open_side(
                outline(b, r + 2., 2., line, BorderStyle::Solid),
                c.look.open,
            ));
            // A filled corner, which the ring of a sounding step has not.
            let side = (f32::from(c.bounds.size.width) / 2.).min(9.);
            paint_corner(c.bounds.origin, side, rgb(back).into(), window);
            paint_corner(c.bounds.origin, side - 2., line, window);
        }
        if c.look.ring {
            let b = c.bounds.dilate(px(3.));
            let line = rgb(lit).into();
            window.paint_quad(open_side(
                outline(b, r + 3., 2., line, BorderStyle::Solid),
                c.look.open,
            ));
        }
    }
    for (i, b) in &d.ends {
        if let Some(r) = f.rows.get(*i) {
            window.paint_quad(fill(*b, rgb(ink(r.ink))).corner_radii(px(corner(1.))));
        }
    }
    if let Some(b) = d.playhead {
        let edge = Bounds::new(
            b.origin - point(px(2.), px(0.)),
            b.size + size(px(4.), px(0.)),
        );
        window.paint_quad(fill(edge, rgb(back)));
        window.paint_quad(fill(b, rgb(lit)));
    }
}

/// Hits as bodies, fainter in a later pass, or as outlines when muted; the
/// first and the last end in the cell's own corners.
fn paint_hits(
    hits: &[Bounds<Pixels>],
    cell: Corners<Pixels>,
    ink: u32,
    hollow: bool,
    later: bool,
    window: &mut Window,
) {
    let last = hits.len().saturating_sub(1);
    for (i, b) in hits.iter().enumerate() {
        let small = 1_f32.min(f32::from(b.size.width) / 3.);
        let foot = |ends: bool, r: Pixels| if ends { r } else { px(corner(small)) };
        let corners = Corners {
            top_left: px(corner(small)),
            top_right: px(corner(small)),
            bottom_left: foot(i == 0, cell.bottom_left),
            bottom_right: foot(i == last, cell.bottom_right),
        };
        window.paint_quad(if hollow {
            let mut line = outline(*b, small, 1., rgb(ink).into(), BorderStyle::Solid);
            line.corner_radii = corners;
            line
        } else {
            let alpha = if later { 0.62 } else { 1. };
            fill(*b, ink_at(ink, alpha)).corner_radii(corners)
        });
    }
}

fn paint_overview(
    f: &StepFrame,
    span: Span,
    marks: &[Mark],
    playhead: Option<f64>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let lit = current().readout.text.rgb;
    let (top, high) = (f32::from(bounds.top()), f32::from(bounds.size.height));
    let (from, to) = (span.x(f.bar.start as f64), span.x(f.bar.end as f64));
    window.paint_quad(fill(
        rect(from, top, to - from, high),
        ink_at(lit, SHOWN_BAR),
    ));
    let mut clear = f32::MIN;
    for b in &f.overview.bars {
        let x = span.x(b.start as f64);
        window.paint_quad(fill(rect(x, top, 1., high), ink_at(lit, 0.3)));
        let line = mono(&b.number.to_string(), 11., lit, window);
        let end = x + 6. + f32::from(line.width);
        if x >= clear && end <= f32::from(bounds.right()) {
            put_line(&line, point(px(x + 6.), px(top + 3.)), 14., window, cx);
            clear = end + 2.;
        }
    }
    for m in marks {
        window.paint_quad(fill(m.bounds, ink_at(m.ink, m.alpha)));
    }
    for t in &f.overview.meets {
        let x = span.x(*t as f64);
        window.paint_quad(fill(rect(x - 1., top, 2., high), rgb(lit)));
        let mut arrow = gpui::PathBuilder::fill();
        arrow.move_to(point(px(x - 7.), px(top + high)));
        arrow.line_to(point(px(x + 7.), px(top + high)));
        arrow.line_to(point(px(x), px(top + high - 8.)));
        arrow.close();
        if let Ok(arrow) = arrow.build() {
            window.paint_path(arrow, rgb(lit));
        }
    }
    let inside = f.overview.start as f64..f.overview.end as f64;
    if let Some(t) = playhead.filter(|t| inside.contains(t)) {
        window.paint_quad(fill(rect(span.x(t), top, 2., high - 12.), rgb(lit)));
    }
}

fn paint_lane(
    f: &StepFrame,
    span: Span,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let lit = current().readout.text.rgb;
    beat_lines(f, span, bounds, window);
    let Some(row) = f.rows.iter().find(|r| r.selected) else {
        return;
    };
    let ink = ink(row.ink);
    for b in &f.lower.bars {
        let (from, to) = (span.x(b.start as f64), span.x(b.end as f64));
        let (w, h) = ((to - from - 2.).clamp(1., 10.), b.height as f32 * LANE_BAR);
        let middle = (from + to) / 2.;
        let y = f32::from(bounds.bottom()) - LANE_FOOT - h;
        let body = rect(middle - w / 2., y, w, h);
        paint_hits(
            &[body],
            Corners::all(px(corner(1.))),
            ink,
            row.muted || f.muted,
            b.later_pass,
            window,
        );
        if b.later_pass {
            let line = rgb(dashes(ink)).into();
            window.paint_quad(outline(body, 1., 1., line, BorderStyle::Dashed));
        }
        let line = mono(&b.label, 10., lit, window);
        if f32::from(line.width) + 2. <= to - from {
            let at = point(px(middle) - line.width / 2., px(y - 15.));
            put_line(&line, at, 12., window, cx);
        }
    }
}

// ---- Presses and commands ----

impl DocumentWindow {
    /// This window's Step Editor.
    pub fn step_editor(&self) -> &StepEditorPane {
        &self.step_editor
    }

    /// Runs `id` on what this editor has selected.
    fn step_command(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let slot = self.step_editor.slot;
        self.with_model(cx, |d| d.step_editor_used(slot));
        self.run_command(&RunCommand::new(id), window, cx);
    }

    /// Runs `id` on row `row` of pattern `region`, which it selects.
    fn step_row_command(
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

    fn step_pressed_row(&mut self, row: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.step_took_press(window, cx);
        let slot = self.step_editor.slot;
        self.with_model(cx, |d| d.select_step_row(slot, row, None));
    }

    /// A click in the overview shows the bar there.
    fn step_show_bar(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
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
    fn step_press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    fn step_lane_press(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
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
    fn step_moved(&mut self, at: Point<Pixels>, held: bool, cx: &mut Context<Self>) {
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
    fn step_released(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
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
