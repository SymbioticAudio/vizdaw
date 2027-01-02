//! The arrangement canvas beside the track headers (Swift `EditorCanvas`
//! and `ArrangementView`): a 22 px ruler over the grid, row separators,
//! the shown sequence's blocks, the selection's range shaded and the
//! playhead. It records as a `group` "Arrangement" whose children are one
//! `button` per visible block, labelled as Swift labels it for VoiceOver.
//!
//! A click takes the keyboard (so a field edit ends); a ruler click
//! locates, a ruler drag sets the time selection (scrolling near the
//! edges; Escape cancels it). The wheel scrolls (vertically together with
//! the headers) and, with the secondary modifier, zooms about the pointer.
//!
//! Below the ruler a press goes through the tool machine (Swift
//! `ArrangementView.handle`): a click selects a block (⇧ adds), on empty
//! space clears the selection (⇧ keeps it), a double click opens the
//! detail editor on the block, the Eraser deletes the clicked block's
//! events; an Arrow drag moves the block (⌥ copies, onto another row it
//! merges into that track) as one gesture, previewed live and scrolling
//! near the edges; Escape cancels it. With the Arrow (and unless drawn
//! light) an audio region's corners and top edge are its fade, crossfade
//! and gain handles: a drag of one is one undo step, a click selects the
//! region (⌥ on the top edge resets the gain), a double click still opens
//! the block. A right click opens the block's menu. The tool bar above
//! holds the tool picker, Snap and its division menu, and the zoom
//! buttons. The maths and the drag are `vizdaw_app`'s; this canvas only
//! feeds them pointer events.

use crate::appearance::ThemedCorners as _;
use crate::fade_menu::{self, FadeMenu};
use crate::popup_list::{PopupList, popup_anchor, popup_list};
use crate::strip_palette::Bar;
use crate::track_headers::lane_bars;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_model::tempo::TempoMap;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Context, CursorStyle, DispatchPhase,
    ExternalPaths, FocusHandle, Hsla, InteractiveElement, IntoElement, KeyDownEvent, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    ScrollDelta, ScrollEvent, ShapedLine, SharedString, StatefulInteractiveElement, Styled, Task,
    TextAlign, TextRun, Window, anchored, canvas, deferred, div, fill, point, px, quad, rgb, size,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::arrangement::{
    self as model, ArrangeCursor, ArrangementFrame, ArrangementHit, AutoScroll, BlockDragState,
    DisplayRow, EdgeDragState, Geometry, GridKind, LANE_INSET, LaneDragKind, LanePress, LoopBrace,
    LoopPress, MachineEvent, MeterBars, PATTERN_MARK_WIDTH, PageFollow, Phase, RULER_HEIGHT, Rect,
    RowHeights, RulerSelection, TempoDragKind, TimeAxis, ToolMachine, WheelScroll, ZOOM_STEP,
    a11y_label_in, bar_length, grid_lines_in, is_light, label_every, pattern_mark, pattern_sketch,
    region_a11y_label, region_name, sketch,
};
use vizdaw_app::audio_editor::handles;
use vizdaw_app::automation_lane::{
    LanePoint, LaneView, ShapeMenu, curve_path, tempo_map_of, tempo_points,
};
use vizdaw_app::bounce_in_place::{self, TITLE as BOUNCE_IN_PLACE};
use vizdaw_app::drop_import::dropped_files;
use vizdaw_app::editor::{BlockRuleSetting, DetailEditorKind, Division, LightMode, Snap, Tool};
use vizdaw_app::growing_take::{GrowingTake, HeldPiece, TakeView};
use vizdaw_app::list::MapChange;
use vizdaw_app::pattern_hits::LanePatterns;
use vizdaw_app::region_commands::{
    JOIN, JOIN_ID, LOOP, MUTE, OPEN_IN_DRUM_EDITOR, RENAME, SPLIT_AT_PLAYHEAD, UNMUTE, loop_entries,
};
use vizdaw_app::region_handles::{HandleDrag, RegionHandleHit};
use vizdaw_app::region_waves::{RegionWant, Slice, WaveLook, WaveState};
use vizdaw_app::transport::TransportModel;
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{AutomationTargetRow, EventKindRow, EventRow, TempoPointRow};
use vizdaw_ffi::selection::TickRange;
use vizdaw_ffi::{LaneRow, OverviewRows, OverviewStateRow};

use crate::cascade_menu::{CascadeEntry, cascade};
use crate::co_producer_badge::EDGE_LABEL;
use crate::co_producer_mark::{MarkRects, MarkRow, WASH_LABEL, mark_rects};
use crate::icons::{self, Face};
use crate::region_drawing::{RegionDraw, paint_region, paint_waveform, wave_rect};
use crate::registry::{ChildRecorder, RegistryScope};
use crate::shell::DocumentWindow;
use crate::transport_bar::{self, colors as bar_colors};

/// The canvas's tree label (Swift `ArrangementView.accessibilityName`).
pub const GROUP: &str = "Arrangement";

gpui::actions!(arrangement, [DeleteBlocks]);

/// The canvas's key context: Delete and Forward Delete delete the selected
/// regions while it has the keyboard, except Delete during step entry,
/// which is Delete Last Step (`menus::step_bindings`).
pub const CONTEXT: &str = "Arrangement";

/// The canvas's keys (only while it has the keyboard).
pub fn bindings() -> Vec<gpui::KeyBinding> {
    let c = Some(CONTEXT);
    vec![
        gpui::KeyBinding::new("backspace", DeleteBlocks, c),
        gpui::KeyBinding::new("delete", DeleteBlocks, c),
    ]
}
pub const ZOOM_OUT: &str = "Zoom Out";
pub const ZOOM_IN: &str = "Zoom In";
/// The Snap toggle (Swift `Toggle("Snap")`) and the division menu's
/// toggles.
pub const SNAP: &str = "Snap";
pub const TRIPLET: &str = "Triplet";
pub const DOTTED: &str = "Dotted";
/// The Blocks rule menu's label and the Light menu's.
pub const BLOCKS: &str = "Blocks";
pub const LIGHT: &str = "Light";
/// The tool bar's Follow toggle (`S/ArrangementPane.swift:107`).
pub const FOLLOW: &str = "Follow";
/// The block menu's items (Swift `ArrangementView.blockMenu`,
/// `E/ArrangementView.swift:573-591`; the other detail editors come
/// later).
pub const OPEN_IN_PIANO_ROLL: &str = "Open in Piano Roll";
pub const OPEN_IN_LIST: &str = "Open in List";
pub const OPEN_SEQUENCE: &str = "Open Sequence";
pub const PARAMETERS: &str = "Parameters\u{2026}";
pub const MAKE_PRIVATE_COPY: &str = "Make Private Copy";
pub const FLATTEN: &str = "Flatten";
pub const RE_POINT_TO: &str = "Re-point To";
pub const MAKE_REFERENCE: &str = "Make Reference";
pub const DELETE: &str = "Delete";
/// The ruler menu's items: the registry titles of `transport.insert_tempo`
/// and `transport.insert_meter`.
pub const INSERT_TEMPO_CHANGE: &str = "Insert Tempo Change";
pub const INSERT_METER_CHANGE: &str = "Insert Meter Change";
/// The ruler menu's tempo lane toggle, after the insert items.
pub const SHOW_TEMPO_LANE: &str = "Show Tempo Lane";
pub const HIDE_TEMPO_LANE: &str = "Hide Tempo Lane";
/// The tempo lane's band in the canvas's tree.
pub const TEMPO_LANE: &str = "Tempo Lane";
/// A take being recorded, in the tree (a new label: Swift's view had
/// none; plan 8c Task 5).
pub const RECORDING_TAKE: &str = "Recording take";
/// The zoom buttons' row above the headers and the canvas.
pub const TOOLBAR_HEIGHT: f32 = 32.;

/// The editors' colours, read from the current theme each time they are
/// asked (Swift `EditorTheme.swift`): never held, so a theme change shows
/// at the next draw. The alphas are the editors' own (Swift's drawing
/// code), apart from a region's fill and the grid, which are the theme's.
pub mod colors {
    use crate::appearance::current;
    use crate::strip_palette::{Bar, tokens};
    use gpui::{Hsla, rgb};
    use vizdaw_app::theme::Color;

    /// A theme colour as drawn: its channels at its own alpha.
    pub fn paint(c: Color) -> Hsla {
        Hsla::from(rgb(c.rgb)).opacity(f32::from(c.alpha) / 255.)
    }
    /// The canvas background (`surface.inset`).
    pub fn canvas() -> u32 {
        current().surface.inset.rgb
    }
    /// The ruler and header background (`surface.panel`).
    pub fn ruler() -> u32 {
        current().surface.panel.rgb
    }
    /// A bar line: `graph.grid` at its own alpha.
    pub fn bar_line() -> Hsla {
        paint(current().graph.grid)
    }
    /// A beat line: `graph.grid` at 0.35 of its alpha.
    pub fn beat_line() -> Hsla {
        bar_line().opacity(0.35)
    }
    pub fn separator() -> Hsla {
        paint(current().surface.separator)
    }
    /// A ruler tick and the fade lines (`text.secondary`).
    pub fn tick() -> u32 {
        current().text.secondary.rgb
    }
    pub fn label() -> u32 {
        current().text.primary.rgb
    }
    pub fn selection() -> u32 {
        current().surface.selection.rgb
    }
    /// The loop brace while it is set and Loop is on (`accent.accent`).
    pub fn brace_bright() -> u32 {
        current().accent.accent.rgb
    }
    /// The tempo lane's line and points (`accent.accent`).
    pub fn tempo_line() -> u32 {
        current().accent.accent.rgb
    }
    /// The loop brace otherwise (`text.disabled`).
    pub fn brace_dim() -> u32 {
        current().text.disabled.rgb
    }
    /// The playhead (`state.record`).
    pub fn playhead() -> u32 {
        current().state.record.rgb
    }
    /// A region's and a note's fill: `graph.fill` at its own alpha.
    pub fn region_fill() -> Hsla {
        paint(current().graph.fill)
    }
    /// A region's fill on a track whose strip has colour `tint` (Swift
    /// `EditorTheme.regionFill(tint:)`, owner G1 Q2): the tint, as
    /// translucent as [`region_fill`] and at most [`TINT_ALPHA`], so the
    /// outline and the waveform read over it; [`region_fill`] without one.
    pub fn region_fill_of(tint: Option<Bar>) -> Hsla {
        let fill = region_fill();
        match tint {
            Some(b) => Hsla::from(tokens().resolve(b)).opacity(fill.a.min(TINT_ALPHA)),
            None => fill,
        }
    }
    /// A block's fill (Swift `ArrangementView.draw`): a reference's
    /// purple, else [`region_fill_of`] its track's tint; muted,
    /// [`MUTED_ALPHA`] of it. A region in the block is filled the same.
    pub fn block_fill(is_reference: bool, muted: bool, tint: Option<Bar>) -> Hsla {
        let fill = if is_reference {
            Hsla::from(rgb(reference())).opacity(REFERENCE_ALPHA)
        } else {
            region_fill_of(tint)
        };
        fill.opacity(if muted { MUTED_ALPHA } else { 1. })
    }
    /// A region's outline (`graph.line`).
    pub fn region_line() -> u32 {
        current().graph.line.rgb
    }
    /// A selected note's face, bar or point: the theme's strongest ink,
    /// which stands out from the canvas and from every track's colour.
    pub fn selected_ink() -> u32 {
        current().text.primary.rgb
    }
    /// A selected note `size` points across: its face, and how wide the
    /// ring in its track's colour is (thin on a small one, so the face
    /// still shows).
    pub fn selected_note(size: f32) -> (Hsla, f32) {
        let ring = if size < 7. { 1. } else { 2. };
        (rgb(selected_ink()).into(), ring)
    }
    /// A selected region's outline (`graph.handleSelected`).
    pub fn region_selected() -> u32 {
        current().graph.handle_selected.rgb
    }
    /// A region's corner handle (`graph.handle`).
    pub fn handle() -> Hsla {
        paint(current().graph.handle)
    }
    /// The line on a region whose gain is not 0 dB (`control.gain`).
    pub fn gain_line() -> Hsla {
        paint(current().control.gain)
    }
    /// A reference block (`swatch.purple`).
    pub fn reference() -> u32 {
        current().swatch.purple.rgb
    }
    /// Offline media: the hatching and the pill's text (`state.offline`,
    /// Swift `RegionPalette.offline`), on the canvas.
    pub fn offline() -> u32 {
        current().state.offline.rgb
    }
    pub fn offline_pill() -> u32 {
        canvas()
    }
    /// The piano keyboard's keys and labels (`keys.*`).
    pub fn white_key() -> u32 {
        current().keys.white.rgb
    }
    pub fn black_key() -> u32 {
        current().keys.black.rgb
    }
    pub fn key_label() -> u32 {
        current().keys.black.rgb
    }
    /// Track `index`'s colour: the swatches in order (red, orange,
    /// yellow, green, teal, blue, purple, pink), modulo 8.
    pub fn swatch(index: usize) -> u32 {
        let s = &current().swatch;
        [
            s.red, s.orange, s.yellow, s.green, s.teal, s.blue, s.purple, s.pink,
        ][index % 8]
            .rgb
    }
    /// A block's fill alpha for a reference.
    pub const REFERENCE_ALPHA: f32 = 0.30;
    /// A tinted region's fill is at most this opaque.
    pub const TINT_ALPHA: f32 = 0.45;
    /// A muted block's fill is this much of the usual.
    pub const MUTED_ALPHA: f32 = 0.4;
    /// The selection's shade in the ruler and over the rows.
    pub const RULER_SHADE: f32 = 0.35;
    pub const BODY_SHADE: f32 = 0.10;
    /// The mini notes' alpha.
    pub const SKETCH_ALPHA: f32 = 0.55;
    /// A looped region's repeats: its fill, outline and mini notes at
    /// this much of their alpha (MIDI regions Task 18).
    pub const GHOST_ALPHA: f32 = 0.45;
    /// An audio region's waveform: `region_line` at this alpha (Swift
    /// `RegionPalette.waveform`).
    pub const WAVEFORM_ALPHA: f32 = 0.65;
    /// The offline hatching's alpha.
    pub const OFFLINE_HATCH_ALPHA: f32 = 0.55;
    /// A recording take's body: the record colour (a theme token) at
    /// this alpha, outlined in it (Swift `drawGrowingTakes`).
    pub const TAKE_ALPHA: f32 = 0.18;
    pub const RADIUS: f32 = 4.;
    /// An automation lane's faint copy of its track's blocks: their fill
    /// at this much of its alpha.
    pub const LANE_BLOCK_ALPHA: f32 = 0.35;
    /// An empty lane's dashed flat line: its track's colour at this alpha.
    pub const LANE_EMPTY_ALPHA: f32 = 0.5;
    /// A black key's bar on the keyboard, and its row's shade in the roll
    /// (`label` at this alpha).
    pub const BLACK_KEY_ALPHA: f32 = 0.85;
    pub const BLACK_ROW_ALPHA: f32 = 0.05;
    /// A note's fill alpha on the edit track, and on the others.
    pub const NOTE_ACTIVE_ALPHA: f32 = 0.85;
    pub const NOTE_ALPHA: f32 = 0.4;
    /// What a pattern plays, in the Piano Roll and the Drum Grid: a faint
    /// fill, and a dashed outline that no note of the track has.
    pub const PATTERN_HIT_ALPHA: f32 = 0.25;
    pub const PATTERN_LINE_ALPHA: f32 = 0.6;
    /// The outline of a muted one, which has no fill.
    pub const PATTERN_MUTED_LINE_ALPHA: f32 = 0.3;
}

/// How often auto-scroll steps while a ruler drag is near an edge.
const AUTO_SCROLL_EVERY: Duration = Duration::from_micros(16_667);

/// The canvas's state, owned by the document window.
pub struct Arrangement {
    focus: FocusHandle,
    axis: TimeAxis,
    vertical_offset: f32,
    /// The band above the rows (the tempo lane when it shows), as the
    /// document said at the last build.
    top_band: Cell<f32>,
    /// The rows with a height of their own, as `top_band`.
    tall: RefCell<RowHeights>,
    drag: Option<RulerDrag>,
    /// The canvas's bounds at the last draw (zero before the first).
    layout: Rc<Cell<Bounds<Pixels>>>,
    /// The playhead's x in the canvas at the last draw, when shown.
    playhead: Rc<Cell<Option<f32>>>,
    /// The loop brace the last frame drew, and whether it was bright.
    brace: Rc<Cell<Option<(TickRange, bool)>>>,
    /// The waveforms the last frame drew: a test seam.
    drawn: Rc<RefCell<Vec<DrawnWave>>>,
    /// The blocks the last frame drew: a test seam, kept with `drawn`.
    drawn_blocks: Rc<RefCell<Vec<DrawnBlock>>>,
    /// Whether frames keep `drawn` (tests only).
    keep_drawn: Rc<Cell<bool>>,
    rows_built: Cell<usize>,
    _auto_scroll: Option<Task<()>>,
    /// Presses below the ruler (Swift `ToolMachine`).
    machine: ToolMachine<ArrangementHit>,
    /// The block drag in progress.
    block_drag: Option<BlockDragState>,
    /// The region handle drag in progress.
    handle_drag: Option<HandleDrag>,
    /// The region edge trim in progress (slice midi-regions Task 10).
    edge_drag: Option<EdgeDragState>,
    /// The trim's live preview: the moved edge's display row and tick.
    trim_line: Option<(usize, i64)>,
    /// Where the Split tool would cut under the pointer: the region's
    /// display row and the tick (slice midi-regions Task 11).
    split_line: Option<(usize, i64)>,
    /// The pointer's shape over the body.
    cursor: ArrangeCursor,
    /// The serial of the last gesture this canvas opened: its final edit
    /// may still wait on Busy once the drag is over.
    own_gesture: Option<u64>,
    /// The pointer of a press below the ruler (body points) and its
    /// modifiers: auto-scroll moves a drag under a still pointer.
    pointer: Option<(model::Point, model::Modifiers)>,
    /// The block menu, while open.
    block_menu: Option<BlockMenu>,
    /// The fade-shape menu of a right click in a fade.
    fade_menu: Option<FadeMenu>,
    /// The ruler's menu of a right click there.
    ruler_menu: Option<RulerMenu>,
    /// The shape menu of a right click on an automation lane's segment.
    lane_menu: Option<LaneShapeMenu>,
    /// A drag on an automation lane: its display row, track, slot and
    /// press (every move goes to the model with the same press).
    lane_grab: Option<LaneGrab>,
    /// The tool bar's division menu is open.
    division_open: bool,
    /// The tool bar's Blocks menu is open.
    blocks_open: bool,
    /// The tool bar's Light menu is open.
    light_open: bool,
    /// Whether the last frame drew light: a test seam.
    drew_light: Rc<Cell<bool>>,
}

/// Which of the tool bar's menus are open.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenMenus {
    pub division: bool,
    pub blocks: bool,
    pub light: bool,
}

/// One of the tool bar's menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarMenu {
    Division,
    Blocks,
    Light,
}

/// A right-clicked block's menu: the block, where it opened, and the
/// submenu open at each depth.
struct BlockMenu {
    lane: u64,
    block: BlockRow,
    at: Point<Pixels>,
    open: Vec<usize>,
    /// A reference's Re-point To targets: (sequence, name).
    targets: Vec<(u64, String)>,
    /// The block's track is a drum track (Open in Drum Editor).
    drum: bool,
    /// Two or more regions were selected when it opened (Join).
    joinable: bool,
}

/// A right click in the ruler: where it opened, the shown sequence then,
/// and the snapped tick under the press.
struct RulerMenu {
    at: Point<Pixels>,
    seq: u64,
    tick: i64,
    /// The tempo lane showed when it opened.
    tempo_shown: bool,
}

/// A right click on a lane's segment: the segment (by a tick inside it)
/// and its shape menu, where it opened.
struct LaneShapeMenu {
    seq: u64,
    on: LaneOn,
    tick: i64,
    menu: ShapeMenu,
    at: Point<Pixels>,
}

/// Which line a lane press, drag or shape menu is on.
#[derive(Clone, Copy, PartialEq)]
enum LaneOn {
    /// Lane `slot` of track `lane`, display row `row`.
    Lane { row: usize, lane: u64, slot: usize },
    /// The tempo lane under the ruler.
    Tempo,
}

/// A drag that began on a lane, with its press.
#[derive(Clone, Copy)]
struct LaneGrab {
    on: LaneOn,
    press: LanePress,
}

/// A press in the ruler: a click until it moves past the dead zone, then
/// a range drag.
struct RulerDrag {
    /// The tick pressed (kept as a tick, so it survives auto-scroll).
    anchor: i64,
    start_x: f32,
    /// The pointer's x in the canvas.
    x: f32,
    moved: bool,
    preview: Option<TickRange>,
    /// A press in the loop band: what it grabbed.
    band: Option<LoopPress>,
}

impl RulerDrag {
    /// The range the drag makes with the pointer where it is.
    fn range(
        &self,
        axis: &TimeAxis,
        snap: &Snap,
        meter: &[vizdaw_ffi::events::MeterEntryRow],
    ) -> Option<TickRange> {
        match self.band {
            Some(band) => band.range(self.anchor, self.x, axis, snap, meter),
            None => RulerSelection::range(self.anchor, self.x, axis, snap, meter),
        }
    }
}

impl Arrangement {
    pub fn new(cx: &mut Context<DocumentWindow>) -> Self {
        Arrangement {
            focus: cx.focus_handle(),
            axis: TimeAxis::default(),
            vertical_offset: 0.,
            top_band: Cell::new(0.),
            tall: RefCell::default(),
            drag: None,
            layout: Rc::default(),
            playhead: Rc::default(),
            brace: Rc::default(),
            drawn: Rc::default(),
            drawn_blocks: Rc::default(),
            keep_drawn: Rc::default(),
            rows_built: Cell::new(0),
            _auto_scroll: None,
            machine: ToolMachine::new(),
            block_drag: None,
            handle_drag: None,
            edge_drag: None,
            trim_line: None,
            split_line: None,
            cursor: ArrangeCursor::Default,
            own_gesture: None,
            pointer: None,
            block_menu: None,
            fade_menu: None,
            ruler_menu: None,
            lane_menu: None,
            lane_grab: None,
            division_open: false,
            blocks_open: false,
            light_open: false,
            drew_light: Rc::default(),
        }
    }

    /// The pointer's shape over the body now.
    pub fn cursor(&self) -> ArrangeCursor {
        self.cursor
    }

    /// The trim's live preview: the moved edge's display row and tick.
    pub fn trim_line(&self) -> Option<(usize, i64)> {
        self.trim_line
    }

    /// The Split tool's cut under the pointer: display row and tick.
    pub fn split_line(&self) -> Option<(usize, i64)> {
        self.split_line
    }

    /// A handle drag's readout and where it shows (body points).
    pub fn readout(&self) -> Option<(String, model::Point)> {
        let d = self.handle_drag.as_ref()?;
        let at = d.at();
        let at = model::Point {
            x: at.x + 12.,
            y: at.y - 20.,
        };
        Some((d.readout()?, at))
    }

    /// How the rows are drawn now, for hit testing and drags.
    fn frame(&self) -> ArrangementFrame {
        ArrangementFrame {
            geometry: self.geometry(),
            axis: self.axis,
        }
    }

    /// Window point `p` in body points (the rows' space, below the ruler).
    fn body_point(&self, p: Point<Pixels>) -> model::Point {
        let o = self.layout.get().origin;
        model::Point {
            x: f32::from(p.x - o.x),
            y: f32::from(p.y - o.y) - RULER_HEIGHT,
        }
    }

    /// The tool bar's division menu is open.
    pub fn division_open(&self) -> bool {
        self.division_open
    }

    /// The tool bar's Blocks menu is open.
    pub fn blocks_open(&self) -> bool {
        self.blocks_open
    }

    /// The tool bar's Light menu is open.
    pub fn light_open(&self) -> bool {
        self.light_open
    }

    /// Whether the last frame drew outlines only: a test seam.
    #[doc(hidden)]
    pub fn drew_light(&self) -> bool {
        self.drew_light.get()
    }

    /// The tool bar's open menus.
    pub fn open_menus(&self) -> OpenMenus {
        OpenMenus {
            division: self.division_open,
            blocks: self.blocks_open,
            light: self.light_open,
        }
    }

    /// Opens `menu` (or closes it when open); the others close.
    pub(crate) fn toggle_menu(&mut self, menu: BarMenu) {
        let was = self.menu_open(menu);
        self.division_open = false;
        self.blocks_open = false;
        self.light_open = false;
        match menu {
            BarMenu::Division => self.division_open = !was,
            BarMenu::Blocks => self.blocks_open = !was,
            BarMenu::Light => self.light_open = !was,
        }
    }

    fn menu_open(&self, menu: BarMenu) -> bool {
        match menu {
            BarMenu::Division => self.division_open,
            BarMenu::Blocks => self.blocks_open,
            BarMenu::Light => self.light_open,
        }
    }

    /// A press below the ruler is down (its release not seen yet).
    pub(crate) fn pressing(&self) -> bool {
        !matches!(self.machine.phase(), Phase::Idle)
    }

    /// Whether a menu of it is open: what [`Self::close_menus`] closes.
    pub(crate) fn any_menu_open(&self) -> bool {
        self.block_menu.is_some()
            || self.fade_menu.is_some()
            || self.ruler_menu.is_some()
            || self.lane_menu.is_some()
            || self.division_open
            || self.blocks_open
            || self.light_open
    }

    /// Closes the block menu and the division menu; false when none was
    /// open.
    pub(crate) fn close_menus(&mut self) -> bool {
        let open = self.any_menu_open();
        self.block_menu = None;
        self.fade_menu = None;
        self.ruler_menu = None;
        self.lane_menu = None;
        self.division_open = false;
        self.blocks_open = false;
        self.light_open = false;
        open
    }

    /// The open block menu's Takes ▸, for its track as `d` holds it now
    /// (`None`: no menu, or the track is gone; `E/ArrangementView.swift:
    /// 593-595`).
    pub(crate) fn block_takes(
        &self,
        d: &DocumentModel,
    ) -> Option<crate::track_headers::HeaderEntry> {
        let lane = self.block_menu.as_ref()?.lane;
        let seq = d.selected_seq()?;
        let row = d.visible_lanes().find(|l| l.id == lane)?;
        Some(crate::track_headers::takes_entries(seq, row))
    }

    /// Closes the block, fade and lane menus whose track is not among
    /// `shown`, the tracks with a row: their items would edit what is out
    /// of sight.
    pub(crate) fn close_stale_menus(&mut self, shown: &[LaneRow]) {
        let gone = |lane: u64| !shown.iter().any(|l| l.id == lane);
        self.block_menu.take_if(|m| gone(m.lane));
        self.fade_menu.take_if(|m| gone(m.lane.lane));
        self.lane_menu.take_if(|m| match m.on {
            LaneOn::Lane { lane, .. } => gone(lane),
            LaneOn::Tempo => false,
        });
    }

    /// How many rows the last frame built state for (only the visible
    /// ones): a test seam.
    #[doc(hidden)]
    pub fn rows_built(&self) -> usize {
        self.rows_built.get()
    }

    /// Keeps the waveforms the next frames draw for
    /// [`Self::drawn_waves`]: a test seam (normal frames keep none).
    #[doc(hidden)]
    pub fn keep_drawn_waves(&self) {
        self.keep_drawn.set(true);
    }

    /// The waveforms the last frame drew, takes first, in canvas points:
    /// a test seam.
    #[doc(hidden)]
    pub fn drawn_waves(&self) -> Vec<DrawnWave> {
        self.drawn.borrow().clone()
    }

    /// The blocks the last frame drew, in canvas points: a test seam
    /// ([`Self::keep_drawn_waves`] keeps them too).
    #[doc(hidden)]
    pub fn drawn_blocks(&self) -> Vec<DrawnBlock> {
        self.drawn_blocks.borrow().clone()
    }

    /// The rows of `count` tracks the body shows, partly or wholly, for a
    /// body at least `fallback` high (the window's height).
    pub(crate) fn visible_rows(&self, count: usize, fallback: f32) -> std::ops::Range<usize> {
        // Never fewer than the window could show: the canvas records its
        // height only while drawing, after the rows are built, so a canvas
        // that just grew would leave its new rows out.
        // The top band covers the body's top.
        let body = (self.body_height().max(fallback) - self.top_band.get()).max(0.);
        self.geometry().rows_in_view(body, count)
    }

    pub fn axis(&self) -> &TimeAxis {
        &self.axis
    }

    /// The rows' scroll, shared with the track headers.
    pub fn vertical_offset(&self) -> f32 {
        self.vertical_offset
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The playhead's x in the canvas as last drawn; `None` when hidden
    /// (another sequence plays, or it is off to a side).
    pub fn playhead_x(&self) -> Option<f32> {
        self.playhead.get()
    }

    /// The range a ruler drag is selecting.
    pub fn preview(&self) -> Option<TickRange> {
        self.drag
            .as_ref()
            .filter(|d| d.band.is_none())
            .and_then(|d| d.preview)
    }

    /// The range a drag on the loop brace is making.
    fn brace_preview(&self) -> Option<TickRange> {
        self.drag
            .as_ref()
            .filter(|d| d.band.is_some())
            .and_then(|d| d.preview)
    }

    /// The loop brace as the last frame drew it: the range and whether it
    /// was in the accent (set, and Loop on) rather than dimmed.
    pub fn brace(&self) -> Option<(TickRange, bool)> {
        self.brace.get()
    }

    fn geometry(&self) -> Geometry {
        Geometry {
            vertical_offset: self.vertical_offset,
            top_band: self.top_band.get(),
            tall: self.tall.borrow().clone(),
            ..Geometry::default()
        }
    }

    /// The band above the rows and the rows' own heights, from the
    /// document (see `DocumentModel::arrange_top_band` and
    /// `arrange_row_heights`); set before the rows are built and whenever
    /// either changes.
    pub(crate) fn set_rows(&self, d: &DocumentModel) {
        self.top_band.set(d.arrange_top_band());
        self.tall.replace(d.arrange_row_heights());
    }

    /// The band above the rows as last set.
    pub fn top_band(&self) -> f32 {
        self.top_band.get()
    }

    fn body_height(&self) -> f32 {
        (f32::from(self.layout.get().size.height) - RULER_HEIGHT).max(0.)
    }

    fn width(&self) -> f32 {
        f32::from(self.layout.get().size.width)
    }

    /// The canvas's width as last laid out (0 before the first frame).
    pub fn layout_width(&self) -> f32 {
        self.width()
    }

    /// Scrolls just enough to show the whole of track row `row`.
    pub(crate) fn reveal_row(&mut self, row: usize) {
        let g = self.geometry();
        let body = self.body_height() - self.top_band.get();
        if body <= 0. {
            return;
        }
        let top = g.row_top(row) - g.top_band + g.vertical_offset;
        let bottom = top + g.row_height(row);
        self.vertical_offset = self.vertical_offset.max(bottom - body).min(top).max(0.);
    }

    /// Keeps the vertical offset inside `rows` tracks and the add row.
    fn clamp_vertical(&mut self, rows: usize) {
        let body = self.body_height();
        self.vertical_offset = self
            .geometry()
            .clamp_vertical(self.vertical_offset, rows, body);
    }

    /// Scrolls to `tick` when it is outside the view.
    pub(crate) fn show_tick(&mut self, tick: i64) {
        let width = self.width();
        if width > 0.
            && let Some(origin) = PageFollow::origin(tick as f64, &self.axis, width)
        {
            self.axis = self.axis.scrolled_to(origin);
        }
    }

    /// Before drawing: while playing the shown sequence, the view follows
    /// the playhead a page at a time.
    pub(crate) fn follow(&mut self, state: &ArrangementState) {
        let width = self.width();
        if state.playing
            && state.follow
            && width > 0.
            && let Some(tick) = state.playhead
            && let Some(origin) = PageFollow::origin(tick, &self.axis, width)
        {
            self.axis = self.axis.scrolled_to(origin);
        }
    }

    /// The canvas, recorded in `scope` (the group and its blocks).
    pub(crate) fn render(
        &self,
        state: ArrangementState,
        takes: Option<crate::track_headers::HeaderEntry>,
        scope: &mut RegistryScope,
        cx: &mut Context<DocumentWindow>,
    ) -> AnyElement {
        self.rows_built.set(state.rows.len());
        let map_changes = state.map_changes;
        let mut group = scope.container();
        let mut recorder = group.children();
        let view = Scene {
            axis: self.axis,
            geometry: self.geometry(),
            range: self.preview().or(state.selection),
            // A brace being dragged is in the accent.
            brace: self.brace_preview().map(|r| (r, true)).or(state.brace),
            // The Split tool's cut is drawn as a trim's edge is.
            trim: self.trim_line.or(self.split_line),
        };
        let readout = self.readout();
        let layout = self.layout.clone();
        let playhead = self.playhead.clone();
        let brace = self.brace.clone();
        let drawn = self.drawn.clone();
        let drawn_blocks = self.drawn_blocks.clone();
        let keep_drawn = self.keep_drawn.clone();
        let drew_light = self.drew_light.clone();
        let weak = cx.entity().downgrade();
        let grown = weak.clone();
        let painter = canvas(
            move |bounds, _, cx| {
                // A new height shows other rows than were built for this
                // frame: draw again with them.
                if layout.get().size.height != bounds.size.height {
                    let grown = grown.clone();
                    cx.defer(move |cx| {
                        grown.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
                layout.set(bounds);
                // The record poll cuts the takes from the view as laid
                // out: it is handed over when it changes.
                let take_view = TakeView {
                    axis: view.axis,
                    width: f32::from(bounds.size.width),
                };
                if state.take_view != Some(take_view) {
                    let hand = grown.clone();
                    cx.defer(move |cx| {
                        hand.update(cx, |this, cx| this.set_take_view(take_view, cx))
                            .ok();
                    });
                }
                let mut prepared = view.prepare(&state, bounds, &mut recorder);
                playhead.set(prepared.time.playhead);
                brace.set(view.brace);
                drew_light.set(prepared.light);
                if keep_drawn.get() {
                    *drawn.borrow_mut() = prepared.drawn_waves();
                    *drawn_blocks.borrow_mut() = prepared.drawn_blocks();
                }
                // The waveforms not held yet are asked for after the
                // frame, off the UI thread (render reads none).
                let wants = std::mem::take(&mut prepared.wants);
                if !wants.is_empty() {
                    let asks = grown.clone();
                    let tpp = view.axis.ticks_per_point();
                    cx.defer(move |cx| {
                        asks.update(cx, |this, cx| this.want_region_waves(tpp, &wants, cx))
                            .ok();
                    });
                }
                prepared
            },
            move |bounds, prepared, window, cx| {
                prepared.paint(bounds, readout, window, cx);
                // A ruler drag follows the pointer anywhere in the window.
                let moved = weak.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        moved
                            .update(cx, |this, cx| {
                                this.ruler_drag_to(e.position.x, cx);
                                this.block_drag_to(e.position, e.modifiers, cx);
                            })
                            .ok();
                    }
                });
                let released = weak.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                        released
                            .update(cx, |this, cx| {
                                this.ruler_release(cx);
                                this.block_release(e.position, e.modifiers, cx);
                            })
                            .ok();
                    }
                });
            },
        )
        .size_full();
        div()
            .id("arrangement")
            .key_context(CONTEXT)
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            // A click takes the keyboard (GPUI focuses a tracked element on
            // mouse-down), which ends a field edit.
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| this.arrangement_mouse_down(e, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, _, cx| this.block_menu_press(e, cx)),
            )
            .on_mouse_move(
                cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    this.arrangement_hover(e.position, cx)
                }),
            )
            .cursor(cursor_style(self.cursor))
            // GPUI's drop listener carries no position: the mouse is where
            // the files were let go.
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.arrangement_drop(paths.paths(), window.mouse_position(), cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteBlocks, _, cx| {
                this.with_model(cx, |d: &mut DocumentModel| d.arrangement_delete_selected());
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key != "escape" {
                    return;
                }
                if this.arrangement.drag.is_some() {
                    cx.stop_propagation();
                    this.cancel_ruler_drag(cx);
                } else if this.cancel_block_drag(cx) {
                    cx.stop_propagation();
                } else if this.arrangement.ruler_menu.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(painter)
            .child(group.this("group", GROUP, true))
            .child(group.clip())
            .when_some(self.block_menu.as_ref(), |d, menu| {
                d.children(block_menu(menu, takes, &mut scope.container(), cx))
            })
            .when_some(self.ruler_menu.as_ref(), |d, menu| {
                d.children(ruler_menu(menu, map_changes, &mut scope.container(), cx))
            })
            .when_some(self.fade_menu.as_ref(), |d, menu| {
                d.children(fade_menu::render(
                    "fade-menu",
                    menu,
                    |v| v.arrangement.fade_menu = None,
                    &mut scope.container(),
                    cx,
                ))
            })
            .when_some(self.lane_menu.as_ref(), |d, menu| {
                d.children(lane_shape_menu(menu, &mut scope.container(), cx))
            })
            .into_any_element()
    }
}

/// A lane segment's shape menu at the right click: the five shapes, the
/// segment's checked, all disabled on a lane that cannot curve. A pick
/// sets the shape (one undo step).
fn lane_shape_menu(
    m: &LaneShapeMenu,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> Vec<AnyElement> {
    let weak = cx.entity().downgrade();
    let (seq, on, tick) = (m.seq, m.on, m.tick);
    let current = m.menu.current;
    let entries = m
        .menu
        .items
        .iter()
        .map(|item| {
            let (shape, weak) = (item.shape, weak.clone());
            CascadeEntry::Item {
                title: item.label.to_owned(),
                checked: std::mem::discriminant(&shape) == std::mem::discriminant(&current),
                enabled: m.menu.enabled,
                icon: None,
                pick: Rc::new(move |_: &mut Window, cx: &mut App| {
                    weak.update(cx, |this, cx| {
                        this.with_model(cx, |d| match on {
                            LaneOn::Lane { lane, slot, .. } => {
                                d.lane_set_shape(seq, lane, slot, tick, shape)
                            }
                            LaneOn::Tempo => d.tempo_set_shape(seq, tick, shape),
                        });
                    })
                    .ok();
                }),
            }
        })
        .collect();
    let closing = weak.clone();
    cascade(
        "lane-shape-menu",
        entries,
        &[],
        Some(m.at),
        Rc::new(|_, _, _| {}),
        Rc::new(move |_, cx: &mut App| {
            closing
                .update(cx, |this, cx| {
                    this.arrangement.lane_menu = None;
                    cx.notify();
                })
                .ok();
        }),
        scope,
    )
}

/// The empty state when no sequence is shown (`S/ArrangementPane.swift:27-28`).
pub const NO_SEQUENCE: &str = "No Sequence";
pub const NO_SEQUENCE_DETAIL: &str = "Add a sequence to arrange tracks in.";

/// The arrangement area with no sequence to arrange in: the message and a
/// "New Sequence" button (`:30`).
pub(crate) fn no_sequence(
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let button = crate::media_pool::button(
        ("no-sequence-new", 0),
        Face::Text(vizdaw_app::sequences::NEW_SEQUENCE),
        vizdaw_app::sequences::NEW_SEQUENCE,
        true,
        None,
        false,
        scope,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.with_model(cx, |d| d.new_sequence(vizdaw_ffi::SequenceTemplate::Empty));
    }));
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .text_color(rgb(bar_colors::text()))
        .child(icons::placeholder(scope, AppIcon::List, bar_colors::dim()))
        .child(div().text_lg().child(NO_SEQUENCE))
        .child(scope.control("text", NO_SEQUENCE, true))
        .child(
            div()
                .text_sm()
                .text_color(rgb(bar_colors::dim()))
                .child(NO_SEQUENCE_DETAIL),
        )
        .child(scope.control("text", NO_SEQUENCE_DETAIL, true))
        .child(button)
        .into_any_element()
}

/// What the tool bar shows of the document.
#[derive(Debug, Clone, Default)]
pub struct ToolbarState {
    pub tool: Tool,
    pub snap: Snap,
    pub block_rule: BlockRuleSetting,
    /// The block rule picker shows: the shown sequence holds loose events
    /// ([`DocumentModel::shows_block_rule`]).
    pub show_block_rule: bool,
    pub light_mode: LightMode,
    pub follow: bool,
    /// The Back button's title: "◀ " and the parent's name.
    pub back: Option<String>,
}

impl ToolbarState {
    pub fn of(doc: &DocumentModel) -> Self {
        ToolbarState {
            tool: doc.tool(),
            snap: doc.layout().snap,
            block_rule: doc.layout().block_rule,
            show_block_rule: doc.shows_block_rule(),
            light_mode: doc.layout().light_mode,
            follow: doc.layout().follow,
            back: doc.back_title(),
        }
    }
}

/// The open block menu at the press (Swift `blockMenu`,
/// `E/ArrangementView.swift:566-598`): a reference's Open Sequence,
/// Parameters…, Make Private Copy, Flatten, Re-point To ▸ and Bounce in
/// Place; an events block's detail editors and Make Reference; then Takes ▸ for the
/// block's track, a separator, and Delete.
fn block_menu(
    menu: &BlockMenu,
    takes: Option<crate::track_headers::HeaderEntry>,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> Vec<AnyElement> {
    let view = cx.entity().downgrade();
    let choose = |title: &'static str| {
        let view = view.clone();
        CascadeEntry::item(title, move |window, cx| {
            view.update(cx, |v, cx| v.block_menu_choose(title, window, cx))
                .ok();
        })
    };
    let mut items = vec![];
    // Events blocks and region boxes (MIDI and audio) get the detail
    // editors; only a reference gets the reference items.
    if matches!(
        menu.block.kind,
        BlockKind::MidiRegion | BlockKind::AudioRegion
    ) {
        // Open in Piano Roll / List / Drum Editor, Rename…, Mute, Bounce in
        // Place, Loop ▸
        // (a MIDI region's), Split at Playhead, Join (with two or more
        // regions selected), Make Reference, then Takes and Delete below.
        items.extend([choose(OPEN_IN_PIANO_ROLL), choose(OPEN_IN_LIST)]);
        if menu.drum {
            items.push(choose(OPEN_IN_DRUM_EDITOR));
        }
        items.extend([
            choose(RENAME),
            choose(if menu.block.muted { UNMUTE } else { MUTE }),
            choose(BOUNCE_IN_PLACE),
        ]);
        if menu.block.kind == BlockKind::MidiRegion {
            // Off, 2 to 16, Until next region; the current one checked.
            let entries = loop_entries()
                .into_iter()
                .map(|(title, loops)| {
                    let view = view.clone();
                    CascadeEntry::item(title, move |_, cx| {
                        view.update(cx, |v, cx| v.block_menu_loop(loops, cx)).ok();
                    })
                    .checked(menu.block.loops == loops)
                })
                .collect();
            items.push(CascadeEntry::submenu(LOOP, entries));
        }
        items.extend([
            choose(SPLIT_AT_PLAYHEAD),
            choose(JOIN).enabled(menu.joinable),
            choose(MAKE_REFERENCE),
        ]);
    } else if menu.block.kind != BlockKind::Reference {
        items.extend([
            choose(OPEN_IN_PIANO_ROLL),
            choose(OPEN_IN_LIST),
            choose(MAKE_REFERENCE),
        ]);
    } else {
        let targets = menu
            .targets
            .iter()
            .map(|(id, name)| {
                let (view, id) = (view.clone(), *id);
                CascadeEntry::item(name.clone(), move |_, cx| {
                    view.update(cx, |v, cx| v.block_menu_re_point(id, cx)).ok();
                })
            })
            .collect();
        items.extend([
            choose(OPEN_SEQUENCE),
            choose(PARAMETERS),
            choose(MAKE_PRIVATE_COPY),
            choose(FLATTEN),
            CascadeEntry::submenu(RE_POINT_TO, targets),
            choose(BOUNCE_IN_PLACE),
        ]);
    }
    if let Some(takes) = takes {
        items.extend(crate::track_headers::cascade_entries(
            vec![takes],
            &view,
            |v| v.arrangement.block_menu = None,
        ));
    }
    if !items.is_empty() {
        items.push(CascadeEntry::Separator);
    }
    items.push(choose(DELETE));
    let (opening, closing) = (view.clone(), view);
    cascade(
        "block-menu",
        items,
        &menu.open,
        Some(menu.at),
        Rc::new(move |path, _, cx| {
            opening
                .update(cx, |v, cx| {
                    if let Some(m) = v.arrangement.block_menu.as_mut() {
                        m.open = path;
                    }
                    cx.notify();
                })
                .ok();
        }),
        Rc::new(move |_, cx| {
            closing
                .update(cx, |v, cx| {
                    v.arrangement.block_menu = None;
                    cx.notify();
                })
                .ok();
        }),
        scope,
    )
}

/// The ruler's menu at the press: Insert Tempo Change and Insert Meter
/// Change, the registry titles of `transport.insert_tempo` and
/// `transport.insert_meter`, `enabled` as their Transport items are;
/// then Show Tempo Lane (Hide Tempo Lane while it shows).
fn ruler_menu(
    menu: &RulerMenu,
    enabled: bool,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> Vec<AnyElement> {
    let view = cx.entity().downgrade();
    let choose = |title: &'static str, kind: MapChange, picture: AppIcon| {
        let view = view.clone();
        CascadeEntry::Item {
            title: title.into(),
            checked: false,
            enabled,
            icon: None,
            pick: Rc::new(move |_, cx| {
                view.update(cx, |v, cx| v.ruler_menu_choose(kind, cx)).ok();
            }),
        }
        .with_icon(picture)
    };
    let toggle = {
        let view = view.clone();
        CascadeEntry::Item {
            title: if menu.tempo_shown {
                HIDE_TEMPO_LANE
            } else {
                SHOW_TEMPO_LANE
            }
            .into(),
            checked: false,
            enabled: true,
            icon: None,
            pick: Rc::new(move |_, cx| {
                view.update(cx, |v, cx| v.ruler_menu_tempo_lane(cx)).ok();
            }),
        }
    };
    let items = vec![
        choose(INSERT_TEMPO_CHANGE, MapChange::Tempo, AppIcon::TempoInsert),
        choose(INSERT_METER_CHANGE, MapChange::Meter, AppIcon::MeterInsert),
        toggle,
    ];
    cascade(
        "ruler-menu",
        items,
        &[],
        Some(menu.at),
        Rc::new(|_, _, _| {}),
        Rc::new(move |_, cx| {
            view.update(cx, |v, cx| {
                v.arrangement.ruler_menu = None;
                cx.notify();
            })
            .ok();
        }),
        scope,
    )
}

/// A menu's list, its rows recorded in `scope`'s window (`popup_list`).
pub(crate) fn menu_list(id: &'static str, scope: &RegistryScope) -> PopupList {
    let frame = div()
        .id(id)
        .flex()
        .flex_col()
        .min_w(px(160.))
        .py_1()
        .bg(rgb(bar_colors::list()))
        .border_1()
        .border_color(bar_colors::border())
        .round_md()
        .shadow_md()
        .text_color(rgb(bar_colors::text()));
    popup_list(frame, scope)
}

pub(crate) fn menu_separator() -> AnyElement {
    div()
        .h(px(1.))
        .my_1()
        .bg(bar_colors::border())
        .into_any_element()
}

/// A tool bar button showing `text`, recorded as a `button` labelled
/// `label` with `value` and `selected`.
pub(crate) fn bar_button(
    id: impl Into<gpui::ElementId>,
    text: &str,
    label: &str,
    width: f32,
    on: bool,
    value: Option<&str>,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    bar_button_frame(id, width, on)
        .child(text.to_owned())
        .child(scope.control_selected("button", label, true, value, on && value.is_none()))
}

/// A tool bar menu button (Swift `Menu`): `text` on a `width` points wide
/// button, recorded as a `menu` labelled `label` with `value`.
fn menu_button(
    id: &'static str,
    text: &str,
    label: &str,
    width: f32,
    value: &str,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    bar_button_frame(id, width, false)
        .child(text.to_owned())
        .child(scope.control_with("menu", label, true, Some(value), false))
}

/// The tool bar's button without its content: the caller adds that and
/// the control record.
fn bar_button_frame(
    id: impl Into<gpui::ElementId>,
    width: f32,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .h(px(24.))
        .w(px(width))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .round_md()
        .cursor_pointer()
        .text_xs()
        .bg(rgb(bar_colors::button()))
        .text_color(rgb(bar_colors::text()))
        .when(on, crate::transport_bar::chosen)
}

/// A tool segment's width: the icon with its padding.
pub(crate) const TOOL_SEGMENT: f32 = 34.;

/// As [`bar_button`], showing `icon` alone; `label` is its name and its
/// hover title.
pub(crate) fn bar_icon_button(
    id: impl Into<gpui::ElementId>,
    icon: AppIcon,
    label: &str,
    width: f32,
    on: bool,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    bar_icon_toggle(id, icon, label, width, on, None, None, scope)
}

/// What an icon-only bar button says under the pointer: its `help`, else
/// its `label`.
pub fn bar_icon_title(label: &str, help: Option<&str>) -> String {
    help.unwrap_or(label).to_owned()
}

/// As [`bar_button`] (`on` and `value`), showing `icon` alone; the hover
/// title is `help`, else `label`. Records exactly what `bar_button`
/// records: a `button` named `label`, with `value` and, without a value,
/// `selected` as `on`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bar_icon_toggle(
    id: impl Into<gpui::ElementId>,
    icon: AppIcon,
    label: &str,
    width: f32,
    on: bool,
    value: Option<&str>,
    help: Option<&str>,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    let face = icons::icon(scope, icon, icons::SIZE);
    crate::sheet_host::with_help(bar_button_frame(id, width, on), bar_icon_title(label, help))
        .child(face)
        .child(scope.control_selected("button", label, true, value, on && value.is_none()))
}

/// As [`bar_button`], with `icon` and 4 points before `text`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bar_icon_text_button(
    id: impl Into<gpui::ElementId>,
    icon: AppIcon,
    text: &str,
    label: &str,
    width: f32,
    on: bool,
    value: Option<&str>,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    let face = icons::icon(scope, icon, icons::SIZE);
    bar_button_frame(id, width, on)
        .gap(px(4.))
        .child(face)
        .child(text.to_owned())
        .child(scope.control_selected("button", label, true, value, on && value.is_none()))
}

/// The segmented tool picker (Swift `Picker("Tool")`, labels hidden): one
/// icon button per tool of `tools`, the current one selected. The
/// arrangement's tool bar offers all four ([`Tool::ALL`]), the piano
/// roll's bar the editors' three ([`Tool::EDITOR`]); they share the tool.
pub(crate) fn tool_picker(
    id: &'static str,
    tools: &[Tool],
    current: Tool,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> gpui::Div {
    let mut picker = div().flex().flex_row().flex_none().gap(px(1.));
    for &tool in tools {
        picker = picker.child(
            bar_icon_button(
                (id, tool as usize),
                AppIcon::of_tool(tool),
                tool.title(),
                TOOL_SEGMENT,
                current == tool,
                scope,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.with_model(cx, |d| d.set_tool(tool));
            })),
        );
    }
    picker
}

/// The arrangement tool bar (Swift `ArrangementBar`, its tool, snap and
/// zoom parts): the tool picker, the Snap toggle and its division menu,
/// then the zoom buttons.
pub(crate) fn toolbar(
    state: ToolbarState,
    open: OpenMenus,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let picker = tool_picker("tool", &Tool::ALL, state.tool, scope, cx);
    let back = state.back.as_deref().map(|title| {
        crate::sheet_host::with_help(
            bar_button("back", title, title, 100., false, None, scope),
            vizdaw_app::references::BACK_HELP,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.with_model(cx, |d| d.back());
        }))
    });
    let snap = state.snap;
    let toggle = bar_button(
        "snap",
        SNAP,
        SNAP,
        52.,
        snap.enabled,
        Some(if snap.enabled { "on" } else { "off" }),
        scope,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.with_model(cx, |d| {
            d.update_layout(|l| l.snap.enabled = !l.snap.enabled)
        });
    }));
    let title = snap.division.title();
    let mut division = bar_button("division", title, title, 70., false, None, scope).on_click(
        cx.listener(|this, _, _, cx| {
            this.arrangement.toggle_menu(BarMenu::Division);
            cx.notify();
        }),
    );
    if open.division {
        division = division.children(division_menu(snap, &mut scope.container(), window, cx));
    }
    let rule = state.block_rule.title();
    let mut blocks = menu_button(
        "blocks",
        &format!("{BLOCKS}: {rule}"),
        BLOCKS,
        210.,
        &rule,
        scope,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.arrangement.toggle_menu(BarMenu::Blocks);
        cx.notify();
    }));
    if open.blocks {
        let items = BlockRuleSetting::CHOICES
            .into_iter()
            .map(|c| (c.title(), c == state.block_rule, Pick::Rule(c)))
            .collect();
        blocks = blocks.children(choice_menu(
            "blocks-menu",
            items,
            &mut scope.container(),
            window,
            cx,
        ));
    }
    let mode = state.light_mode.title();
    let mut light = menu_button(
        "light",
        &format!("{LIGHT}: {mode}"),
        LIGHT,
        140.,
        mode,
        scope,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.arrangement.toggle_menu(BarMenu::Light);
        cx.notify();
    }));
    if open.light {
        let items = LightMode::ALL
            .into_iter()
            .map(|m| (m.title().to_owned(), m == state.light_mode, Pick::Light(m)))
            .collect();
        light = light.children(choice_menu(
            "light-menu",
            items,
            &mut scope.container(),
            window,
            cx,
        ));
    }
    let follow = bar_icon_toggle(
        "follow",
        AppIcon::Follow,
        FOLLOW,
        TOOL_SEGMENT,
        state.follow,
        Some(if state.follow { "on" } else { "off" }),
        None,
        scope,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.with_model(cx, |d| d.update_layout(|l| l.follow = !l.follow));
    }));
    let zoom_out = transport_bar::cluster_button(
        "zoom-out",
        Face::Icon(AppIcon::ZoomOut),
        ZOOM_OUT,
        Some(ZOOM_OUT),
        true,
        bar_colors::button(),
        scope,
    )
    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(ZOOM_STEP, cx)));
    let zoom_in = transport_bar::cluster_button(
        "zoom-in",
        Face::Icon(AppIcon::ZoomIn),
        ZOOM_IN,
        Some(ZOOM_IN),
        true,
        bar_colors::button(),
        scope,
    )
    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1. / ZOOM_STEP, cx)));
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .justify_end()
        .gap(px(4.))
        .px(px(8.))
        .h(px(TOOLBAR_HEIGHT))
        .bg(rgb(bar_colors::bar()))
        .children(back)
        .child(picker)
        .child(toggle)
        .child(division)
        .children(state.show_block_rule.then_some(blocks))
        .child(light)
        .child(follow)
        .child(div().flex_1())
        .child(zoom_out)
        .child(zoom_in)
        .into_any_element()
}

/// What a Blocks or Light menu item sets.
#[derive(Clone, Copy)]
enum Pick {
    Rule(BlockRuleSetting),
    Light(LightMode),
}

/// The Blocks or Light menu (Swift's `Menu` of plain buttons): one item
/// per `(title, current, pick)`, the current one ticked. A pick closes
/// the menu and sets the layout.
fn choice_menu(
    id: &'static str,
    items: Vec<(String, bool, Pick)>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> Vec<AnyElement> {
    let size = window.viewport_size();
    let backdrop = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id((id, usize::MAX))
                .w(size.width)
                .h(size.height)
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                    this.arrangement.close_menus();
                    cx.notify();
                })),
        ),
    )
    .with_priority(1)
    .into_any_element();
    let mut list = menu_list(id, scope);
    for (row, (title, current, pick)) in items.into_iter().enumerate() {
        list = list.row(
            div()
                .id((id, row))
                .relative()
                .px_3()
                .py_1()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(bar_colors::button())))
                .child(format!("{}{title}", if current { "\u{2713} " } else { "" }))
                .child(scope.control_selected("menuitem", &title, true, None, current))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.arrangement.close_menus();
                    this.with_model(cx, |m| {
                        m.update_layout(|l| match pick {
                            Pick::Rule(r) => l.block_rule = r,
                            Pick::Light(mode) => l.light_mode = mode,
                        })
                    });
                })),
            current,
        );
    }
    let list = div()
        .absolute()
        .top_full()
        .left_0()
        .child(deferred(popup_anchor().child(list)).with_priority(2))
        .into_any_element();
    vec![backdrop, list]
}

/// The division menu (Swift's `Menu(snap.division.title)`): the note
/// values, then the Triplet and Dotted toggles.
fn division_menu(
    snap: Snap,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> Vec<AnyElement> {
    let size = window.viewport_size();
    let backdrop = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("division-backdrop")
                .w(size.width)
                .h(size.height)
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                    this.arrangement.division_open = false;
                    cx.notify();
                })),
        ),
    )
    .with_priority(1)
    .into_any_element();
    let mut list = menu_list("division-menu", scope);
    for d in Division::ALL {
        let current = snap.division == d;
        list = list.row(
            div()
                .id(("division-item", d as usize))
                .relative()
                .px_3()
                .py_1()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(bar_colors::button())))
                .child(format!(
                    "{}{}",
                    if current { "\u{2713} " } else { "" },
                    d.title()
                ))
                .child(scope.control_selected("menuitem", d.title(), true, None, current))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.arrangement.division_open = false;
                    this.with_model(cx, |m| m.update_layout(|l| l.snap.division = d));
                })),
            current,
        );
    }
    list = list.child(menu_separator());
    for (row, (title, on)) in [(TRIPLET, snap.triplet), (DOTTED, snap.dotted)]
        .into_iter()
        .enumerate()
    {
        list = list.child(
            div()
                .id(("division-toggle", row))
                .relative()
                .px_3()
                .py_1()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(bar_colors::button())))
                .child(format!("{}{title}", if on { "\u{2713} " } else { "    " }))
                .child(scope.control_with(
                    "menuitem",
                    title,
                    true,
                    Some(if on { "on" } else { "off" }),
                    false,
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.arrangement.division_open = false;
                    this.with_model(cx, |m| {
                        m.update_layout(|l| {
                            if title == TRIPLET {
                                l.snap.triplet = !l.snap.triplet;
                            } else {
                                l.snap.dotted = !l.snap.dotted;
                            }
                        })
                    });
                })),
        );
    }
    let list = div()
        .absolute()
        .top_full()
        .left_0()
        .child(deferred(popup_anchor().child(list)).with_priority(2))
        .into_any_element();
    vec![backdrop, list]
}

/// What the canvas draws of the document: only the rows in view, their
/// blocks and events shared with the document, not copied.
pub struct ArrangementState {
    pub rows: Vec<RowState>,
    /// The shown sequence's meter, its bar table built once a frame.
    pub bars: MeterBars,
    pub selection: Option<TickRange>,
    /// The loop brace: the range shown, and whether it is in the accent
    /// (set, with Loop on) rather than dimmed.
    pub brace: Option<(TickRange, bool)>,
    pub selected_events: Vec<u64>,
    /// The playhead's tick, when the transport is on the shown sequence.
    pub playhead: Option<f64>,
    /// Playing the shown sequence.
    pub playing: bool,
    /// The takes being recorded on the rows in view, as the record poll
    /// holds them.
    pub takes: Vec<TakeState>,
    /// The view the record poll cuts the takes from.
    pub take_view: Option<TakeView>,
    /// How the blocks are drawn (light: outlines only).
    pub light_mode: LightMode,
    /// The view follows the playhead (the layout's Follow).
    pub follow: bool,
    /// Regions show their handles with the Arrow only.
    pub tool: Tool,
    /// Insert Tempo Change and Insert Meter Change can run: the ruler
    /// menu's items are enabled as Transport's are (not while recording).
    pub map_changes: bool,
    /// The open automation lanes in view.
    pub lanes: Vec<LaneRowState>,
    /// The selected lane points (event IDs).
    pub lane_selection: BTreeSet<u64>,
    /// The shown sequence's tempo map, which a lane's curves follow (the
    /// default map when no lane is in view).
    pub tempo: TempoMap,
    /// A lane rubber band in progress: its corners in body points.
    pub lane_band: Option<((f32, f32), (f32, f32))>,
    /// The tempo lane under the ruler, when it shows.
    pub tempo_lane: Option<TempoLaneState>,
}

/// The tempo lane as drawn.
pub struct TempoLaneState {
    /// The tempo map as drawn (a move, shift or bend in progress shows).
    pub rows: Vec<TempoPointRow>,
    /// The BPM at the line's bottom and top.
    pub range: (f64, f64),
    /// A Pencil stroke in progress: ticks and BPM.
    pub stroke: Vec<(i64, f64)>,
}

impl TempoLaneState {
    /// `doc`'s tempo lane for sequence `seq`, when it shows.
    fn of(doc: &DocumentModel, seq: Option<u64>) -> Option<Self> {
        let seq = seq.filter(|_| doc.tempo_lane_shown())?;
        let stroke = match doc.tempo_drag_state().filter(|d| d.seq == seq) {
            Some(d) => match &d.kind {
                TempoDragKind::Draw { points } => points.clone(),
                _ => vec![],
            },
            None => vec![],
        };
        Some(TempoLaneState {
            rows: doc.tempo_lane_rows(seq),
            range: doc.tempo_lane_range(seq),
            stroke,
        })
    }
}

/// One open automation lane's row.
pub struct LaneRowState {
    /// Its display row.
    pub index: usize,
    pub lane: u64,
    pub slot: usize,
    pub target: AutomationTargetRow,
    /// Its tree label: "Fader · Synth automation on Chords".
    pub label: String,
    /// Its points as drawn (a move, shift or bend in progress shows).
    pub points: Vec<LanePoint>,
    /// With no points, the flat line's value (Ruling L2).
    pub level: Option<f64>,
    /// A Pencil stroke in progress on it: ticks and values.
    pub stroke: Vec<(i64, f64)>,
    /// Its track's blocks, drawn faint behind the line.
    pub blocks: Arc<[BlockRow]>,
    /// Its track's colour.
    pub colour: Hsla,
    /// Its track is Co-Producer's: the lane carries the edge.
    pub co_producer: bool,
}

/// The tree label of an automation lane's row in the canvas.
pub fn lane_row_label(track: &str, title: &str) -> String {
    format!("{title} automation on {track}")
}

/// A take being recorded on row `index`, with its pieces' rows.
pub struct TakeState {
    pub index: usize,
    pub take: GrowingTake,
    pub pieces: Arc<[HeldPiece]>,
}

/// A waveform a frame drew: whose (`take` or `region`), its rect in
/// canvas points and its rows.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnWave {
    pub kind: &'static str,
    pub wave: Rect,
    pub rows: Arc<OverviewRows>,
}

/// A block a frame drew: its rect in canvas points, its label, its mini
/// notes, and whether it is a looped region's repeat.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnBlock {
    pub rect: Rect,
    pub label: Option<String>,
    pub notes: Vec<Rect>,
    /// The step mark of a pattern's box (empty: none).
    pub mark: Vec<Rect>,
    /// A looped region's lighter repeat (MIDI regions Task 18).
    pub ghost: bool,
}

/// A looped region's repeat spans `[start, end)` in ticks.
pub type GhostSpans = Arc<[(i64, i64)]>;

/// One track's row.
pub struct RowState {
    /// Its place among the shown sequence's tracks.
    pub index: usize,
    pub name: String,
    pub blocks: Arc<[BlockRow]>,
    /// The lighter repeats after each looped MIDI region's box: the
    /// block's index and each repeat's span (MIDI regions Task 18).
    pub ghosts: Vec<(usize, GhostSpans)>,
    pub events: Arc<[EventRow]>,
    /// What its patterns play.
    pub patterns: Arc<LanePatterns>,
    /// Its audio regions near the view, with their names and waveforms
    /// as held.
    pub regions: Vec<RegionState>,
    /// Its strip's colour, which its blocks and regions take whether the
    /// colour bars show or not (Swift `ArrangementView.tint`).
    pub tint: Option<Bar>,
    /// Co-Producer added the track: its row gets the wash and edge
    /// (spec §8 C1).
    pub co_producer: bool,
}

/// An audio region as drawn: its row, its name and its waveform (and,
/// placed by Stop, the take's last rows until its own are held).
pub struct RegionState {
    pub row: EventRow,
    pub name: String,
    pub look: WaveLook,
    pub handover: Option<Arc<[HeldPiece]>>,
}

impl ArrangementState {
    /// Nothing to draw (no document).
    pub fn empty() -> Self {
        ArrangementState {
            rows: vec![],
            bars: MeterBars::new(&[]),
            selection: None,
            brace: None,
            selected_events: vec![],
            playhead: None,
            playing: false,
            takes: vec![],
            take_view: None,
            light_mode: LightMode::Auto,
            follow: true,
            tool: Tool::Arrow,
            map_changes: false,
            lanes: vec![],
            lane_selection: BTreeSet::new(),
            tempo: TempoMap::default(),
            lane_band: None,
            tempo_lane: None,
        }
    }

    /// The `visible` tracks of `doc`'s shown sequence, with `transport`'s
    /// playhead at `now` (extrapolated from the last poll while playing),
    /// and the audio regions near a view of `axis` `width` points wide
    /// (all of them before the width is known).
    pub fn of(
        doc: &DocumentModel,
        transport: Option<&TransportModel>,
        now: Instant,
        visible: std::ops::Range<usize>,
        axis: &TimeAxis,
        width: f32,
    ) -> Self {
        let seq = doc.selected_seq();
        let lanes = doc.lanes();
        // `visible` and every index are display rows: a track's row is
        // below the lanes of the tracks above it.
        let display = doc.arrange_rows();
        let row_of = |lane: u64| {
            display
                .iter()
                .position(|r| *r == DisplayRow::Track { lane })
        };
        let near = (width > 0.).then(|| (axis.tick_at(-width), axis.tick_at(2. * width)));
        let mut media = None;
        let takes = doc
            .held_takes()
            .iter()
            .filter_map(|h| {
                let index = row_of(h.take.lane)?;
                visible.contains(&index).then(|| TakeState {
                    index,
                    take: h.take,
                    pieces: h.pieces.clone(),
                })
            })
            .collect();
        let (indices, shown): (Vec<usize>, Vec<LaneRow>) = display
            .iter()
            .enumerate()
            .filter(|(i, _)| visible.contains(i))
            .filter_map(|(i, r)| match r {
                DisplayRow::Track { lane } => {
                    lanes.iter().find(|l| l.id == *lane).map(|l| (i, l.clone()))
                }
                DisplayRow::Automation { .. } => None,
            })
            .unzip();
        // The tints show with the colour bars off (Swift
        // `LaneHeaderView.swift:21`); no mixer, no tints.
        let tints = match doc.mixer() {
            Some(m) => lane_bars(&shown, m.destinations(), &m.snapshot().strips, true),
            None => vec![None; shown.len()],
        };
        let rows = shown
            .iter()
            .zip(indices)
            .zip(tints)
            .map(|((l, index), tint)| {
                let blocks = doc.blocks(l.id);
                // Mini notes and audio regions are read from the rows.
                let sketched = blocks.iter().any(|b| b.kind != BlockKind::Reference);
                let events = if sketched {
                    doc.shown_lane_events(l.id)
                } else {
                    Arc::from([])
                };
                let patterns = if blocks.iter().any(|b| b.pattern) {
                    doc.shown_lane_patterns(l.id)
                } else {
                    Arc::default()
                };
                let regions = events
                    .iter()
                    .filter(|e| e.kind == EventKindRow::AudioRegion)
                    .filter(|e| {
                        near.is_none_or(|(from, to)| {
                            e.tick < to && e.tick.saturating_add(e.duration.max(0)) >= from
                        })
                    })
                    .map(|e| {
                        let rows = media.get_or_insert_with(|| doc.media_rows());
                        let file = e
                            .media
                            .and_then(|id| rows.iter().find(|m| m.id == id))
                            .map(|m| m.name.as_str());
                        RegionState {
                            row: e.clone(),
                            name: region_name(e, file),
                            look: doc.region_wave_in(e, rows, axis.ticks_per_point()),
                            handover: doc.handed_over_take(l.id, e.tick),
                        }
                    })
                    .collect();
                let ghosts = blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.kind == BlockKind::MidiRegion && b.loops != 1)
                    .map(|(at, b)| (at, doc.loop_ghosts(l.id, b)))
                    .filter(|(_, g)| !g.is_empty())
                    .collect();
                RowState {
                    index,
                    name: l.name.clone(),
                    events,
                    patterns,
                    ghosts,
                    blocks,
                    regions,
                    tint,
                    co_producer: l.co_producer,
                }
            })
            .collect();
        let bars = MeterBars::new(
            seq.and_then(|s| doc.sequence_info(s))
                .map_or(&[][..], |i| i.meter.as_slice()),
        );
        let (lanes, tempo, lane_band) = Self::lanes_of(doc, &display, &visible);
        // Only of the lanes in view: a long recording has many points.
        let lane_selection = lanes
            .iter()
            .flat_map(|l| &l.points)
            .filter_map(|p| p.id)
            .filter(|id| doc.is_event_selected(*id))
            .collect();
        let (playhead, playing) = match transport {
            Some(t) if seq.is_some() && t.state().seq == seq => {
                let tick = if t.clock().last().is_some() {
                    t.clock().tick_at(now)
                } else {
                    t.state().tick
                };
                (Some(tick as f64), t.state().playing)
            }
            _ => (None, false),
        };
        ArrangementState {
            rows,
            bars,
            selection: doc.selection().time_range,
            brace: seq.and_then(|q| doc.loop_brace(q)),
            selected_events: doc.selection().events.clone(),
            playhead,
            playing,
            takes,
            take_view: doc.take_view(),
            light_mode: doc.layout().light_mode,
            follow: doc.layout().follow,
            tool: doc.tool(),
            map_changes: vizdaw_app::commands::enabled(MapChange::Tempo.command_id(), doc),
            lanes,
            lane_selection,
            tempo,
            lane_band,
            tempo_lane: TempoLaneState::of(doc, seq),
        }
    }

    /// The open lanes among display rows `visible` of `doc`, with the
    /// tempo map they follow and a rubber band in progress.
    #[allow(clippy::type_complexity)]
    fn lanes_of(
        doc: &DocumentModel,
        display: &[DisplayRow],
        visible: &std::ops::Range<usize>,
    ) -> (
        Vec<LaneRowState>,
        TempoMap,
        Option<((f32, f32), (f32, f32))>,
    ) {
        let open: Vec<(usize, u64, usize, AutomationTargetRow)> = display
            .iter()
            .enumerate()
            .filter(|(i, _)| visible.contains(i))
            .filter_map(|(i, r)| match *r {
                DisplayRow::Automation { lane, slot, target } => Some((i, lane, slot, target)),
                DisplayRow::Track { .. } => None,
            })
            .collect();
        let Some(seq) = doc.selected_seq().filter(|_| !open.is_empty()) else {
            return (vec![], TempoMap::default(), None);
        };
        let tempo = doc
            .sequence_info(seq)
            .map(|i| tempo_map_of(&i.tempo))
            .unwrap_or_default();
        let lanes = doc.lanes();
        let names = doc.automation_targets();
        // A lane takes its track's strip colour, else the track's swatch.
        let colour_of = |lane: u64| {
            let (i, row) = lanes.iter().enumerate().find(|(_, l)| l.id == lane)?;
            let tint = doc.mixer().and_then(|m| {
                lane_bars(
                    std::slice::from_ref(row),
                    m.destinations(),
                    &m.snapshot().strips,
                    true,
                )[0]
            });
            Some(match tint {
                Some(b) => Hsla::from(crate::strip_palette::tokens().resolve(b)),
                None => Hsla::from(rgb(colors::swatch(i))),
            })
        };
        let drag = doc.lane_drag_state();
        let mut band = None;
        let rows = open
            .into_iter()
            .map(|(index, lane, slot, target)| {
                let points = doc.lane_points(seq, lane, slot);
                let level = if points.is_empty() {
                    doc.arrange_lane_level(target)
                } else {
                    None
                };
                let mine = drag.filter(|d| (d.seq, d.lane, d.slot) == (seq, lane, slot));
                let stroke = match mine.map(|d| &d.kind) {
                    Some(LaneDragKind::Draw { points }) => points.clone(),
                    Some(LaneDragKind::Band { .. }) => {
                        band = mine.map(|d| (d.shown_from, d.to));
                        vec![]
                    }
                    _ => vec![],
                };
                let track_row = lanes.iter().find(|l| l.id == lane);
                let track = track_row.map_or("", |l| l.name.as_str());
                LaneRowState {
                    index,
                    lane,
                    slot,
                    target,
                    label: lane_row_label(track, &names.names.title(&target)),
                    points,
                    level,
                    stroke,
                    blocks: doc.blocks(lane),
                    colour: colour_of(lane).unwrap_or_else(|| Hsla::from(rgb(colors::swatch(0)))),
                    co_producer: track_row.is_some_and(|l| l.co_producer),
                }
            })
            .collect();
        (rows, tempo, band)
    }
}

/// The view's part of a frame: where it looks.
#[derive(Clone)]
struct Scene {
    axis: TimeAxis,
    geometry: Geometry,
    range: Option<TickRange>,
    /// The loop brace in the ruler's band, and whether it is bright.
    brace: Option<(TickRange, bool)>,
    /// A region trim's live preview: the moved edge's display row and
    /// tick.
    trim: Option<(usize, i64)>,
}

/// One frame, laid out in canvas points (y = 0 is the ruler's top).
struct Prepared {
    time: TimeLayer,
    separators: Vec<f32>,
    /// The Co-Producer rows' marks, under the blocks.
    marks: Vec<MarkRects>,
    blocks: Vec<BlockDraw>,
    /// The waveforms to ask for (not held for the slice in view).
    wants: Vec<RegionWant>,
    /// The takes being recorded, over the blocks.
    takes: Vec<TakeDraw>,
    /// The open automation lanes in view.
    lanes: Vec<LaneDraw>,
    /// A lane rubber band in progress, in canvas points.
    band: Option<Rect>,
    /// The tempo lane under the ruler, when it shows.
    tempo: Option<TempoDraw>,
    /// Outlines only: no fills, sketches, labels or regions.
    light: bool,
    /// A region trim's edge line, over the blocks.
    trim: Option<Rect>,
}

/// The tempo lane laid out for painting, in canvas points: drawn as an
/// automation lane is, in the accent.
struct TempoDraw {
    rect: Rect,
    line: Vec<(f32, f32)>,
    points: Vec<(f32, f32)>,
    stroke: Vec<(f32, f32)>,
}

/// An automation lane laid out for painting, in canvas points.
struct LaneDraw {
    /// Its track's blocks, drawn faint.
    blocks: Vec<Rect>,
    /// The line through its points (or its flat line).
    line: Vec<(f32, f32)>,
    /// No points: the flat line is dashed and faint.
    dashed: bool,
    /// Each point's centre, and whether it is selected.
    points: Vec<((f32, f32), bool)>,
    /// A Pencil stroke in progress.
    stroke: Vec<(f32, f32)>,
    colour: Hsla,
}

/// A lane point's square side.
const LANE_POINT: f32 = 6.;
/// An empty lane's dashes: drawn, then skipped.
const LANE_DASH: (f32, f32) = (4., 4.);

/// A take being recorded, laid out for painting: its body and its
/// pieces' waveforms.
struct TakeDraw {
    rect: Rect,
    waves: Vec<(Rect, Arc<OverviewRows>)>,
}

/// The time parts every editor canvas draws (Swift `EditorCanvas`): the
/// grid, the ruler's ticks and bar numbers, the selected range's shade
/// and the playhead, laid out in canvas points (y = 0 is the ruler's
/// top, the rows start at `RULER_HEIGHT`).
pub(crate) struct TimeLayer {
    width: f32,
    height: f32,
    grid: Vec<(f32, GridKind)>,
    ruler: Vec<(f32, GridKind)>,
    labels: Vec<(f32, String)>,
    shade: Option<(f32, f32)>,
    /// The loop brace's x, width and brightness.
    brace: Option<(f32, f32, bool)>,
    /// The playhead's x, when it shows.
    pub(crate) playhead: Option<f32>,
}

/// A rectangle in canvas points as window bounds, from the canvas origin.
pub(crate) fn canvas_rect(o: Point<Pixels>, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(o.x + px(x), o.y + px(y)), size(px(w), px(h)))
}

impl TimeLayer {
    /// The lines, labels, shade (`range`) and playhead (at tick
    /// `playhead`) of a canvas `width` × `height` showing `axis`.
    pub(crate) fn new(
        axis: &TimeAxis,
        bars: &MeterBars,
        width: f32,
        height: f32,
        range: Option<TickRange>,
        playhead: Option<f64>,
    ) -> Self {
        let w = width;
        let tpp = axis.ticks_per_point();
        let snap = |tick: i64| axis.x(tick).round();
        let grid = grid_lines_in(bars, axis.tick_at(-1.), axis.tick_at(w + 1.), tpp)
            .into_iter()
            .map(|l| (snap(l.tick), l.kind))
            .collect();
        let every = label_every(bar_length(&bars.first()), tpp);
        let lines = grid_lines_in(bars, axis.tick_at(-60.), axis.tick_at(w), tpp);
        let labels = lines
            .iter()
            .filter_map(|l| match l.kind {
                GridKind::Bar(n) if (n - 1).div_euclid(every) * every == n - 1 => {
                    Some((snap(l.tick) + 3., n.to_string()))
                }
                _ => None,
            })
            .collect();
        let ruler = lines.into_iter().map(|l| (snap(l.tick), l.kind)).collect();
        let shade = range.map(|r| {
            let x0 = axis.x(r.start);
            (x0, (axis.x(r.end) - x0).max(1.))
        });
        let playhead = playhead.and_then(|tick| {
            let x = ((tick - axis.origin() as f64) / tpp).round() as f32;
            (x >= -1. && x <= w + 1.).then_some(x)
        });
        TimeLayer {
            width,
            height,
            grid,
            ruler,
            labels,
            shade,
            brace: None,
            playhead,
        }
    }

    /// With the loop `brace` (its range, and whether it is bright) in the
    /// ruler's band.
    pub(crate) fn with_brace(mut self, axis: &TimeAxis, brace: Option<(TickRange, bool)>) -> Self {
        self.brace = brace.map(|(r, bright)| {
            let x = axis.x(r.start);
            (x, (axis.x(r.end) - x).max(2.), bright)
        });
        self
    }

    fn body_height(&self) -> f32 {
        (self.height - RULER_HEIGHT).max(0.)
    }

    /// The rows' area in window bounds.
    pub(crate) fn body(&self, o: Point<Pixels>) -> Bounds<Pixels> {
        canvas_rect(o, 0., RULER_HEIGHT, self.width, self.body_height())
    }

    /// Under the rows: the canvas colour and the grid lines.
    pub(crate) fn paint_grid(&self, o: Point<Pixels>, window: &mut Window) {
        let body_h = self.body_height();
        window.paint_quad(fill(self.body(o), rgb(colors::canvas())));
        for (x, kind) in &self.grid {
            let c = match kind {
                GridKind::Bar(_) => colors::bar_line(),
                GridKind::Beat => colors::beat_line(),
            };
            window.paint_quad(fill(canvas_rect(o, *x, RULER_HEIGHT, 1., body_h), c));
        }
    }

    /// Over the rows: the selected range's shade and the playhead.
    pub(crate) fn paint_overlay(&self, o: Point<Pixels>, window: &mut Window) {
        let body_h = self.body_height();
        if let Some((x, width)) = self.shade {
            window.paint_quad(fill(
                canvas_rect(o, x, RULER_HEIGHT, width, body_h),
                with_alpha(colors::selection(), colors::BODY_SHADE),
            ));
        }
        if let Some(x) = self.playhead {
            window.paint_quad(fill(
                canvas_rect(o, x, RULER_HEIGHT, 1., body_h),
                rgb(colors::playhead()),
            ));
        }
    }

    /// The ruler: shade, bar and beat ticks, bar numbers, its bottom line.
    pub(crate) fn paint_ruler(&self, o: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let w = self.width;
        let ruler = canvas_rect(o, 0., 0., w, RULER_HEIGHT);
        window.with_content_mask(Some(ContentMask { bounds: ruler }), |window| {
            window.paint_quad(fill(ruler, rgb(colors::ruler())));
            if let Some((x, width)) = self.shade {
                window.paint_quad(fill(
                    canvas_rect(o, x, 0., width, RULER_HEIGHT),
                    with_alpha(colors::selection(), colors::RULER_SHADE),
                ));
            }
            for (x, kind) in &self.ruler {
                let from = match kind {
                    GridKind::Bar(_) => RULER_HEIGHT * 0.35,
                    GridKind::Beat => RULER_HEIGHT * 0.7,
                };
                window.paint_quad(fill(
                    canvas_rect(o, *x, from, 1., RULER_HEIGHT - from),
                    rgb(colors::tick()),
                ));
            }
            for (x, text) in &self.labels {
                paint_text(
                    text,
                    o.x + px(*x),
                    o.y + px(2.),
                    colors::label(),
                    window,
                    cx,
                );
            }
            if let Some((x, width, bright)) = self.brace {
                let c = if bright {
                    colors::brace_bright()
                } else {
                    colors::brace_dim()
                };
                let (top, h) = (LoopBrace::BAND_TOP, RULER_HEIGHT - 1. - LoopBrace::BAND_TOP);
                window.paint_quad(fill(
                    canvas_rect(o, x, top, width, h),
                    with_alpha(c, colors::RULER_SHADE),
                ));
                for edge in [x, x + width - 2.] {
                    window.paint_quad(fill(canvas_rect(o, edge, top, 2., h), rgb(c)));
                }
            }
            window.paint_quad(fill(
                canvas_rect(o, 0., RULER_HEIGHT - 1., w, 1.),
                colors::separator(),
            ));
        });
    }
}

struct BlockDraw {
    rect: Rect,
    reference: bool,
    muted: bool,
    selected: bool,
    label: Option<String>,
    sketch: Vec<Rect>,
    /// A pattern's step mark, before its name.
    mark: Vec<Rect>,
    /// Outline only.
    light: bool,
    /// Its audio regions in view.
    regions: Vec<RegionDraw>,
    /// Its track's strip colour.
    tint: Option<Bar>,
    /// A looped region's repeat: drawn lighter, its outline dashed.
    ghost: bool,
}

impl Scene {
    /// Lays out the frame in `bounds` and records the visible blocks.
    fn prepare(
        &self,
        state: &ArrangementState,
        bounds: Bounds<Pixels>,
        recorder: &mut ChildRecorder,
    ) -> Prepared {
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let axis = &self.axis;
        let body = Rect {
            x: 0.,
            y: RULER_HEIGHT + self.geometry.top_band,
            width: w,
            height: (h - RULER_HEIGHT - self.geometry.top_band).max(0.),
        };

        let g = &self.geometry;
        let window_rect = |r: &Rect| {
            Bounds::new(
                point(bounds.origin.x + px(r.x), bounds.origin.y + px(r.y)),
                size(px(r.width), px(r.height)),
            )
        };
        let light = self.light(state, bounds);
        let mut separators = vec![];
        let mut marks = vec![];
        let mut blocks = vec![];
        for row in &state.rows {
            let i = row.index;
            let (top, height) = (RULER_HEIGHT + g.row_top(i), g.row_height(i));
            if top + height < RULER_HEIGHT + g.top_band || top > h {
                continue;
            }
            separators.push(top + height - 1.);
            // Co-Producer's row: wash and edge, recorded before its blocks.
            if row.co_producer {
                let m = mark_rects(
                    Rect {
                        x: 0.,
                        y: top,
                        width: w,
                        height,
                    },
                    MarkRow::Track,
                );
                record_mark(&m, recorder, &window_rect);
                marks.push(m);
            }
            // The row's blocks, then its regions (Swift
            // `ArrangementView.accessibilityItems`).
            let mut regions = vec![];
            for (at, b) in row.blocks.iter().enumerate() {
                let mut rect = g.block_rect(b, i, axis);
                rect.y += RULER_HEIGHT;
                // A looped region's repeats draw lighter after it, under
                // whatever follows; they are no blocks of their own.
                let spans = row.ghosts.iter().find(|(x, _)| *x == at);
                let mut drawn = None;
                if let Some((_, spans)) = spans {
                    let d = self.block(b, rect, row, state, light, (w, spans));
                    blocks.extend(self.ghosts(&d, spans, (b, i), &body));
                    drawn = Some(d);
                }
                if !rect.intersects(&body) {
                    continue;
                }
                let mut drawn =
                    drawn.unwrap_or_else(|| self.block(b, rect, row, state, light, (w, &[])));
                recorder.record(
                    "button",
                    &a11y_label_in(b, &row.name, &state.bars),
                    window_rect(&rect),
                    true,
                    drawn.selected,
                );
                if holds_audio(b) {
                    for r in row.regions.iter().filter(|r| b.events.contains(&r.row.id)) {
                        if let Some(d) = self.region(r, row, &body, state) {
                            regions.push((r, d.rect, d.selected, d.offline));
                            drawn.regions.push(d);
                        }
                    }
                }
                blocks.push(drawn);
            }
            for (r, rect, selected, offline) in regions {
                recorder.record_value(
                    "button",
                    &region_a11y_label(&r.row, &r.name, &row.name, &state.bars, offline),
                    window_rect(&rect),
                    selected,
                    r.look.state.as_str(),
                );
            }
        }
        // The automation lanes, after the tracks' blocks and regions.
        let mut lanes = vec![];
        for l in &state.lanes {
            let (top, height) = (RULER_HEIGHT + g.row_top(l.index), g.row_height(l.index));
            if top + height < RULER_HEIGHT + g.top_band || top > h {
                continue;
            }
            separators.push(top + height - 1.);
            let row = Rect {
                x: 0.,
                y: top,
                width: w,
                height,
            };
            if l.co_producer {
                let m = mark_rects(row, MarkRow::AutomationLane);
                record_mark(&m, recorder, &window_rect);
                marks.push(m);
            }
            recorder.record("group", &l.label, window_rect(&row), true, false);
            lanes.push(self.lane(l, top, w, &body, state));
        }
        let tempo = state.tempo_lane.as_ref().map(|t| {
            let d = self.tempo(t, w);
            recorder.record("group", TEMPO_LANE, window_rect(&d.rect), true, false);
            d
        });
        let band = state.lane_band.map(|((x0, y0), (x1, y1))| Rect {
            x: x0.min(x1),
            y: RULER_HEIGHT + y0.min(y1),
            width: (x1 - x0).abs(),
            height: (y1 - y0).abs(),
        });
        // The takes being recorded (Swift `drawGrowingTakes`), after the
        // rows' blocks and regions.
        let mut takes = vec![];
        for t in state.takes.iter() {
            let (x, width) = t.take.x_span(axis);
            let inset = Geometry::BLOCK_INSET + 1.;
            let rect = Rect {
                x,
                y: RULER_HEIGHT + g.row_top(t.index) + inset,
                width,
                height: (g.row_height(t.index) - 2. * inset).max(1.),
            };
            if rect.intersection(&body).is_none() {
                continue;
            }
            recorder.record("image", RECORDING_TAKE, window_rect(&rect), true, false);
            let waves = t
                .pieces
                .iter()
                .map(|p| {
                    let wave = wave_rect(rect, axis.x(p.from_tick), axis.x(p.to_tick));
                    (wave, p.rows.clone())
                })
                .collect();
            takes.push(TakeDraw { rect, waves });
        }
        let time = TimeLayer::new(axis, &state.bars, w, h, self.range, state.playhead)
            .with_brace(axis, self.brace);
        // A trim in progress: a line where the moved edge lands, as tall
        // as its row's boxes.
        let trim = self.trim.map(|(row, tick)| Rect {
            x: axis.x(tick),
            y: RULER_HEIGHT + self.geometry.row_top(row) + Geometry::BLOCK_INSET,
            width: 1.,
            height: (self.geometry.row_height(row) - 2. * Geometry::BLOCK_INSET).max(1.),
        });
        Prepared {
            time,
            separators,
            marks,
            blocks,
            wants: self.wants(state, bounds),
            takes,
            lanes,
            band,
            tempo,
            light,
            trim,
        }
    }

    /// The tempo lane `t` in the band under the ruler, `w` points wide:
    /// its line (`curve_path`, by ticks) and its points, placed as the
    /// model's hit test places them (`tempo_lane_view`).
    fn tempo(&self, t: &TempoLaneState, w: f32) -> TempoDraw {
        let axis = &self.axis;
        let band = self.geometry.top_band;
        let view = LaneView {
            axis: *axis,
            top: RULER_HEIGHT + LANE_INSET,
            height: (band - 2. * LANE_INSET).max(1.),
            min: t.range.0,
            max: t.range.1,
        };
        let points = tempo_points(&t.rows);
        let line = curve_path(&points, &view, &tempo_map_of(&t.rows), w, true);
        let reach = LANE_POINT;
        let marks = points
            .iter()
            .map(|p| (axis.x(p.tick), view.y(p.value)))
            .filter(|(x, _)| *x >= -reach && *x <= w + reach)
            .collect();
        let stroke = t
            .stroke
            .iter()
            .map(|&(tick, v)| (axis.x(tick), view.y(v)))
            .collect();
        TempoDraw {
            rect: Rect {
                x: 0.,
                y: RULER_HEIGHT,
                width: w,
                height: band,
            },
            line,
            points: marks,
            stroke,
        }
    }

    /// Lane `l` with its row's top at canvas y `top`, `w` points wide: the
    /// faint blocks of its track, its line (`curve_path`) and its points;
    /// with no points, the flat line at its level, dashed.
    fn lane(
        &self,
        l: &LaneRowState,
        top: f32,
        w: f32,
        body: &Rect,
        state: &ArrangementState,
    ) -> LaneDraw {
        let (g, axis) = (&self.geometry, &self.axis);
        // As the model's hit test places it (`arrange_lane_view`), in
        // canvas points.
        let view = LaneView {
            axis: *axis,
            top: top + LANE_INSET,
            height: (g.row_height(l.index) - 2. * LANE_INSET).max(1.),
            min: 0.,
            max: 1.,
        };
        let blocks = l
            .blocks
            .iter()
            .filter_map(|b| {
                let mut r = g.block_rect(b, l.index, axis);
                r.y += RULER_HEIGHT;
                r.intersects(body).then_some(r)
            })
            .collect();
        let (line, dashed) = match l.level {
            Some(v) if l.points.is_empty() => {
                let y = view.y(v);
                (vec![(0., y), (w, y)], true)
            }
            _ => (curve_path(&l.points, &view, &state.tempo, w, false), false),
        };
        let reach = LANE_POINT;
        let points = l
            .points
            .iter()
            .filter_map(|p| {
                let x = axis.x(p.tick);
                (x >= -reach && x <= w + reach).then(|| {
                    let on = p.id.is_some_and(|id| state.lane_selection.contains(&id));
                    ((x, view.y(p.value)), on)
                })
            })
            .collect();
        let stroke = l
            .stroke
            .iter()
            .map(|&(t, v)| (axis.x(t), view.y(v)))
            .collect();
        LaneDraw {
            blocks,
            line,
            dashed,
            points,
            stroke,
            colour: l.colour,
        }
    }

    /// Whether the frame in `bounds` draws light: the blocks whose rect
    /// meets the body, counted before any is built.
    fn light(&self, state: &ArrangementState, bounds: Bounds<Pixels>) -> bool {
        if self.mode_is_fixed(state) {
            return is_light(state.light_mode, 0);
        }
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let body = Rect {
            x: 0.,
            y: RULER_HEIGHT + self.geometry.top_band,
            width: w,
            height: (h - RULER_HEIGHT - self.geometry.top_band).max(0.),
        };
        let g = &self.geometry;
        let mut count = 0;
        for row in &state.rows {
            let top = RULER_HEIGHT + g.row_top(row.index);
            if top + g.row_height(row.index) < RULER_HEIGHT + g.top_band || top > h {
                continue;
            }
            count += row
                .blocks
                .iter()
                .filter(|b| {
                    let mut rect = g.block_rect(b, row.index, &self.axis);
                    rect.y += RULER_HEIGHT;
                    rect.intersects(&body)
                })
                .count();
        }
        is_light(state.light_mode, count)
    }

    /// The mode does not depend on the count (On or Off).
    fn mode_is_fixed(&self, state: &ArrangementState) -> bool {
        state.light_mode != LightMode::Auto
    }

    /// The waveforms the regions in view in `bounds` need read (not held
    /// for the slice in view), as [`Self::prepare`] lays them out.
    fn wants(&self, state: &ArrangementState, bounds: Bounds<Pixels>) -> Vec<RegionWant> {
        if self.light(state, bounds) {
            return vec![];
        }
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let body = Rect {
            x: 0.,
            y: RULER_HEIGHT + self.geometry.top_band,
            width: w,
            height: (h - RULER_HEIGHT - self.geometry.top_band).max(0.),
        };
        let g = &self.geometry;
        let mut wants = vec![];
        for row in &state.rows {
            let i = row.index;
            let (top, height) = (RULER_HEIGHT + g.row_top(i), g.row_height(i));
            if top + height < RULER_HEIGHT + g.top_band || top > h {
                continue;
            }
            for b in row.blocks.iter().filter(|b| holds_audio(b)) {
                let mut rect = g.block_rect(b, i, &self.axis);
                rect.y += RULER_HEIGHT;
                if !rect.intersects(&body) {
                    continue;
                }
                wants.extend(
                    row.regions
                        .iter()
                        .filter(|r| b.events.contains(&r.row.id))
                        .filter_map(|r| self.region_want(r, i, &body)),
                );
            }
        }
        wants
    }

    /// Region `e` of row `i`'s rect in canvas points.
    fn region_rect(&self, e: &EventRow, i: usize) -> Rect {
        let r = self.geometry.region_rect(e, i, &self.axis);
        Rect {
            y: r.y + RULER_HEIGHT,
            ..r
        }
    }

    /// The read audio region `r` of row `i` needs when it shows in `body`
    /// and its rows for the slice in view are not held (offline: none).
    fn region_want(&self, r: &RegionState, i: usize, body: &Rect) -> Option<RegionWant> {
        let axis = &self.axis;
        let e = &r.row;
        self.region_rect(e, i).intersection(body)?;
        if r.look.state == WaveState::Offline {
            return None;
        }
        // The visible ticks, in ticks so a scroll that keeps the whole
        // region in view asks nothing new.
        let end = e.tick.saturating_add(e.duration.max(0));
        let from = e.tick.max(axis.tick_at(body.x));
        let to = end.min(axis.tick_at(body.max_x())).max(from + 1);
        let width = ((to - from) as f64 / axis.ticks_per_point()) as f32;
        let visible = TickRange {
            start: from,
            end: to,
        };
        Slice::of(visible, width)
            .is_some_and(|s| r.look.needs(s))
            .then(|| RegionWant {
                region: e.clone(),
                visible,
                width,
            })
    }

    /// Audio region `r` of row `i`, when it shows in `body` (what it
    /// needs read: [`Self::region_want`]).
    fn region(
        &self,
        r: &RegionState,
        row: &RowState,
        body: &Rect,
        state: &ArrangementState,
    ) -> Option<RegionDraw> {
        let axis = &self.axis;
        let e = &r.row;
        let rect = self.region_rect(e, row.index);
        rect.intersection(body)?;
        let offline = r.look.state == WaveState::Offline;
        let drawable = |rows: &OverviewRows| {
            matches!(
                rows.state,
                OverviewStateRow::Ready | OverviewStateRow::Coarse
            )
        };
        let wave = match r.look.held.as_ref().filter(|h| drawable(&h.rows)) {
            _ if offline => vec![],
            Some(h) => vec![(
                wave_rect(rect, axis.x(h.slice.from_tick), axis.x(h.slice.to_tick)),
                h.rows.clone(),
            )],
            // Placed by Stop, its own rows not held yet: the take's.
            None => r
                .handover
                .iter()
                .flat_map(|pieces| pieces.iter())
                .map(|p| {
                    (
                        wave_rect(rect, axis.x(p.from_tick), axis.x(p.to_tick)),
                        p.rows.clone(),
                    )
                })
                .collect(),
        };
        Some(RegionDraw {
            row: e.clone(),
            rect,
            offline,
            selected: state.selected_events.contains(&e.id),
            handles: state.tool == Tool::Arrow,
            wave,
            tint: row.tint,
        })
    }

    fn block(
        &self,
        b: &BlockRow,
        rect: Rect,
        row: &RowState,
        state: &ArrangementState,
        light: bool,
        (width, passes): (f32, &[(i64, i64)]),
    ) -> BlockDraw {
        let reference = b.kind == BlockKind::Reference;
        let selected =
            !b.events.is_empty() && b.events.iter().all(|e| state.selected_events.contains(e));
        let wide = rect.width > 24.;
        // A MIDI region's box names its region; an audio region's name is
        // drawn with its region.
        let label = match b.kind {
            BlockKind::Reference => Some(format!("\u{21bb} {}", b.label.as_deref().unwrap_or(""))),
            BlockKind::MidiRegion => b
                .name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned),
            BlockKind::Events | BlockKind::AudioRegion => None,
        };
        BlockDraw {
            rect,
            reference,
            muted: b.muted,
            selected,
            light,
            label: label.filter(|_| wide && !light),
            sketch: if reference || !wide || light {
                vec![]
            } else if b.pattern {
                match pass_in_view(b, passes, &self.axis, width) {
                    Some(seen) => pattern_sketch(b, &rect, &row.patterns, &self.axis, seen),
                    None => vec![],
                }
            } else {
                sketch(b, &rect, &row.events, &self.axis)
            },
            mark: if b.pattern && wide && !light {
                pattern_mark(&rect)
            } else {
                vec![]
            },
            regions: vec![],
            tint: row.tint,
            ghost: false,
        }
    }

    /// The lighter copies of block `b` (drawn as `drawn`) over each repeat
    /// span in `spans` on display row `row`, in `body`: its fill and mini
    /// notes moved along, each cut at its repeat's end.
    fn ghosts(
        &self,
        drawn: &BlockDraw,
        spans: &[(i64, i64)],
        (b, row): (&BlockRow, usize),
        body: &Rect,
    ) -> Vec<BlockDraw> {
        let g = &self.geometry;
        spans
            .iter()
            .filter_map(|&(start, end)| {
                let span = BlockRow {
                    start,
                    end,
                    ..b.clone()
                };
                let mut rect = g.block_rect(&span, row, &self.axis);
                rect.y += RULER_HEIGHT;
                if !rect.intersects(body) {
                    return None;
                }
                let dx = rect.x - drawn.rect.x;
                let sketch = drawn
                    .sketch
                    .iter()
                    .map(|n| Rect { x: n.x + dx, ..*n })
                    .filter(|n| n.x < (rect.x + rect.width).min(body.max_x()))
                    .filter(|n| n.max_x() > body.x)
                    .map(|n| Rect {
                        width: n.width.min(rect.x + rect.width - n.x),
                        ..n
                    })
                    .collect();
                Some(BlockDraw {
                    rect,
                    reference: false,
                    muted: drawn.muted,
                    selected: false,
                    label: None,
                    sketch,
                    mark: vec![],
                    light: drawn.light,
                    regions: vec![],
                    tint: drawn.tint,
                    ghost: true,
                })
            })
            .collect()
    }
}

/// The ticks of pattern `b`'s first pass that show somewhere in a view
/// `width` points wide: in its own box, or in one of the `passes` after it,
/// which draw it again.
fn pass_in_view(
    b: &BlockRow,
    passes: &[(i64, i64)],
    axis: &TimeAxis,
    width: f32,
) -> Option<(i64, i64)> {
    let (left, right) = (axis.tick_at(0.), axis.tick_at(width).saturating_add(1));
    std::iter::once((b.start, b.end))
        .chain(passes.iter().copied())
        .filter_map(|(start, end)| {
            let (from, to) = (start.max(left), end.min(right));
            let first = b.start.saturating_sub(start);
            (from < to).then_some((from.saturating_add(first), to.saturating_add(first)))
        })
        .reduce(|a, p| (a.0.min(p.0), a.1.max(p.1)))
}

/// Block `b` draws the audio regions it holds: an audio region's box, or
/// an events block of an older script.
fn holds_audio(b: &BlockRow) -> bool {
    matches!(b.kind, BlockKind::Events | BlockKind::AudioRegion)
}

pub(crate) fn with_alpha(c: u32, alpha: f32) -> Hsla {
    Hsla::from(rgb(c)).opacity(alpha)
}

impl Prepared {
    /// The blocks this frame draws.
    fn drawn_blocks(&self) -> Vec<DrawnBlock> {
        self.blocks
            .iter()
            .map(|b| DrawnBlock {
                rect: b.rect,
                label: b.label.clone(),
                notes: b.sketch.clone(),
                mark: b.mark.clone(),
                ghost: b.ghost,
            })
            .collect()
    }

    /// The waveforms this frame draws, takes first.
    fn drawn_waves(&self) -> Vec<DrawnWave> {
        let takes = self.takes.iter().flat_map(|t| {
            t.waves.iter().map(|(wave, rows)| DrawnWave {
                kind: "take",
                wave: *wave,
                rows: rows.clone(),
            })
        });
        let regions = self.blocks.iter().filter(|_| !self.light).flat_map(|b| {
            b.regions.iter().flat_map(|r| {
                r.wave.iter().map(|(wave, rows)| DrawnWave {
                    kind: "region",
                    wave: *wave,
                    rows: rows.clone(),
                })
            })
        });
        takes.chain(regions).collect()
    }

    /// `readout`: a handle drag's, over the rows (body points).
    fn paint(
        self,
        bounds: Bounds<Pixels>,
        readout: Option<(String, model::Point)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let o = bounds.origin;
        let rect = |x: f32, y: f32, w: f32, h: f32| canvas_rect(o, x, y, w, h);
        let w = self.time.width;
        let body = self.time.body(o);

        // The rows: canvas, grid, separators, blocks, shade, playhead.
        window.with_content_mask(Some(ContentMask { bounds: body }), |window| {
            self.time.paint_grid(o, window);
            for y in &self.separators {
                window.paint_quad(fill(rect(0., *y, w, 1.), colors::separator()));
            }
            // Co-Producer's rows: the wash and lines first, so every block,
            // region (its offline hatching too), take, selection shade and
            // the playhead paint over them.
            for m in &self.marks {
                paint_mark(m, o, window);
            }
            for l in &self.lanes {
                paint_lane(l, o, window);
            }
            if let Some(b) = self.band {
                window.paint_quad(quad(
                    rect(b.x, b.y, b.width, b.height),
                    px(0.),
                    with_alpha(colors::selection(), colors::BODY_SHADE),
                    px(1.),
                    rgb(colors::selection()),
                    BorderStyle::Solid,
                ));
            }
            for b in &self.blocks {
                paint_block(b, &rect, window, cx);
                if !self.light {
                    for r in &b.regions {
                        paint_region(r, o, window, cx);
                    }
                }
            }
            for t in &self.takes {
                paint_take(t, o, window);
            }
            if let Some(t) = &self.trim {
                window.paint_quad(fill(
                    rect(t.x, t.y, t.width, t.height),
                    rgb(colors::selection()),
                ));
            }
            if let Some(t) = &self.tempo {
                paint_tempo(t, &self.time, o, window);
            }
            self.time.paint_overlay(o, window);
            if let Some((text, at)) = &readout {
                let body = point(o.x, o.y + px(RULER_HEIGHT));
                paint_readout(text, *at, body, window, cx);
            }
        });
        self.time.paint_ruler(o, window, cx);
    }
}

/// Records a mark's wash (a track's) and edge, as images, in the order the
/// tree lists them: the wash, then the edge.
fn record_mark(
    m: &MarkRects,
    recorder: &mut ChildRecorder,
    window_rect: &impl Fn(&Rect) -> Bounds<Pixels>,
) {
    if let Some(w) = &m.wash {
        recorder.record("image", WASH_LABEL, window_rect(w), true, false);
    }
    recorder.record("image", EDGE_LABEL, window_rect(&m.edge), true, false);
}

/// A row's mark: the wash and its two lines (a track's), then the edge.
fn paint_mark(m: &MarkRects, o: Point<Pixels>, window: &mut Window) {
    let rect = |r: &Rect| canvas_rect(o, r.x, r.y, r.width, r.height);
    if let Some(w) = &m.wash {
        window.paint_quad(fill(rect(w), crate::co_producer_mark::wash_colour()));
    }
    for l in &m.lines {
        window.paint_quad(fill(rect(l), crate::co_producer_mark::line_colour()));
    }
    window.paint_quad(fill(
        rect(&m.edge),
        rgb(crate::strip_palette::tokens().accent),
    ));
}

/// An automation lane: its track's blocks faint (their fill, no outline),
/// its line in its track's colour (an empty lane's flat line dashed and
/// faint), its points as 6-point squares (selected ones filled, the rest
/// outlined over the canvas), and a Pencil stroke in progress.
fn paint_lane(l: &LaneDraw, o: Point<Pixels>, window: &mut Window) {
    let rect = |x: f32, y: f32, w: f32, h: f32| canvas_rect(o, x, y, w, h);
    let faint = colors::region_fill();
    let faint = faint.opacity(faint.a * colors::LANE_BLOCK_ALPHA);
    for r in &l.blocks {
        window.paint_quad(
            fill(rect(r.x, r.y, r.width, r.height), faint)
                .corner_radii(px(crate::appearance::corner(colors::RADIUS))),
        );
    }
    if l.dashed {
        let colour = l.colour.opacity(colors::LANE_EMPTY_ALPHA);
        if let (Some(&(x0, y)), Some(&(x1, _))) = (l.line.first(), l.line.last()) {
            let (on, off) = LANE_DASH;
            let mut x = x0;
            while x < x1 {
                window.paint_quad(fill(rect(x, y - 0.5, on.min(x1 - x), 1.), colour));
                x += on + off;
            }
        }
    } else {
        crate::strip_chart::stroke_path(o, &l.line, 1.5, l.colour, window);
    }
    crate::strip_chart::stroke_path(o, &l.stroke, 1.5, l.colour, window);
    let half = LANE_POINT / 2.;
    for &((x, y), selected) in &l.points {
        let r = rect(x - half, y - half, LANE_POINT, LANE_POINT);
        let inside = if selected {
            l.colour
        } else {
            Hsla::from(rgb(colors::canvas()))
        };
        window.paint_quad(quad(
            r,
            px(0.),
            inside,
            px(1.),
            l.colour,
            BorderStyle::Solid,
        ));
    }
}

/// The tempo lane, over the rows scrolled under it: the canvas with its
/// grid, a separator at its bottom, its line in the accent and its points
/// as 6-point squares outlined over the canvas, and a Pencil stroke in
/// progress.
fn paint_tempo(t: &TempoDraw, time: &TimeLayer, o: Point<Pixels>, window: &mut Window) {
    let r = t.rect;
    let rect = |x: f32, y: f32, w: f32, h: f32| canvas_rect(o, x, y, w, h);
    window.paint_quad(fill(
        rect(r.x, r.y, r.width, r.height),
        rgb(colors::canvas()),
    ));
    for (x, kind) in &time.grid {
        let c = match kind {
            GridKind::Bar(_) => colors::bar_line(),
            GridKind::Beat => colors::beat_line(),
        };
        window.paint_quad(fill(rect(*x, r.y, 1., r.height), c));
    }
    window.paint_quad(fill(
        rect(r.x, r.y + r.height - 1., r.width, 1.),
        colors::separator(),
    ));
    let colour = Hsla::from(rgb(colors::tempo_line()));
    crate::strip_chart::stroke_path(o, &t.line, 1.5, colour, window);
    crate::strip_chart::stroke_path(o, &t.stroke, 1.5, colour, window);
    let half = LANE_POINT / 2.;
    for &(x, y) in &t.points {
        window.paint_quad(quad(
            rect(x - half, y - half, LANE_POINT, LANE_POINT),
            px(0.),
            Hsla::from(rgb(colors::canvas())),
            px(1.),
            colour,
            BorderStyle::Solid,
        ));
    }
}

/// A take being recorded (Swift `drawGrowingTakes`): a body in the
/// record colour, and, clipped to it, its pieces' waveforms drawn as an
/// audio region's (the same colour and wave rect), so it is the same
/// waveform when Stop places the region.
fn paint_take(t: &TakeDraw, o: Point<Pixels>, window: &mut Window) {
    let r = t.rect;
    let record = crate::strip_palette::tokens().state_record;
    let body = canvas_rect(
        o,
        r.x + 0.5,
        r.y + 0.5,
        (r.width - 1.).max(0.),
        (r.height - 1.).max(0.),
    );
    window.paint_quad(
        fill(body, with_alpha(record, colors::TAKE_ALPHA))
            .corner_radii(px(crate::appearance::corner(colors::RADIUS))),
    );
    let inside = canvas_rect(o, r.x, r.y, r.width, r.height);
    window.with_content_mask(Some(ContentMask { bounds: inside }), |window| {
        for (wave, rows) in &t.waves {
            paint_waveform(
                rows,
                *wave,
                o,
                with_alpha(colors::region_line(), colors::WAVEFORM_ALPHA),
                window,
            );
        }
    });
    window.paint_quad(quad(
        body,
        px(crate::appearance::corner(colors::RADIUS)),
        gpui::transparent_black(),
        px(1.),
        rgb(record),
        BorderStyle::Solid,
    ));
}

fn paint_block(
    b: &BlockDraw,
    rect: &impl Fn(f32, f32, f32, f32) -> Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let r = b.rect;
    let mut fill_colour = colors::block_fill(b.reference, b.muted, b.tint);
    if b.ghost {
        fill_colour = fill_colour.opacity(colors::GHOST_ALPHA);
    }
    let line = if b.reference {
        colors::reference()
    } else {
        colors::region_line()
    };
    let (line, width) = if b.selected {
        (colors::region_selected(), 2.)
    } else {
        (line, 1.)
    };
    let line = if b.ghost {
        with_alpha(line, colors::GHOST_ALPHA)
    } else {
        rgb(line).into()
    };
    window.paint_quad(quad(
        rect(r.x + 0.5, r.y + 0.5, r.width - 1., r.height - 1.),
        px(crate::appearance::corner(colors::RADIUS)),
        if b.light {
            gpui::transparent_black()
        } else {
            fill_colour
        },
        px(width),
        line,
        if b.muted || b.ghost {
            BorderStyle::Dashed
        } else {
            BorderStyle::Solid
        },
    ));
    let inside = rect(r.x, r.y, r.width, r.height);
    let sketch_alpha = if b.ghost {
        colors::SKETCH_ALPHA * colors::GHOST_ALPHA
    } else {
        colors::SKETCH_ALPHA
    };
    for n in &b.sketch {
        window.paint_quad(fill(
            rect(n.x, n.y, n.width, n.height),
            with_alpha(colors::label(), sketch_alpha),
        ));
    }
    let clip = rect(
        r.x + 3.,
        r.y + 1.,
        (r.width - 6.).max(0.),
        (r.height - 2.).max(0.),
    );
    if !b.mark.is_empty() {
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            for step in &b.mark {
                window.paint_quad(fill(
                    rect(step.x, step.y, step.width, step.height),
                    rgb(colors::label()),
                ));
            }
        });
    }
    if let Some(text) = &b.label {
        let after_mark = if b.mark.is_empty() {
            0.
        } else {
            PATTERN_MARK_WIDTH
        };
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            paint_text(
                text,
                inside.origin.x + px(4. + after_mark),
                inside.origin.y + px(3.),
                colors::label(),
                window,
                cx,
            );
        });
    }
}

/// `radius.s`.
pub(crate) const RADIUS_S: f32 = 3.;
/// The readout's text size and line height.
const READOUT_SIZE: f32 = 11.;
const READOUT_LINE: f32 = 12.;

/// `text` in `colour`, laid out at `size`.
pub(crate) fn shape(text: &str, colour: u32, size: f32, window: &Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: rgb(colour).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), px(size), &[run], None)
}

/// A handle drag's readout with its box's corner at `at`, points from `o`
/// (Swift `RegionDrawing.readout`): the box is 8 wider and 4 taller than
/// the text. The Audio Editor's too.
pub(crate) fn paint_readout(
    text: &str,
    at: model::Point,
    o: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let line = shape(text, bar_colors::readout_text(), READOUT_SIZE, window);
    let width = f32::from(line.width) + 8.;
    window.paint_quad(
        fill(
            canvas_rect(o, at.x, at.y, width, READOUT_LINE + 4.),
            rgb(bar_colors::readout()),
        )
        .corner_radii(px(crate::appearance::corner(RADIUS_S))),
    );
    line.paint(
        point(o.x + px(at.x + 4.), o.y + px(at.y + 2.)),
        px(READOUT_LINE),
        TextAlign::Left,
        None,
        window,
        cx,
    )
    .ok();
}

pub(crate) fn paint_text(
    text: &str,
    x: Pixels,
    y: Pixels,
    colour: u32,
    window: &mut Window,
    cx: &mut App,
) {
    let line = shape(text, colour, 10., window);
    line.paint(point(x, y), px(14.), TextAlign::Left, None, window, cx)
        .ok();
}

impl DocumentWindow {
    /// Files let go at window point `at`: the track under it imports them
    /// (MIDI files as MIDI, the rest as audio), at the snapped time; below
    /// the tracks, or on the ruler, they get new tracks. Whether
    /// anything started.
    pub fn arrangement_drop(
        &mut self,
        paths: &[PathBuf],
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let files = dropped_files(paths);
        if files.is_empty() {
            return false;
        }
        let a = &self.arrangement;
        // The ruler is read from the raw point: `row_at` adds the scroll.
        // It counts as below the tracks (new tracks), as in Swift.
        let body = a.body_point(at);
        let on_ruler = body.y < 0.;
        let tick = a.axis().tick_at(body.x);
        let geometry = a.geometry();
        self.with_model(cx, move |d| {
            let rows = d.arrange_rows().len();
            let row = if on_ruler {
                None
            } else {
                geometry.row_at(body.y, rows)
            };
            d.drop_on_arrangement(files, row, tick)
        })
        .unwrap_or(false)
    }

    /// The arrangement canvas's state.
    pub fn arrangement(&self) -> &Arrangement {
        &self.arrangement
    }

    pub(crate) fn shown_rows(&self, cx: &App) -> usize {
        let s = self.app().read(cx);
        s.store
            .document(self.doc())
            .map_or(0, |d| d.arrange_rows().len())
    }

    /// A press in the canvas: in the ruler it starts a click or a range
    /// drag; below it, a press of the tool machine on what it hits.
    fn arrangement_mouse_down(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let b = self.arrangement.layout.get();
        let x = f32::from(e.position.x - b.origin.x);
        let y = f32::from(e.position.y - b.origin.y);
        if y < RULER_HEIGHT {
            let axis = self.arrangement.axis;
            // In the loop band the press grabs the brace of the shown
            // sequence.
            let band = self
                .read_model(cx, |d| LoopPress::at(d, d.selected_seq()?, x, y, &axis))
                .flatten();
            self.arrangement.drag = Some(RulerDrag {
                anchor: axis.tick_at(x),
                start_x: x,
                x,
                moved: false,
                preview: None,
                band,
            });
            cx.notify();
            return;
        }
        let at = self.arrangement.body_point(e.position);
        let modifiers = machine_modifiers(e.modifiers);
        let clicks = u32::try_from(e.click_count).unwrap_or(u32::MAX).max(1);
        // A double click opens the block even on a region's handles.
        let handle = if clicks < 2 {
            self.handle_hit(at, cx)
        } else {
            None
        };
        let hit = match handle {
            Some(h) => ArrangementHit::Handle(Box::new(h)),
            None => match self.hit(at, cx) {
                Some(hit) => hit,
                None => return,
            },
        };
        let events = self.arrangement.machine.down(hit, at, clicks, modifiers);
        self.arrangement.pointer = Some((at, modifiers));
        self.machine_events(events, cx);
        cx.notify();
    }

    /// What body point `at` lands on, with the blocks as the document
    /// holds them now.
    fn hit(&self, at: model::Point, cx: &App) -> Option<ArrangementHit> {
        let s = self.app().read(cx);
        let d = s.store.document(self.doc())?;
        self.arrangement.set_rows(d);
        let frame = self.arrangement.frame();
        Some(d.arrange_hit(&frame, at))
    }

    /// The region handle under body point `at`, with the Arrow and unless
    /// the last frame drew light (`E/ArrangementView.swift:318-329`).
    fn handle_hit(&self, at: model::Point, cx: &App) -> Option<RegionHandleHit> {
        let s = self.app().read(cx);
        let d = s.store.document(self.doc())?;
        if d.tool() != Tool::Arrow || self.arrangement.drew_light.get() {
            return None;
        }
        let frame = self.arrangement.frame();
        let rows = d.arrange_rows();
        let row = frame.geometry.row_at(at.y, rows.len())?;
        let DisplayRow::Track { lane } = rows[row] else {
            return None;
        };
        let lane = LaneRef {
            seq: d.selected_seq()?,
            lane,
        };
        d.shown_lane_events(lane.lane)
            .iter()
            .rev()
            .filter(|r| r.kind == EventKindRow::AudioRegion)
            .find_map(|r| {
                let rect = frame.geometry.region_rect(r, row, &frame.axis);
                let handle = handles::hit(at, r, rect)?;
                Some(RegionHandleHit {
                    lane,
                    row: r.clone(),
                    handle,
                    rect,
                })
            })
    }

    /// The fade area under body point `at`, unless the last frame drew
    /// light (`E/ArrangementView.swift:332-342`); the tool does not
    /// matter.
    fn fade_area(
        &self,
        at: model::Point,
        cx: &App,
    ) -> Option<(LaneRef, EventRow, handles::RegionHandle)> {
        if self.arrangement.drew_light.get() {
            return None;
        }
        let d = self.app().read(cx).store.document(self.doc())?;
        let frame = self.arrangement.frame();
        let rows = d.arrange_rows();
        let row = frame.geometry.row_at(at.y, rows.len())?;
        let DisplayRow::Track { lane } = rows[row] else {
            return None;
        };
        let lane = LaneRef {
            seq: d.selected_seq()?,
            lane,
        };
        d.shown_lane_events(lane.lane)
            .iter()
            .rev()
            .filter(|r| r.kind == EventKindRow::AudioRegion)
            .find_map(|r| {
                let rect = frame.geometry.region_rect(r, row, &frame.axis);
                let handle = handles::fade_area(at, r, rect)?;
                Some((lane, r.clone(), handle))
            })
    }

    /// The machine's events: the drag part goes to the document's handle
    /// and block drags, clicks to [`Self::arrangement_click`].
    fn machine_events(
        &mut self,
        events: Vec<MachineEvent<ArrangementHit>>,
        cx: &mut Context<Self>,
    ) {
        if events.is_empty() {
            return;
        }
        let Some(events) = self.with_model(cx, |d| d.drop_hidden_presses(events)) else {
            return;
        };
        let frame = self.arrangement.frame();
        let mut drag = self.arrangement.block_drag.take();
        let mut handle = self.arrangement.handle_drag.take();
        let mut edge = self.arrangement.edge_drag.take();
        let mut grab = self.arrangement.lane_grab.take();
        let idle = drag.is_none() && handle.is_none() && edge.is_none();
        // The pointer the trim's preview follows: the last move's.
        let to = events.iter().rev().find_map(|e| match e {
            MachineEvent::Move { to, .. } | MachineEvent::End { to, .. } => Some(*to),
            _ => None,
        });
        let (opened, line) = self
            .with_model(cx, |d| {
                d.handle_drag_events(&mut handle, &events, |h| match h {
                    ArrangementHit::Handle(h) => Some(h),
                    _ => None,
                });
                d.edge_drag_events(&mut edge, &events, &frame);
                d.block_drag_events(&mut drag, &events, &frame);
                lane_drag_events(d, &mut grab, &events, &frame);
                let opened = (idle && (drag.is_some() || handle.is_some() || edge.is_some()))
                    .then(|| d.gesture_serial())
                    .flatten();
                (opened, edge.as_ref().map(|e| trim_line(d, e, &frame, to)))
            })
            .unzip();
        let a = &mut self.arrangement;
        a.block_drag = drag;
        a.handle_drag = handle;
        a.edge_drag = edge;
        a.trim_line = line.flatten().flatten();
        a.lane_grab = grab;
        a.own_gesture = opened.flatten().or(a.own_gesture);
        if let Some(e) = &a.edge_drag {
            a.cursor = ArrangeCursor::Trim(e.edge);
        }
        for e in events {
            if let MachineEvent::Click {
                hit,
                at,
                clicks,
                modifiers,
            } = e
            {
                self.arrangement_click(hit, at, clicks, modifiers, cx);
            }
        }
    }

    /// A click at body point `at` below the ruler (Swift
    /// `ArrangementView.click`). The Pencil on a track's row opens its
    /// piano roll at the clicked bar (Swift `pencilClick`); when it does
    /// not (an audio track) the click goes on as any other.
    fn arrangement_click(
        &mut self,
        hit: ArrangementHit,
        at: model::Point,
        clicks: u32,
        modifiers: model::Modifiers,
        cx: &mut Context<Self>,
    ) {
        let tick = self.arrangement.axis.tick_at(at.x);
        self.with_model(cx, |d| {
            let tool = d.tool();
            if tool == Tool::Pencil
                && let Some(seq) = d.selected_seq()
                && let Some(lane) = match &hit {
                    ArrangementHit::Block { lane, .. } | ArrangementHit::Edge { lane, .. } => {
                        Some(*lane)
                    }
                    ArrangementHit::Empty { lane, .. } => *lane,
                    ArrangementHit::Handle(_)
                    | ArrangementHit::Lane { .. }
                    | ArrangementHit::Tempo { .. } => None,
                }
                && d.pencil_opens_piano_roll(seq, lane, tick)
            {
                return;
            }
            match hit {
                // The Split tool cuts the region (slice midi-regions Task
                // 11); ⌥ cuts it into equal pieces. A double click's second
                // click would land on the cut, so only the first one cuts.
                ArrangementHit::Block { lane, index }
                | ArrangementHit::Edge { lane, index, .. }
                    if tool == Tool::Split =>
                {
                    if clicks == 1 {
                        d.split_click(lane, index, tick, modifiers.option);
                    }
                }
                // A click on a region's edge is one on its box.
                ArrangementHit::Block { lane, index }
                | ArrangementHit::Edge { lane, index, .. } => {
                    let Some(block) = d.blocks(lane).get(index).cloned() else {
                        return;
                    };
                    if tool == Tool::Eraser {
                        d.edit(delete(&block));
                    } else if clicks >= 2 {
                        if block.kind != BlockKind::Reference {
                            d.open_block_detail(lane, &block);
                        } else {
                            d.open_reference(&block);
                        }
                    } else {
                        d.select_block(lane, &block, modifiers.shift);
                    }
                }
                ArrangementHit::Handle(h) => {
                    if !d.reset_gain_click(&h, modifiers) {
                        d.select_region(h.lane, h.row.id, modifiers.shift);
                    }
                }
                // On a track's row it focuses the track, so an empty track
                // (nothing recorded yet) shows its channel strip too.
                ArrangementHit::Empty { lane, .. } => {
                    if !modifiers.shift {
                        d.clear_selection();
                        if let Some(lane) = lane {
                            d.select_track(lane, false);
                        }
                    }
                }
                // A click on a lane: the Arrow selects a point, the Pencil
                // adds one, the Eraser deletes one.
                ArrangementHit::Lane {
                    lane, slot, hit, ..
                } => {
                    if let Some(seq) = d.selected_seq() {
                        d.lane_click(seq, lane, slot, hit, tool, modifiers);
                    }
                }
                // On the tempo lane: the Pencil adds a point, the Eraser
                // deletes one.
                ArrangementHit::Tempo { hit } => {
                    if let Some(seq) = d.selected_seq() {
                        d.tempo_click(seq, hit, tool);
                    }
                }
            }
        });
    }

    /// The pointer over the canvas with no press: a trim cursor over a
    /// region's edge zone with the Arrow (slice midi-regions Task 10); with
    /// the Split tool over a region, a line where it would cut (Task 11).
    fn arrangement_hover(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.arrangement.pressing() {
            return;
        }
        let at = self.arrangement.body_point(at);
        let found = if at.y < 0. {
            Some((ArrangeCursor::Default, None))
        } else {
            let s = self.app().read(cx);
            s.store.document(self.doc()).map(|d| {
                self.arrangement.set_rows(d);
                let frame = self.arrangement.frame();
                let cursor = d.arrange_cursor(&frame, at, d.tool(), &d.layout().snap);
                let line = match cursor {
                    ArrangeCursor::SplitAt(tick) => frame
                        .geometry
                        .row_at(at.y, d.arrange_rows().len())
                        .map(|row| (row, tick)),
                    _ => None,
                };
                (cursor, line)
            })
        };
        if let Some((c, line)) = found
            && (c != self.arrangement.cursor || line != self.arrangement.split_line)
        {
            self.arrangement.cursor = c;
            self.arrangement.split_line = line;
            cx.notify();
        }
    }

    /// The pointer moved to window point `at` during a press below the
    /// ruler: the machine drags (past the dead zone a drag begins), and
    /// near an edge the view scrolls.
    fn block_drag_to(&mut self, at: Point<Pixels>, m: Modifiers, cx: &mut Context<Self>) {
        if !self.arrangement.pressing() {
            return;
        }
        let at = self.arrangement.body_point(at);
        let modifiers = machine_modifiers(m);
        self.arrangement.pointer = Some((at, modifiers));
        let events = self.arrangement.machine.drag(at, modifiers);
        self.machine_events(events, cx);
        let a = &self.arrangement;
        if matches!(a.machine.phase(), Phase::Dragging { .. })
            && AutoScroll::speed(at.x, a.width()) != 0.
        {
            self.start_auto_scroll(cx);
        }
        cx.notify();
    }

    /// The button is up at window point `at`: a click, or the drag's end.
    fn block_release(&mut self, at: Point<Pixels>, m: Modifiers, cx: &mut Context<Self>) {
        if !self.arrangement.pressing() {
            return;
        }
        let window_at = at;
        let at = self.arrangement.body_point(at);
        self.arrangement.pointer = None;
        self.arrangement._auto_scroll = None;
        let events = self.arrangement.machine.up(at, machine_modifiers(m));
        self.machine_events(events, cx);
        // A trim's cursor gives way to what the pointer is over now.
        self.arrangement_hover(window_at, cx);
        // An Exact Mode drag opens the panel.
        self.present_modify_if_wanted(cx);
        cx.notify();
    }

    /// Escape below the ruler: the drag is cancelled, and so is a drag of
    /// this canvas whose final edit still waits on Busy; the mouse-up is
    /// then swallowed. Another view's gesture is left alone. Whether there
    /// was anything to cancel. A press on a region's handle cancels only
    /// as [`Self::cancel_handle_drag`] says.
    pub(crate) fn cancel_block_drag(&mut self, cx: &mut Context<Self>) -> bool {
        if self.cancel_handle_drag(cx) {
            return true;
        }
        let own = self.arrangement.own_gesture;
        let open = {
            let s = self.app().read(cx);
            s.store
                .document(self.doc())
                .is_some_and(|d| own.is_some() && d.gesture_serial() == own)
        };
        if !self.arrangement.pressing() && !open {
            return false;
        }
        let frame = self.arrangement.frame();
        let mut machine = std::mem::take(&mut self.arrangement.machine);
        let mut drag = self.arrangement.block_drag.take();
        let mut edge = self.arrangement.edge_drag.take();
        self.arrangement.trim_line = None;
        let grabbed = self.arrangement.lane_grab.take().is_some();
        self.with_model(cx, |d| {
            // A trim goes with its gesture: nothing is sent.
            d.cancel_edge_drag(&mut edge);
            d.cancel_block_drag(&mut machine, &mut drag, own, &frame);
            if grabbed {
                d.lane_cancel();
                d.tempo_cancel();
            }
        });
        self.arrangement.machine = machine;
        self.arrangement.block_drag = drag;
        self.arrangement.pointer = None;
        self.arrangement._auto_scroll = None;
        cx.notify();
        true
    }

    /// Drops a press or drag of a region's handle, with the gesture it
    /// opened, or one of this canvas still waiting on Busy; never another
    /// view's. False when no handle is pressed.
    fn cancel_handle_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let (Phase::Pressed { hit, .. } | Phase::Dragging { hit, .. }) =
            self.arrangement.machine.phase()
        else {
            return false;
        };
        if !matches!(hit, ArrangementHit::Handle(_)) {
            return false;
        }
        let a = &mut self.arrangement;
        a.machine.cancel();
        a.pointer = None;
        a._auto_scroll = None;
        let mut drag = a.handle_drag.take();
        let own = a.own_gesture;
        self.with_model(cx, |d| {
            if !d.cancel_handle_drag(&mut drag) && own.is_some() && d.gesture_serial() == own {
                d.cancel_gesture();
            }
        });
        cx.notify();
        true
    }

    /// A right press below the ruler: in a region's fade area, the fade's
    /// shape menu; on a block, the block is selected (unless it already
    /// is) and its menu opens there (`E/ArrangementView.swift:553-561`).
    fn block_menu_press(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let at = self.arrangement.body_point(e.position);
        self.arrangement.block_menu = None;
        self.arrangement.fade_menu = None;
        self.arrangement.ruler_menu = None;
        self.arrangement.lane_menu = None;
        if at.y < 0. {
            // The ruler, both bands: it does not locate, select or drag.
            let (snap, meter) = self.ruler_snap(cx);
            let tick = snap.apply(self.arrangement.axis.tick_at(at.x), &meter);
            let shown = self
                .read_model(cx, |d| Some((d.selected_seq()?, d.tempo_lane_shown())))
                .flatten();
            if let Some((seq, tempo_shown)) = shown {
                self.arrangement.ruler_menu = Some(RulerMenu {
                    at: e.position,
                    seq,
                    tick,
                    tempo_shown,
                });
            }
            cx.notify();
            return;
        }
        if let Some((lane, row, handle)) = self.fade_area(at, cx) {
            self.arrangement.fade_menu = Some(FadeMenu::of(lane, &row, handle, e.position));
            cx.notify();
            return;
        }
        let hit = self.hit(at, cx);
        let on = match hit {
            Some(ArrangementHit::Lane {
                row, lane, slot, ..
            }) => Some(LaneOn::Lane { row, lane, slot }),
            Some(ArrangementHit::Tempo { .. }) => Some(LaneOn::Tempo),
            _ => None,
        };
        if let Some(on) = on {
            // On a lane or the tempo lane: the shape menu of the segment
            // under the press.
            let tick = self.arrangement.axis.tick_at(at.x);
            let found = self
                .read_model(cx, |d| {
                    let seq = d.selected_seq()?;
                    let menu = match on {
                        LaneOn::Lane { lane, slot, .. } => d.lane_shape_menu(seq, lane, slot, tick),
                        LaneOn::Tempo => d.tempo_shape_menu(seq, tick),
                    };
                    Some((seq, menu?))
                })
                .flatten();
            if let Some((seq, menu)) = found {
                self.arrangement.lane_menu = Some(LaneShapeMenu {
                    seq,
                    on,
                    tick,
                    menu,
                    at: e.position,
                });
            }
            cx.notify();
            return;
        }
        let Some((lane, index)) = hit.as_ref().and_then(ArrangementHit::block) else {
            cx.notify();
            return;
        };
        let block = self.with_model(cx, |d| {
            let block = d.blocks(lane).get(index).cloned()?;
            if !d.is_selected(&block) {
                d.select_block(lane, &block, false);
            }
            let targets =
                vizdaw_app::references::re_point_targets(block.ref_seq, &d.snapshot().sequences)
                    .into_iter()
                    .map(|q| (q.id, q.name))
                    .collect();
            let drum = d.lanes().iter().any(|l| l.id == lane && l.is_drum);
            let joinable = vizdaw_app::commands::enabled(JOIN_ID, d);
            Some((block, targets, drum, joinable))
        });
        if let Some(Some((block, targets, drum, joinable))) = block {
            self.arrangement.block_menu = Some(BlockMenu {
                lane,
                block,
                at: e.position,
                open: vec![],
                targets,
                drum,
                joinable,
            });
        }
        cx.notify();
    }

    /// A ruler menu item: inserts the change where the menu opened, only
    /// while its sequence is still the one shown.
    fn ruler_menu_choose(&mut self, kind: MapChange, cx: &mut Context<Self>) {
        let Some(menu) = self.arrangement.ruler_menu.take() else {
            return;
        };
        self.with_model(cx, |d| {
            if d.selected_seq() == Some(menu.seq) {
                d.insert_map_change(kind, menu.seq, menu.tick, None);
            }
        });
        cx.notify();
    }

    /// Reads the band above the rows and the rows' heights from the
    /// document.
    pub(crate) fn read_arrange_rows(&self, cx: &App) {
        self.read_model(cx, |d| self.arrangement.set_rows(d));
    }

    /// The ruler menu's Show (Hide) Tempo Lane: the rows move down (up)
    /// by the lane's height, and the scroll stays in the content.
    fn ruler_menu_tempo_lane(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.arrangement.ruler_menu.take() else {
            return;
        };
        self.with_model(cx, |d| d.set_tempo_lane_shown(!menu.tempo_shown));
        self.read_arrange_rows(cx);
        let rows = self.shown_rows(cx);
        self.clamp_arrangement(rows);
        cx.notify();
    }

    /// A block menu item.
    fn block_menu_choose(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.arrangement.block_menu.take() else {
            return;
        };
        if title == PARAMETERS {
            crate::sheets::reference::show(self, menu.lane, &menu.block, window, cx);
            cx.notify();
            return;
        }
        if title == RENAME {
            if let Some(region) = menu.block.region {
                let name = menu.block.name.clone().unwrap_or_default();
                crate::sheets::rename_region::show(self, region, &name, window, cx);
            }
            cx.notify();
            return;
        }
        if title == BOUNCE_IN_PLACE {
            let region = bounce_in_place::block_id(&menu.block);
            let request = self.read_model(cx, |d| bounce_in_place::from_region(d, region?));
            if let Some(r) = request.flatten() {
                crate::sheets::bounce_in_place::bounce(self, r, window, cx);
            }
            cx.notify();
            return;
        }
        self.with_model(cx, |d| match title {
            OPEN_IN_DRUM_EDITOR => {
                open_block_detail(d, menu.lane, &menu.block, DetailEditorKind::DrumGrid)
            }
            MUTE | UNMUTE => {
                d.toggle_region_mute(&menu.block);
            }
            SPLIT_AT_PLAYHEAD => {
                d.split_at_playhead();
            }
            JOIN => {
                d.join_selected_regions();
            }
            OPEN_IN_PIANO_ROLL => {
                open_block_detail(d, menu.lane, &menu.block, DetailEditorKind::PianoRoll)
            }
            OPEN_IN_LIST => open_block_detail(d, menu.lane, &menu.block, DetailEditorKind::List),
            MAKE_REFERENCE => {
                d.make_reference_from_block(menu.lane, &menu.block);
            }
            OPEN_SEQUENCE => d.open_reference(&menu.block),
            MAKE_PRIVATE_COPY | FLATTEN => {
                if let Some(event) = menu.block.events.first().copied() {
                    if title == FLATTEN {
                        d.flatten_reference(event);
                    } else {
                        d.make_private_copy(event);
                    }
                }
            }
            _ => {
                d.edit(delete(&menu.block));
            }
        });
        cx.notify();
    }

    /// A Loop ▸ entry of the open block menu: its region plays `loops`
    /// times (1 once, 0 until the next region).
    fn block_menu_loop(&mut self, loops: u32, cx: &mut Context<Self>) {
        let Some(menu) = self.arrangement.block_menu.take() else {
            return;
        };
        self.with_model(cx, |d| d.set_region_loop(&menu.block, loops));
        cx.notify();
    }

    /// A Re-point To target of the open block menu.
    fn block_menu_re_point(&mut self, target: u64, cx: &mut Context<Self>) {
        let Some(menu) = self.arrangement.block_menu.take() else {
            return;
        };
        if let Some(event) = menu.block.events.first().copied() {
            self.with_model(cx, |d| d.re_point(event, target));
        }
        cx.notify();
    }

    fn start_auto_scroll(&mut self, cx: &mut Context<Self>) {
        if self.arrangement._auto_scroll.is_some() {
            return;
        }
        self.arrangement._auto_scroll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTO_SCROLL_EVERY).await;
                let going = this.update(cx, |this, cx| this.auto_scroll_step(cx));
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// The arrangement's own Snap and the shown sequence's meter, as its
    /// block drags use them.
    fn ruler_snap(&self, cx: &App) -> (Snap, Vec<vizdaw_ffi::events::MeterEntryRow>) {
        self.read_model(cx, |d| {
            let meter = d
                .selected_seq()
                .and_then(|s| d.sequence_info(s))
                .map(|i| i.meter.clone())
                .unwrap_or_default();
            (d.layout().snap, meter)
        })
        .unwrap_or_default()
    }

    /// The pointer moved to window x `at` during a ruler press.
    fn ruler_drag_to(&mut self, at: Pixels, cx: &mut Context<Self>) {
        let origin = self.arrangement.layout.get().origin.x;
        let (snap, meter) = self.ruler_snap(cx);
        let a = &mut self.arrangement;
        let Some(d) = a.drag.as_mut() else { return };
        d.x = f32::from(at - origin);
        if !d.moved {
            if (d.x - d.start_x).abs() <= vizdaw_app::arrangement::DEAD_ZONE {
                return;
            }
            d.moved = true;
        }
        d.preview = d.range(&a.axis, &snap, &meter);
        if AutoScroll::speed(d.x, a.width()) != 0. {
            self.start_auto_scroll(cx);
        }
        cx.notify();
    }

    /// One auto-scroll step; false once the drag has ended or the pointer
    /// left the edges. A block drag runs again with the pointer where it
    /// is, so the block follows the scrolled view.
    fn auto_scroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let (snap, meter) = self.ruler_snap(cx);
        let a = &mut self.arrangement;
        let width = a.width();
        if a.drag.is_none()
            && matches!(a.machine.phase(), Phase::Dragging { .. })
            && let Some((at, modifiers)) = a.pointer
        {
            let v = AutoScroll::speed(at.x, width);
            if v == 0. {
                a._auto_scroll = None;
                return false;
            }
            a.axis = a.axis.scrolled_by(v / 60.);
            let events = a.machine.drag(at, modifiers);
            self.machine_events(events, cx);
            cx.notify();
            return true;
        }
        let Some(d) = a.drag.as_mut() else {
            a._auto_scroll = None;
            return false;
        };
        let v = AutoScroll::speed(d.x, width);
        if v == 0. {
            a._auto_scroll = None;
            return false;
        }
        a.axis = a.axis.scrolled_by(v / 60.);
        d.preview = d.range(&a.axis, &snap, &meter);
        cx.notify();
        true
    }

    /// The press ends: a click locates, a drag selects its range over
    /// every track.
    fn ruler_release(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.arrangement.drag.take() else {
            return;
        };
        self.arrangement._auto_scroll = None;
        if d.moved {
            if let Some(range) = d.preview {
                if let Some(band) = d.band {
                    self.with_model(cx, |m| band.set(m, m.selected_seq(), range));
                } else {
                    self.with_model(cx, |m| m.select_range(range));
                }
            }
        } else {
            let (snap, meter) = self.ruler_snap(cx);
            let at = snap.apply(d.anchor, &meter);
            self.with_model(cx, |m| m.locate(at));
            let doc = self.doc();
            self.app().update(cx, |s, cx| {
                s.poll(doc);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Escape, or the window losing the keyboard: the press is dropped.
    pub(crate) fn cancel_ruler_drag(&mut self, cx: &mut Context<Self>) {
        if self.arrangement.drag.take().is_some() {
            self.arrangement._auto_scroll = None;
            cx.notify();
        }
    }

    /// The wheel over the headers or the canvas: scrolls both rows
    /// together and the canvas sideways; with the secondary modifier it
    /// zooms about the pointer.
    pub(crate) fn arrangement_wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let (precise, dx, dy) = match e.delta {
            ScrollDelta::Pixels(p) => (true, f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(p) => (false, p.x, p.y),
        };
        let rows = self.shown_rows(cx);
        let a = &mut self.arrangement;
        if e.modifiers.secondary(cx) {
            let x = f32::from(e.position.x - a.layout.get().origin.x);
            a.axis = a.axis.zoom_about(WheelScroll::zoom_factor(dy, precise), x);
        } else {
            let (dx, dy) = WheelScroll::points(dx, dy, precise);
            a.axis = a.axis.scrolled_by(-dx);
            a.vertical_offset -= dy;
            a.clamp_vertical(rows);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The arrangement's view as laid out, for the record poll to cut the
    /// takes from (no redraw: the next poll reads with it).
    fn set_take_view(&mut self, view: TakeView, cx: &mut Context<Self>) {
        let doc = self.doc();
        self.app().clone().update(cx, |s, _| {
            s.store.with_document(doc, |d, _| d.set_take_view(view));
        });
    }

    /// The view asks for the waveforms it does not hold: the store runs
    /// the reads off the UI thread and the window redraws when they land.
    fn want_region_waves(
        &mut self,
        ticks_per_point: f64,
        wants: &[RegionWant],
        cx: &mut Context<Self>,
    ) {
        let doc = self.doc();
        self.app().clone().update(cx, |s, _| {
            s.store.want_region_waves(doc, ticks_per_point, wants);
        });
    }

    /// A zoom button: the zoom times `factor`, the origin kept. The
    /// waveforms at the new zoom are asked for now, not by the next frame.
    pub fn zoom_by(&mut self, factor: f64, cx: &mut Context<Self>) {
        let a = &mut self.arrangement;
        a.axis = a.axis.with_zoom(a.axis.ticks_per_point() * factor);
        self.want_region_waves_now(cx);
        cx.notify();
    }

    /// Asks for the waveforms the canvas as last laid out needs at its
    /// axis now. A zoom drops every region's rows; asked only by the next
    /// frame, a window that draws no frames (hidden, a background app, a
    /// locked screen) would show its first frame after the zoom blank, a
    /// capture of it too. Asked now, they are held by that frame.
    fn want_region_waves_now(&mut self, cx: &mut Context<Self>) {
        let a = &self.arrangement;
        let bounds = a.layout.get();
        if bounds.size.width <= px(0.) {
            return;
        }
        let doc = self.doc();
        let wants = {
            let s = self.app().read(cx);
            let Some(d) = s.store.document(doc) else {
                return;
            };
            a.set_rows(d);
            let visible = a.visible_rows(d.arrange_rows().len(), f32::from(bounds.size.height));
            let state = ArrangementState::of(
                d,
                s.transport(doc),
                Instant::now(),
                visible,
                &a.axis,
                a.width(),
            );
            let scene = Scene {
                axis: a.axis,
                geometry: a.geometry(),
                range: None,
                brace: None,
                trim: None,
            };
            scene.wants(&state, bounds)
        };
        if !wants.is_empty() {
            let tpp = a.axis.ticks_per_point();
            self.want_region_waves(tpp, &wants, cx);
        }
    }

    /// The rows changed (a track went): the offset stays in the content.
    pub(crate) fn clamp_arrangement(&mut self, rows: usize) {
        if self.arrangement.layout.get().size.height > px(0.) {
            self.arrangement.clamp_vertical(rows);
        }
    }
}

/// The machine's events for a drag on an automation lane: its begin
/// keeps the press (the tool and modifiers then, Option bending a
/// segment), each move goes to `lane_drag` with that press and the lane's
/// place in `frame`, the end to `lane_release` (one undo step), and a
/// cancel drops it. A lane's drag never reaches the block or handle
/// drags, which take only their own hits.
fn lane_drag_events(
    d: &mut DocumentModel,
    grab: &mut Option<LaneGrab>,
    events: &[MachineEvent<ArrangementHit>],
    frame: &ArrangementFrame,
) {
    for e in events {
        match e {
            MachineEvent::Begin {
                hit,
                from,
                modifiers,
            } => {
                let (on, hit) = match *hit {
                    ArrangementHit::Lane {
                        row,
                        lane,
                        slot,
                        hit,
                    } => (LaneOn::Lane { row, lane, slot }, hit),
                    ArrangementHit::Tempo { hit } => (LaneOn::Tempo, hit),
                    _ => continue,
                };
                *grab = Some(LaneGrab {
                    on,
                    press: LanePress {
                        hit,
                        from: (from.x, from.y),
                        tool: d.tool(),
                        modifiers: *modifiers,
                    },
                });
            }
            MachineEvent::Move { to, .. } => {
                let (Some(g), Some(seq)) = (grab.as_ref(), d.selected_seq()) else {
                    continue;
                };
                match g.on {
                    LaneOn::Lane { row, lane, slot } => {
                        let view = d.arrange_lane_view(frame, row);
                        d.lane_drag(seq, lane, slot, g.press, (to.x, to.y), &view);
                    }
                    LaneOn::Tempo => {
                        let view = d.tempo_lane_view(frame, seq);
                        d.tempo_drag(seq, g.press, (to.x, to.y), &view);
                    }
                }
            }
            MachineEvent::End { to, .. } => {
                let Some(g) = grab.take() else {
                    continue;
                };
                match g.on {
                    LaneOn::Lane { row, .. } => {
                        let view = d.arrange_lane_view(frame, row);
                        d.lane_release((to.x, to.y), &view);
                    }
                    LaneOn::Tempo => {
                        let Some(seq) = d.tempo_drag_state().map(|t| t.seq) else {
                            continue;
                        };
                        let view = d.tempo_lane_view(frame, seq);
                        d.tempo_release((to.x, to.y), &view);
                    }
                }
            }
            MachineEvent::Cancel => {
                if let Some(g) = grab.take() {
                    match g.on {
                        LaneOn::Lane { .. } => d.lane_cancel(),
                        LaneOn::Tempo => d.tempo_cancel(),
                    }
                }
            }
            _ => {}
        }
    }
}

/// GPUI's modifiers as the tool machine's: ⌥ is `alt`, ⌘ `platform`.
pub(crate) fn machine_modifiers(m: Modifiers) -> model::Modifiers {
    model::Modifiers {
        shift: m.shift,
        control: m.control,
        option: m.alt,
        command: m.platform,
    }
}

/// Deleting `block`'s events (the Eraser, the block menu's Delete).
fn delete(block: &BlockRow) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::Delete {
            events: block.events.clone(),
        },
    }
}

/// Opens the detail editor on `block` of track `lane` in `kind`, which
/// becomes the last-used editor (the block menu's "Open in ...").
fn open_block_detail(d: &mut DocumentModel, lane: u64, block: &BlockRow, kind: DetailEditorKind) {
    d.open_block_detail_with(lane, block, Some(kind));
}

/// Where trim `e` puts its moved edge with the pointer at `to`: the
/// track's display row and the tick (`None` with no pointer, or with its
/// track out of the rows).
fn trim_line(
    d: &DocumentModel,
    e: &EdgeDragState,
    frame: &ArrangementFrame,
    to: Option<model::Point>,
) -> Option<(usize, i64)> {
    let to = to?;
    let row = d.arrange_rows().iter().position(|r| {
        *r == DisplayRow::Track {
            lane: e.source.lane,
        }
    })?;
    let (start, end) = d.edge_preview(e, frame, to.x);
    Some((
        row,
        match e.edge {
            model::Edge::Left => start,
            model::Edge::Right => end,
        },
    ))
}

/// The arrangement's pointer shapes as GPUI's: a trim is the left-right
/// resize.
fn cursor_style(c: ArrangeCursor) -> CursorStyle {
    match c {
        ArrangeCursor::Trim(_) => CursorStyle::ResizeLeftRight,
        ArrangeCursor::Default | ArrangeCursor::SplitAt(_) => CursorStyle::Arrow,
    }
}
