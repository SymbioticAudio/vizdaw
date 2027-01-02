//! The editor state of one document that is not document state (Swift
//! `EditorModel`'s tool, layout and detail parts): the tool, the saved
//! layout and whether a drag is open. `DocumentModel` holds one and
//! exposes it; the selection and edits that need the session are
//! `DocumentModel`'s (`document/editing.rs`).

mod detail;
mod gesture;
mod layout;
mod nudge;
mod slots;
mod snap;
mod windows;

pub use detail::{DetailEditorKind, DetailState, EditorTarget, ListFilter};
pub use gesture::{Gesture, LANE_REMOVED};
pub(crate) use layout::field;
pub use layout::{
    AUTOMATION_LANE_HEIGHT, AUTOMATION_LANE_HEIGHTS, BlockRuleSetting, EditorLayout, LightMode,
    MainView, PaneSetup, PaneSide, PaneState, PaneView, TEMPO_LANE_HEIGHT, TransportMarks,
    ViewLayouts, automation_lane_height, controllers_key, off_list,
};
pub use nudge::NudgeDirection;
pub(crate) use slots::SlotModels;
pub use snap::{Division, Snap};
pub use windows::{
    DetailSlot, MAX_WINDOWS, NOTHING_TO_TEAR_OFF, SlotStates, TornId, TornWindow, sane_frame,
    window_title,
};

use vizdaw_ffi::snapshot::DocSnapshot;

/// Shown when an edit, undo or redo arrives while a drag is open (it
/// would join the drag's undo step, or be lost when it is cancelled).
pub const GESTURE_OPEN: &str = "Finish the drag first.";

/// The editing tool. Not saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tool {
    #[default]
    Arrow,
    Pencil,
    Eraser,
    /// Splits regions in the arrangement (slice midi-regions Task 11).
    Split,
}

impl Tool {
    /// The arrangement's tools, in its tool bar's order.
    pub const ALL: [Tool; 4] = [Tool::Arrow, Tool::Pencil, Tool::Eraser, Tool::Split];

    /// The tools the editors (piano roll, drum grid, list) offer.
    pub const EDITOR: [Tool; 3] = [Tool::Arrow, Tool::Pencil, Tool::Eraser];

    pub fn title(self) -> &'static str {
        match self {
            Tool::Arrow => "Arrow",
            Tool::Pencil => "Pencil",
            Tool::Eraser => "Eraser",
            Tool::Split => "Split",
        }
    }

    /// The control channel's name.
    pub fn name(self) -> &'static str {
        match self {
            Tool::Arrow => "arrow",
            Tool::Pencil => "pencil",
            Tool::Eraser => "eraser",
            Tool::Split => "split",
        }
    }

    /// The tool as the editors and the automation lanes use it: they have
    /// no Split tool, so it acts as the Arrow there.
    pub fn in_editor(self) -> Tool {
        match self {
            Tool::Split => Tool::Arrow,
            t => t,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EditorModel {
    pub tool: Tool,
    layout: EditorLayout,
    /// The drag holding an open edit, if any.
    pub(crate) gesture: Option<Gesture>,
    /// How many gestures have begun (the last one's serial).
    pub(crate) gestures_begun: u64,
    /// The `ui.json` last read or stored: what a save merges into when the
    /// session cannot answer.
    pub(crate) ui_json: Option<String>,
    /// Each slot's list (cursor, last inserted kind, cached rows): the
    /// pane's always, a window's while it shows a List.
    pub(crate) lists: SlotModels<crate::list::ListModel>,
    /// Each slot's piano roll (edit lane, reveal, cached notes, held
    /// note): the pane's always, a window's while it shows a Piano Roll.
    pub(crate) rolls: SlotModels<crate::piano_roll::PianoRollModel>,
    /// The audition notes held, the note-offs to retry.
    pub(crate) audition: crate::audition::Audition,
    /// Exact Mode: a note or block drag opens the Modify panel with its
    /// amounts instead of applying (Swift `EditorModel.exactMode`). Not
    /// saved.
    pub(crate) exact_mode: bool,
    /// The largest torn-off window ID this document has held: a closed
    /// or pruned window's ID is never issued again, so a late event from
    /// its window cannot reach a new one. Not saved.
    pub(crate) torn_high_water: u64,
}

impl EditorModel {
    /// The editor state of a document whose `ui.json` is `json`.
    pub fn new(json: Option<&str>) -> Self {
        EditorModel {
            tool: Tool::Arrow,
            layout: EditorLayout::decode(json),
            gesture: None,
            gestures_begun: 0,
            ui_json: json.map(String::from),
            lists: SlotModels::default(),
            rolls: SlotModels::default(),
            audition: crate::audition::Audition::default(),
            exact_mode: false,
            torn_high_water: 0,
        }
        .noting_ids()
    }

    fn noting_ids(mut self) -> Self {
        self.note_torn_ids();
        self
    }

    /// Raises the high-water mark to every window ID the layout holds.
    fn note_torn_ids(&mut self) {
        if let Some(max) = self.layout.windows.iter().map(|w| w.id.0).max() {
            self.torn_high_water = self.torn_high_water.max(max);
        }
    }

    /// Exact Mode is on (off in every new document).
    pub fn exact_mode(&self) -> bool {
        self.exact_mode
    }

    pub fn set_exact_mode(&mut self, on: bool) {
        self.exact_mode = on;
    }

    pub fn layout(&self) -> &EditorLayout {
        &self.layout
    }

    pub fn update_layout(&mut self, change: impl FnOnce(&mut EditorLayout)) {
        self.note_torn_ids();
        change(&mut self.layout);
        self.note_torn_ids();
    }

    /// A drag holds an open edit (until its end or abort went through).
    pub fn gesture_open(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn gesture(&self) -> Option<&Gesture> {
        self.gesture.as_ref()
    }

    /// Shows `target` in the detail pane in `kind`, else the last-used
    /// editor (the Piano Roll when that one is not in this app yet); the current view's bottom pane shows the editor. The piano
    /// roll's extra lanes stay only while the target is the same; the
    /// list filter and the other saved fields stay. A pending piano roll
    /// reveal is dropped.
    pub fn open_detail(&mut self, target: EditorTarget, kind: Option<DetailEditorKind>) {
        let main = self.layout.views.main;
        self.open_detail_in(target, kind, main);
    }

    /// [`EditorModel::open_detail`], with `main`'s bottom pane showing it
    /// (`ui.pane {main}` sets a view that is not the current one).
    pub fn open_detail_in(
        &mut self,
        target: EditorTarget,
        kind: Option<DetailEditorKind>,
        main: MainView,
    ) {
        self.rolls.pane.reveal = None;
        let l = &mut self.layout;
        let bottom = &mut l.views.setup_mut(main).bottom;
        bottom.shown = true;
        bottom.view = PaneView::Editor;
        let opening = Self::opening_kind_in(l, kind);
        if let Some(k) = kind.filter(|k| k.is_remembered()) {
            l.last_kind = k;
        }
        let kind = opening;
        let mut next = DetailState::new(kind, target);
        if l.detail.as_ref().is_none_or(|old| old.target != target) {
            self.lists.pane.retarget();
        }
        if let Some(old) = l.detail.take() {
            next.list_filter = old.list_filter;
            next.extra = old.extra;
            if old.target != target {
                next.set_lanes(None);
            }
        }
        l.detail = Some(next);
    }

    /// The editor [`EditorModel::open_detail`] opens for `kind`: `kind`,
    /// else the last-used one.
    pub fn opening_kind(&self, kind: Option<DetailEditorKind>) -> DetailEditorKind {
        Self::opening_kind_in(&self.layout, kind)
    }

    fn opening_kind_in(l: &EditorLayout, kind: Option<DetailEditorKind>) -> DetailEditorKind {
        kind.unwrap_or(l.last_kind)
    }

    pub fn close_detail(&mut self) {
        self.layout.detail = None;
    }

    /// The control channel's detail kind: "none" when nothing is open
    /// (whether or not the pane shows).
    pub fn detail_kind_name(&self) -> &'static str {
        self.layout
            .detail
            .as_ref()
            .map_or("none", |d| d.kind.name())
    }

    /// Drops the detail and the windows whose sequence or track is gone
    /// from `s`; the piano roll's shown tracks that are gone leave them
    /// silently (none left is none; `M/EditorModel+Windows.swift:93-129`).
    pub fn prune(&mut self, s: &DocSnapshot) {
        self.note_torn_ids();
        windows::prune_windows(&mut self.layout.windows, s);
        let Some(d) = &mut self.layout.detail else {
            return;
        };
        if windows::target_gone(s, &d.target) {
            self.layout.detail = None;
            return;
        }
        windows::clean_lanes(s, d);
    }
}
