//! The control channel's FFI surface (control spec §4): `core-control`'s
//! server validates and queues requests; Swift takes each [`ControlCall`]
//! on the main thread, executes it and answers with a typed
//! [`ControlResult`] or a [`ControlFailure`], which this module turns into
//! the reply's JSON. The wire schema lives here and in `core-control`;
//! Swift never builds JSON.

use crate::error::VizError;
use crate::guard::{ffi_guard, lock};
use crate::selection::SelectionRow;
use crate::snapshot::{DocSnapshot, LaneRow, TransportState};
use core_control::element::{self as el, ElementRef};
use core_control::keys::{KeyStroke, Modifiers};
use core_control::params::WindowRef;
use core_control::registry::{self, ArgValue};
use core_control::request::{
    Button, Command, CrashAnswer, ExportWhat, PluginKindArg, Pointer, StateTarget,
};
use core_control::server::{Config, Role, Server};
use core_control::wait::{self, DocFacts, Facts, WaitCondition};
use core_control::{ControlError, ErrorCode};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A window a call addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum WindowRefRow {
    /// `NSWindow.windowNumber`.
    Number {
        /// The number.
        number: i64,
    },
    /// The key window.
    Key,
    /// The main window.
    Main,
}

/// What a `co_producer.export_folder` is for (plan 8b Ruling 6); mirrors
/// `core_control::request::ExportWhat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ExportWhatRow {
    /// Stems.
    Stems,
    /// A mix.
    Mix,
    /// A selection.
    Selection,
    /// MIDI.
    Midi,
    /// A DAWproject file.
    Dawproject,
    /// AAF.
    Aaf,
    /// The export for another DAW.
    OtherDaw,
}

fn export_what_row(w: ExportWhat) -> ExportWhatRow {
    match w {
        ExportWhat::Stems => ExportWhatRow::Stems,
        ExportWhat::Mix => ExportWhatRow::Mix,
        ExportWhat::Selection => ExportWhatRow::Selection,
        ExportWhat::Midi => ExportWhatRow::Midi,
        ExportWhat::Dawproject => ExportWhatRow::Dawproject,
        ExportWhat::Aaf => ExportWhatRow::Aaf,
        ExportWhat::OtherDaw => ExportWhatRow::OtherDaw,
    }
}

impl From<ExportWhatRow> for ExportWhat {
    fn from(w: ExportWhatRow) -> Self {
        match w {
            ExportWhatRow::Stems => ExportWhat::Stems,
            ExportWhatRow::Mix => ExportWhat::Mix,
            ExportWhatRow::Selection => ExportWhat::Selection,
            ExportWhatRow::Midi => ExportWhat::Midi,
            ExportWhatRow::Dawproject => ExportWhat::Dawproject,
            ExportWhatRow::Aaf => ExportWhat::Aaf,
            ExportWhatRow::OtherDaw => ExportWhat::OtherDaw,
        }
    }
}

/// An element from `ui.tree`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ElementRefRow {
    /// The ID as given.
    pub id: String,
    /// Child indices from the window down.
    pub path: Vec<u32>,
    /// [`control_element_check`] of the element.
    pub check: u32,
}

/// Where a click or drag lands.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum PointerRow {
    /// An element's centre.
    Element {
        /// Which.
        element: ElementRefRow,
    },
    /// Window points, top-left origin.
    Point {
        /// From the left edge.
        x: f64,
        /// From the top edge.
        y: f64,
    },
}

/// Modifier keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, uniffi::Record)]
pub struct ModifiersRow {
    /// ⇧
    pub shift: bool,
    /// ⌃
    pub control: bool,
    /// ⌥
    pub option: bool,
    /// ⌘
    pub command: bool,
}

/// One key press.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct KeyStrokeRow {
    /// `NSEvent.keyCode`.
    pub key_code: u16,
    /// `NSEvent.characters`.
    pub characters: String,
    /// `NSEvent.charactersIgnoringModifiers`.
    pub unmodified: String,
    /// Held modifiers. (What the stroke runs is the app's: its key
    /// bindings decide, plan 4f Ruling 5.)
    pub modifiers: ModifiersRow,
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MouseButtonRow {
    /// Primary.
    Left,
    /// Secondary.
    Right,
}

/// What `state.get` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum StateTargetRow {
    /// Transport.
    Transport,
    /// Document.
    Document,
    /// Editors.
    Editor,
    /// Selection.
    Selection,
    /// Windows and app alerts.
    Windows,
    /// Media pool.
    Media,
    /// Project format and device rate.
    Project,
    /// Recording (plan 5c).
    Record,
    /// Audio input (plan 5c).
    Input,
    /// Automation modes, touches and suspend (plan 5e-1).
    Automation,
    /// Control surfaces and MIDI learn (plan 5f-1).
    Surfaces,
    /// Its window's main view and panes (plan 7a).
    Layout,
    /// Its mixer's strips (plan 7b Ruling 11).
    Mixer,
    /// The audio editor (plan 7c Ruling 10).
    AudioEditor,
    /// A sequence's regions and references (gap slice Task 18).
    Regions {
        /// The sequence.
        seq: u64,
        /// One track of it.
        lane: Option<u64>,
    },
}

/// One pane of a main view (plan 7a).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PaneRow {
    /// `left`, `bottom` or `right`.
    pub pane: String,
    /// Whether it is shown.
    pub shown: bool,
    /// What it shows.
    pub view: String,
    /// Its width or height in points.
    pub size: f64,
    /// The views it can show.
    pub views: Vec<String>,
}

/// The panes of one main view.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ViewPanesRow {
    /// `arrange` or `mix`.
    pub main: String,
    /// Its panes.
    pub panes: Vec<PaneRow>,
}

/// `state.get layout`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LayoutStateRow {
    /// The current main view.
    pub main: String,
    /// Each main view's panes.
    pub views: Vec<ViewPanesRow>,
    /// The strip the left pane shows, if any.
    pub left_strip: Option<u64>,
    /// What the left pane shows.
    pub left_shows: String,
}

/// One typed box of the audio editor, as the editor shows it (plan 7c
/// Ruling 10).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AudioEditorBoxRow {
    /// The box's name: `gain`, `fade_in`, `fade_out`, `start`, `length` or
    /// `peak`.
    pub name: String,
    /// Its text.
    pub text: String,
}

/// The audio region the editor shows (plan 7c Ruling 10).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AudioEditorRegionRow {
    /// The region's event ID.
    pub event: u64,
    /// Its media ID (0 when unknown).
    pub media: u64,
    /// The media's name (empty when unknown).
    pub name: String,
    /// Gain in dB.
    pub gain_db: f32,
    /// Fade in.
    pub fade_in: crate::events::FadeRow,
    /// Fade out.
    pub fade_out: crate::events::FadeRow,
    /// First media frame played.
    pub source_offset: u64,
    /// Frames played.
    pub length: u64,
    /// The media's frames (0 when unknown).
    pub media_frames: u64,
    /// The media's sample rate (0 when unknown).
    pub sample_rate: u32,
    /// Whether the media is offline or unknown.
    pub offline: bool,
    /// The region's fade in is a crossfade (plan 6c).
    #[uniffi(default = false)]
    pub crossfade: bool,
    /// The region it crosses (the earlier one).
    #[uniffi(default = None)]
    pub crossfade_with: Option<u64>,
}

/// `state.get audio_editor` (plan 7c Ruling 10).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AudioEditorStateRow {
    /// Whether the current view's bottom pane is shown on the audio editor.
    pub shown: bool,
    /// The region it edits, if exactly one audio region is selected.
    pub region: Option<AudioEditorRegionRow>,
    /// What it says instead of a region.
    pub message: Option<String>,
    /// Media frames per point.
    pub frames_per_point: f64,
    /// The media frame at the wave rect's left edge.
    pub origin_frame: f64,
    /// The waveform height factor (1, 2, 4, 8 or 16).
    pub amplitude: u32,
    /// The typed boxes; empty without a region.
    pub boxes: Vec<AudioEditorBoxRow>,
}

/// The after-crash answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum CrashAnswerRow {
    /// Open Normally.
    Normal,
    /// Open with Plugins Off.
    PluginsOff,
    /// Disable the plugins that were loading.
    Disable,
}

/// Answers to the dialogs opening a project may ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, uniffi::Record)]
pub struct RecoveryAnswersRow {
    /// "Open with Plugins Off?"
    pub plugins: Option<CrashAnswerRow>,
    /// "Restore Autosave"
    pub restore_autosave: Option<bool>,
}

/// A `command.run` argument's value.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ControlValue {
    /// A string or path.
    Text {
        /// The string.
        value: String,
    },
    /// A flag.
    Flag {
        /// The flag.
        value: bool,
    },
    /// An integer.
    Int {
        /// The integer.
        value: i64,
    },
}

/// A `command.run` argument.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ControlArg {
    /// Its name.
    pub name: String,
    /// Its value.
    pub value: ControlValue,
}

/// What a `wait` waits for.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum WaitConditionRow {
    /// Playing.
    Playing,
    /// Stopped.
    Stopped,
    /// At or past a tick.
    TickAtLeast {
        /// The tick.
        tick: i64,
    },
    /// At least this many documents.
    DocumentsAtLeast {
        /// How many.
        count: u32,
    },
    /// A visible window titled like this.
    WindowTitled {
        /// Part of the title.
        title: String,
    },
    /// No visible window titled like this.
    WindowGone {
        /// Part of the title.
        title: String,
    },
    /// The detail pane shows this kind (`none`, `piano_roll`, ...).
    DetailKind {
        /// The kind.
        kind: String,
    },
}

/// The target document's state at one pump tick.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct DocFactsRow {
    /// Its transport plays.
    pub playing: bool,
    /// Its transport's tick.
    pub tick: i64,
    /// Its detail pane's kind.
    pub detail_kind: String,
}

/// What one pump tick saw.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct WaitFactsRow {
    /// The target document, if any.
    pub document: Option<DocFactsRow>,
    /// Open documents.
    pub documents: u32,
    /// Visible window titles.
    pub window_titles: Vec<String>,
}

/// A validated request for the app.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ControlRequest {
    /// `command.run`.
    RunCommand {
        /// Registry ID.
        id: String,
        /// Validated arguments.
        args: Vec<ControlArg>,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `state.get`.
    State {
        /// What.
        target: StateTargetRow,
        /// Whose.
        window: Option<WindowRefRow>,
    },
    /// `ui.tree`.
    Tree {
        /// Which window.
        window: Option<WindowRefRow>,
        /// How deep.
        max_depth: u32,
    },
    /// `ui.click`.
    Click {
        /// Which window.
        window: Option<WindowRefRow>,
        /// Where.
        at: PointerRow,
        /// Which button.
        button: MouseButtonRow,
        /// 1–3.
        count: u32,
        /// Held modifiers.
        modifiers: ModifiersRow,
    },
    /// `ui.drag`.
    Drag {
        /// Which window.
        window: Option<WindowRefRow>,
        /// Press.
        from: PointerRow,
        /// Release.
        to: PointerRow,
        /// Intermediate points.
        steps: u32,
        /// Held modifiers.
        modifiers: ModifiersRow,
    },
    /// `ui.key`.
    Key {
        /// Which window.
        window: Option<WindowRefRow>,
        /// Clicked first.
        focus: Option<ElementRefRow>,
        /// In order.
        strokes: Vec<KeyStrokeRow>,
    },
    /// `ui.screenshot`.
    Screenshot {
        /// Which window.
        window: Option<WindowRefRow>,
        /// Where to write the PNG.
        path: String,
        /// Pixels per point (None: the window's).
        scale: Option<f64>,
        /// Capture the window as the window server shows it (needs Screen
        /// Recording access) instead of drawing it in-app.
        live: bool,
    },
    /// `app.new_demo`.
    NewDemo {
        /// With an audio lane.
        audio: bool,
    },
    /// `app.open`.
    Open {
        /// The package.
        path: String,
        /// Dialog answers.
        answers: RecoveryAnswersRow,
    },
    /// `app.quit`; `discard`: quit even with unsaved songs (R7).
    Quit {
        /// Quit even though songs have unsaved changes.
        discard: bool,
    },
    /// `wait`.
    Wait {
        /// What.
        condition: WaitConditionRow,
        /// Whose.
        window: Option<WindowRefRow>,
        /// At most this long.
        timeout_ms: u64,
    },
    /// `co_producer.begin` (plan 8a Task 4).
    CoProducerBegin {
        /// What the composer asked for.
        name: String,
        /// The composer's own words for the notes (plan 8b Ruling 9).
        asked: Option<String>,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.end`.
    CoProducerEnd {
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.status`.
    CoProducerStatus {
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.preview`.
    CoProducerPreview {
        /// The planned commands, in order.
        plan: Vec<crate::co_producer::PlannedRow>,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.apply`.
    CoProducerApply {
        /// The preview's one-time token.
        token: String,
        /// The previewed commands, again.
        plan: Vec<crate::co_producer::PlannedRow>,
        /// Whose document.
        window: Option<WindowRefRow>,
        /// What the host calls itself: a label only (plan 8b Ruling 11).
        client: Option<String>,
    },
    /// `co_producer.notes` (plan 8b Ruling 9).
    CoProducerNotes {
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.note`.
    CoProducerNote {
        /// The note, already checked.
        text: String,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.export_folder` (Ruling 6).
    CoProducerExportFolder {
        /// What the export is.
        what: ExportWhatRow,
        /// The folder to make it in, already checked by the gate.
        parent: Option<String>,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.export` (plan 8c Ruling 1): the whole export in one
    /// call, into a new dated folder.
    CoProducerExport {
        /// What to export; never `Selection`.
        what: ExportWhatRow,
        /// The folder to make the dated folder in, already checked by the
        /// gate.
        parent: Option<String>,
        /// The strips, already checked: 1 to 64 unique IDs.
        strips: Option<Vec<u64>>,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.plugins` (plan 8d Ruling 5): the plug-ins Co-Producer
    /// may use.
    CoProducerPlugins {
        /// Only instruments or only effects; None: both.
        kind: Option<crate::catalog::PluginKindTag>,
    },
    /// `co_producer.params` (plan 8d Ruling 5): a loaded plug-in's
    /// parameters.
    CoProducerParams {
        /// The slot, already checked: at least 1.
        slot: u64,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.starter` (plan 8e Ruling 5): a new untitled song set
    /// up from a spec.
    CoProducerStarter {
        /// The spec's JSON text, already checked by `starter::parse`.
        spec: String,
    },
    /// `co_producer.midi_notes` (plan 8e Ruling 3): a track's notes.
    CoProducerMidiNotes {
        /// The sequence, already checked: 0 or more.
        seq: u64,
        /// The track, already checked: 0 or more.
        lane: u64,
        /// The first tick, given with `end` or not at all.
        start: Option<u64>,
        /// The end tick, after `start`.
        end: Option<u64>,
        /// What to read (gap slice Task 19): words of
        /// `core_control::request::MIDI_READ_KINDS`, each once.
        kinds: Vec<String>,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.automation` (plan 8e Ruling 7): a target's automation.
    CoProducerAutomation {
        /// The sequence, already checked: 0 or more.
        seq: u64,
        /// The target, already checked against `automation.gesture`'s
        /// grammar.
        target: String,
        /// The first tick.
        start: u64,
        /// The last tick, after `start`.
        end: u64,
        /// Whose document.
        window: Option<WindowRefRow>,
    },
    /// `co_producer.metrics` (plan 8f Ruling 6): where the composer's time
    /// has gone.
    CoProducerMetrics {
        /// Today and the `days - 1` before it, already checked: 1 to
        /// 3650; None: all time.
        days: Option<u32>,
        /// Whose document is "this song".
        window: Option<WindowRefRow>,
    },
}

/// Who a Co-Producer call came from (plan 8b Ruling 11): its connection
/// and the audit token read when it connected.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PeerRow {
    /// The connection, numbered from 1 per server and never reused.
    pub conn: u64,
    /// The peer's `audit_token_t`: eight words, its pid in word 5.
    pub audit_token: Vec<u32>,
}

/// A request and the token to answer it with.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ControlCall {
    /// Answer with this.
    pub token: u64,
    /// The request.
    pub request: ControlRequest,
    /// The peer, when the server read one (the Co-Producer socket on
    /// macOS); None on the developer channel.
    pub peer: Option<PeerRow>,
}

/// An alert the app would have shown.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct AlertRow {
    /// Its title.
    pub title: String,
    /// Its message.
    pub message: String,
}

/// What a detail pane or torn-off editor shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct DetailRow {
    /// `piano_roll`, `list`, `strip_chart` or `drum_grid`.
    pub kind: String,
    /// The target's sequence.
    pub seq: u64,
    /// Its lane (lane and block targets).
    pub lane: Option<u64>,
    /// A block target's start tick.
    pub start: Option<i64>,
    /// A block target's end tick.
    pub end: Option<i64>,
}

/// A torn-off editor window.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct TornRow {
    /// Its layout ID.
    pub id: String,
    /// What it shows.
    pub detail: DetailRow,
}

/// A document's editors.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct EditorStateRow {
    /// The detail pane (None: empty).
    pub detail: Option<DetailRow>,
    /// Torn-off editor windows.
    pub windows: Vec<TornRow>,
    /// `arrow`, `pencil`, `eraser` or `split`.
    pub tool: String,
    /// Snap on.
    pub snap_enabled: bool,
    /// Snap division, snake_case: `bar`, `half`, `quarter`, `eighth`,
    /// `sixteenth`, `thirty_second` (plan 4f Ruling 1).
    pub snap_division: String,
    /// Exact mode on.
    pub exact_mode: bool,
    /// A drag is open.
    pub gesture: bool,
    /// The editors' status line.
    pub status: Option<String>,
    /// Step entry while it is on (plan 4f).
    pub step: Option<StepEntryStateRow>,
    /// The transport's marks (plan 4f Ruling 7).
    pub marks: TransportMarksRow,
}

/// Step entry as `state.get editor` shows it (plan 4f).
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct StepEntryStateRow {
    /// The sequence steps go into.
    pub seq: u64,
    /// The lane.
    pub lane: u64,
    /// Where the next step goes.
    pub tick: i64,
    /// The note value, snake_case (`quarter`, `thirty_second`).
    pub value: String,
    /// Dotted.
    pub dotted: bool,
    /// Triplet.
    pub triplet: bool,
    /// Steps Delete Last Step can take back.
    pub steps: u32,
}

/// The transport's locators, punch range and record modes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct TransportMarksRow {
    /// Locators 0–9 (None: not set).
    pub locators: Vec<Option<i64>>,
    /// Punch in.
    pub punch_in: i64,
    /// Punch out.
    pub punch_out: i64,
    /// Punch on.
    pub punch: bool,
    /// Overdub on.
    pub overdub: bool,
}

/// Kinds of VizDAW window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum WindowKindRow {
    /// A document window.
    Document,
    /// A mixer.
    Mixer,
    /// A torn-off editor.
    Editor,
    /// A plugin window.
    Plugin,
    /// A select-and-modify panel.
    ModifyPanel,
    /// The Plugin Manager.
    PluginManager,
    /// Settings.
    Settings,
    /// Anything else (menus' windows are not listed).
    Other,
    /// A media pool window (plan 5b).
    MediaPool,
}

/// A VizDAW window.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WindowRow {
    /// `NSWindow.windowNumber`.
    pub number: i64,
    /// Its title.
    pub title: String,
    /// Its kind.
    pub kind: WindowKindRow,
    /// Its document's ID, if it has one.
    pub doc: Option<String>,
    /// Key window.
    pub key: bool,
    /// Main window.
    pub main: bool,
    /// On screen.
    pub visible: bool,
    /// Frame in screen points (AppKit, bottom-left origin).
    pub x: f64,
    /// Frame origin y.
    pub y: f64,
    /// Width in points.
    pub width: f64,
    /// Height in points.
    pub height: f64,
}

/// One accessibility element, in pre-order; `path` places it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct UiNodeRow {
    /// Child indices from the window down.
    pub path: Vec<u32>,
    /// `AXButton`, `AXGroup`, ...
    pub role: String,
    /// Subrole, if any.
    pub subrole: Option<String>,
    /// Accessibility label.
    pub label: Option<String>,
    /// Title.
    pub title: Option<String>,
    /// Value as text.
    pub value: Option<String>,
    /// Frame in window points, top-left origin.
    pub x: f64,
    /// Frame y.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
    /// Enabled.
    pub enabled: bool,
    /// Selected.
    pub selected: bool,
    /// Has keyboard focus.
    pub focused: bool,
    /// Actions it supports (`press`, ...).
    pub actions: Vec<String>,
}

/// What a call came to.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ControlResult {
    /// `state.get media`.
    Media {
        /// Document ID.
        doc: String,
        /// The pool.
        items: Vec<crate::media::MediaRow>,
    },
    /// `state.get project`.
    Project {
        /// Document ID.
        doc: String,
        /// Format, mismatched media, device rate.
        info: crate::format::ProjectInfoRow,
        /// The song info.
        song_info: crate::interchange::SongInfoRow,
    },
    /// `state.get record` (plan 5c).
    Record {
        /// Document ID.
        doc: String,
        /// What recording is doing.
        state: crate::record::RecordStateRow,
    },
    /// `state.get input` (plan 5c; plan 5d-1 Ruling 26).
    InputState {
        /// Document ID.
        doc: String,
        /// What the input offers.
        info: crate::live::InputInfoRow,
        /// Each input channel's peak since the last read.
        levels: Vec<f32>,
    },
    /// `state.get automation` (plan 5e-1).
    Automation {
        /// Document ID.
        doc: String,
        /// Its strips' modes, the touched targets, suspend and writing.
        state: crate::automation::AutomationStateRow,
    },
    /// `state.get surfaces` (plan 5f-1): `doc` is None (and `feedback`
    /// empty) without a document (pre-flight M29).
    Surfaces {
        /// Document ID, if one is open.
        doc: Option<String>,
        /// The surfaces, their feedback, the learn and the problems.
        state: crate::surfaces::SurfaceStateRow,
    },
    /// `state.get layout` (plan 7a).
    Layout {
        /// Document ID.
        doc: String,
        /// The main view and panes.
        layout: LayoutStateRow,
    },
    /// `state.get mixer` (plan 7b Ruling 11).
    Mixer {
        /// Document ID.
        doc: String,
        /// Its strips, master last.
        mixer: crate::mixer::MixerSnapshot,
    },
    /// `state.get audio_editor` (plan 7c Ruling 10).
    AudioEditor {
        /// Document ID.
        doc: String,
        /// The editor's region, zoom and boxes.
        editor: AudioEditorStateRow,
    },
    /// `destination.measure_return` (plan 5c-2).
    Measured {
        /// Document ID.
        doc: String,
        /// The destination measured.
        dest: u64,
        /// The return latency set, in ms.
        return_latency_ms: f32,
        /// Notes whose onset was found.
        onsets: u32,
    },
    /// `command.run`.
    Ran {
        /// Registry ID.
        command: String,
        /// The document it acted on or made.
        doc: Option<String>,
        /// The window it opened.
        window: Option<i64>,
        /// The undo label afterwards.
        undo_label: Option<String>,
        /// The editors' status line afterwards.
        status: Option<String>,
    },
    /// `file.import_midi`, `file.export_midi`, `file.export_midi_clip` and
    /// `file.interchange_report` (plan 6a).
    Interchange {
        /// Registry ID.
        command: String,
        /// The document it acted on or made.
        doc: String,
        /// The window it opened (an import as a new project).
        window: Option<i64>,
        /// The undo label afterwards.
        undo_label: Option<String>,
        /// What the import or export did (or the check would do).
        report: Option<crate::interchange::ReportRow>,
        /// The absolute paths an export put in place.
        written: Vec<String>,
    },
    /// `state.get transport`.
    Transport {
        /// Document ID.
        doc: String,
        /// Its transport.
        state: TransportState,
    },
    /// `state.get document`.
    Document {
        /// Document ID.
        doc: String,
        /// Its package, once saved.
        path: Option<String>,
        /// Its snapshot.
        snapshot: DocSnapshot,
        /// The sidebar's sequence.
        selected_seq: Option<u64>,
        /// That sequence's lanes.
        lanes: Vec<LaneRow>,
        /// That sequence's markers, in order (plan 8c Ruling 4).
        markers: Vec<crate::events::MarkerRow>,
        /// That sequence's loop range, if set (slice s88).
        loop_range: Option<crate::selection::TickRange>,
        /// The destinations, with their return latency and MIDI mix.
        destinations: Vec<crate::mixer::DestRow>,
        /// The alert its window would show.
        alert: Option<AlertRow>,
        /// Tempo and meter maps, comments, key slots and play settings.
        read: crate::regions_read::DocumentReadRow,
    },
    /// `state.get regions` (gap slice Task 18).
    Regions {
        /// Document ID.
        doc: String,
        /// The sequence read.
        seq: u64,
        /// The regions and references.
        rows: Vec<crate::regions_read::RegionReadRow>,
    },
    /// `state.get editor`.
    Editor {
        /// Document ID.
        doc: String,
        /// Its editors.
        editor: EditorStateRow,
    },
    /// `state.get selection`.
    Selection {
        /// Document ID.
        doc: String,
        /// Its selection.
        selection: SelectionRow,
    },
    /// `state.get windows`.
    Windows {
        /// Every VizDAW window, front to back.
        windows: Vec<WindowRow>,
        /// App-level alerts not shown (the channel suppresses them).
        alerts: Vec<AlertRow>,
        /// The app's theme ID (plan 7b Ruling 11): app-wide, not per window.
        theme: String,
    },
    /// `ui.tree`.
    Tree {
        /// The window.
        window: i64,
        /// Pre-order nodes.
        nodes: Vec<UiNodeRow>,
        /// The node cap cut the tree.
        truncated: bool,
    },
    /// `ui.click`, `ui.drag`, `ui.key`.
    Input {
        /// The window.
        window: i64,
        /// Events sent.
        events: u32,
        /// Where the last mouse event went (0 for keys).
        x: f64,
        /// Its y.
        y: f64,
    },
    /// `ui.screenshot`.
    Screenshot {
        /// The window.
        window: i64,
        /// The PNG.
        path: String,
        /// Pixels.
        width: u32,
        /// Pixels.
        height: u32,
    },
    /// `app.new_demo`, `app.open`.
    Opened {
        /// The new document.
        doc: String,
        /// Its window.
        window: i64,
    },
    /// `app.quit`.
    Quitting,
    /// `wait`.
    Waited {
        /// The condition's name.
        condition: String,
        /// How long it took.
        elapsed_ms: u64,
    },
    /// `co_producer.begin`, `co_producer.end` and `co_producer.status`
    /// (plan 8a Task 4).
    CoProducerRequest {
        /// Document ID.
        doc: String,
        /// The open request, if any.
        request: Option<crate::co_producer::CoProducerRequestRow>,
        /// The undo label afterwards.
        undo_label: Option<String>,
    },
    /// `co_producer.preview`.
    CoProducerPreview {
        /// Document ID.
        doc: String,
        /// What would change, and the token.
        preview: crate::co_producer::PreviewRow,
    },
    /// `co_producer.apply`.
    CoProducerApplied {
        /// Document ID.
        doc: String,
        /// One line per planned command: done, its failure, or not run.
        results: Vec<String>,
        /// The undo label afterwards.
        undo_label: Option<String>,
    },
    /// `co_producer.notes` (plan 8b Ruling 4). `co_producer.note`
    /// answers [`ControlResult::CoProducerRequest`].
    CoProducerNotes {
        /// Document ID.
        doc: String,
        /// The song's notes.
        notes: crate::session::NotesRow,
    },
    /// `co_producer.export_folder` (Ruling 6).
    CoProducerFolder {
        /// Document ID.
        doc: String,
        /// The new folder.
        path: String,
    },
    /// `co_producer.export` (plan 8c Ruling 1), when its job ended.
    CoProducerExported {
        /// Document ID.
        doc: String,
        /// The new dated folder.
        folder: String,
        /// The files the job wrote.
        written: Vec<String>,
        /// The interchange report's summary for DAWproject, AAF and MIDI.
        summary: Option<String>,
    },
    /// `co_producer.plugins` (plan 8d Ruling 5): the plug-ins Co-Producer
    /// may use.
    CoProducerPlugins {
        /// Built-ins first, then instruments, then effects.
        plugins: Vec<crate::mixer_chores::CoProducerPluginRow>,
        /// More were usable than listed.
        truncated: bool,
    },
    /// `co_producer.params` (plan 8d Ruling 5): a loaded plug-in's
    /// parameters.
    CoProducerParams {
        /// Document ID.
        doc: String,
        /// The slot, its plug-in and its parameters.
        row: crate::session::co_producer_mixer::CoProducerParamsRow,
    },
    /// `co_producer.midi_notes` (plan 8e Ruling 3): a track's notes.
    CoProducerMidiNotes {
        /// Document ID.
        doc: String,
        /// The track and its notes.
        row: crate::creative::CoProducerNotesRow,
    },
    /// `co_producer.automation` (plan 8e Ruling 7): a target's
    /// automation in its own units.
    CoProducerAutomation {
        /// Document ID.
        doc: String,
        /// The target, its units, bars and points.
        row: crate::creative::CoProducerCurveRow,
    },
    /// `co_producer.starter` (plan 8e Ruling 5): the new song it made.
    CoProducerStarter {
        /// The new document's ID.
        doc: String,
        /// Its window.
        window: i64,
        /// What the starter made, and its fallback lines.
        row: crate::starter::CoProducerStarterRow,
    },
    /// `settings.co_producer_answer` (plan 8b Ruling 11): what the
    /// approval sheet it answered asked.
    CoProducerApprovalAnswered {
        /// The asking app as the sheet names it.
        app: String,
        /// "known", "unverified" or "unknown".
        kind: String,
        /// What the app calls itself, if anything.
        label: Option<String>,
        /// The host's path, when VizDAW could read it.
        path: Option<String>,
        /// The preview's items the sheet listed.
        items: Vec<crate::co_producer::ChangeItemRow>,
    },
    /// `co_producer.metrics` (plan 8f Ruling 6): where the composer's time
    /// has gone.
    CoProducerMetrics {
        /// Counting is on now.
        on: bool,
        /// The summary.
        row: crate::metrics::MetricsSummaryRow,
    },
}

/// Error codes (control spec §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ControlErrorCode {
    /// `parse_error`
    ParseError,
    /// `invalid_request`
    InvalidRequest,
    /// `unknown_command`
    UnknownCommand,
    /// `invalid_params`
    InvalidParams,
    /// `unknown_id`
    UnknownId,
    /// `no_document`
    NoDocument,
    /// `no_window`
    NoWindow,
    /// `no_element`
    NoElement,
    /// `dialog_required`
    DialogRequired,
    /// `busy`
    Busy,
    /// `failed`
    Failed,
    /// `unavailable`
    Unavailable,
    /// `timeout`
    Timeout,
    /// `shutting_down`
    ShuttingDown,
    /// `internal` (`Internal` is a Swift keyword when lower-cased).
    InternalFailure,
    /// `not_allowed` (plan 8a Ruling 11).
    NotAllowed,
    /// `unsaved_changes` (next small fixes Task 6, R7).
    UnsavedChanges,
}

/// A failed call.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ControlFailure {
    /// The code.
    pub code: ControlErrorCode,
    /// One sentence.
    pub message: String,
    /// The dialog it would have opened.
    pub dialog: Option<String>,
}

fn code_of(c: ControlErrorCode) -> ErrorCode {
    match c {
        ControlErrorCode::ParseError => ErrorCode::ParseError,
        ControlErrorCode::InvalidRequest => ErrorCode::InvalidRequest,
        ControlErrorCode::UnknownCommand => ErrorCode::UnknownCommand,
        ControlErrorCode::InvalidParams => ErrorCode::InvalidParams,
        ControlErrorCode::UnknownId => ErrorCode::UnknownId,
        ControlErrorCode::NoDocument => ErrorCode::NoDocument,
        ControlErrorCode::NoWindow => ErrorCode::NoWindow,
        ControlErrorCode::NoElement => ErrorCode::NoElement,
        ControlErrorCode::DialogRequired => ErrorCode::DialogRequired,
        ControlErrorCode::Busy => ErrorCode::Busy,
        ControlErrorCode::Failed => ErrorCode::Failed,
        ControlErrorCode::Unavailable => ErrorCode::Unavailable,
        ControlErrorCode::Timeout => ErrorCode::Timeout,
        ControlErrorCode::ShuttingDown => ErrorCode::ShuttingDown,
        ControlErrorCode::InternalFailure => ErrorCode::Internal,
        ControlErrorCode::NotAllowed => ErrorCode::NotAllowed,
        ControlErrorCode::UnsavedChanges => ErrorCode::UnsavedChanges,
    }
}

fn window_row(w: Option<WindowRef>) -> Option<WindowRefRow> {
    w.map(|w| match w {
        WindowRef::Number(number) => WindowRefRow::Number { number },
        WindowRef::Key => WindowRefRow::Key,
        WindowRef::Main => WindowRefRow::Main,
    })
}

fn element_row(e: ElementRef) -> ElementRefRow {
    ElementRefRow {
        id: e.id,
        path: e.path,
        check: e.check,
    }
}

fn pointer_row(p: Pointer) -> PointerRow {
    match p {
        Pointer::Element(e) => PointerRow::Element {
            element: element_row(e),
        },
        Pointer::Point { x, y } => PointerRow::Point { x, y },
    }
}

fn modifiers_row(m: Modifiers) -> ModifiersRow {
    ModifiersRow {
        shift: m.shift,
        control: m.control,
        option: m.option,
        command: m.command,
    }
}

fn stroke_row(k: KeyStroke) -> KeyStrokeRow {
    KeyStrokeRow {
        key_code: k.key_code,
        characters: k.characters,
        unmodified: k.unmodified,
        modifiers: modifiers_row(k.modifiers),
    }
}

/// The FFI form of a wait condition.
pub fn condition_row(c: WaitCondition) -> WaitConditionRow {
    match c {
        WaitCondition::Playing => WaitConditionRow::Playing,
        WaitCondition::Stopped => WaitConditionRow::Stopped,
        WaitCondition::TickAtLeast(tick) => WaitConditionRow::TickAtLeast { tick },
        WaitCondition::DocumentsAtLeast(count) => WaitConditionRow::DocumentsAtLeast { count },
        WaitCondition::WindowTitled(title) => WaitConditionRow::WindowTitled { title },
        WaitCondition::WindowGone(title) => WaitConditionRow::WindowGone { title },
        WaitCondition::DetailKind(kind) => WaitConditionRow::DetailKind { kind },
    }
}

fn condition_of(c: WaitConditionRow) -> WaitCondition {
    match c {
        WaitConditionRow::Playing => WaitCondition::Playing,
        WaitConditionRow::Stopped => WaitCondition::Stopped,
        WaitConditionRow::TickAtLeast { tick } => WaitCondition::TickAtLeast(tick),
        WaitConditionRow::DocumentsAtLeast { count } => WaitCondition::DocumentsAtLeast(count),
        WaitConditionRow::WindowTitled { title } => WaitCondition::WindowTitled(title),
        WaitConditionRow::WindowGone { title } => WaitCondition::WindowGone(title),
        WaitConditionRow::DetailKind { kind } => WaitCondition::DetailKind(kind),
    }
}

fn facts_of(f: WaitFactsRow) -> Facts {
    Facts {
        document: f.document.map(|d| DocFacts {
            playing: d.playing,
            tick: d.tick,
            detail_kind: d.detail_kind,
        }),
        documents: f.documents,
        window_titles: f.window_titles,
    }
}

/// The request for the app, or None for a command the server answers.
pub fn request_of(c: Command, screenshot: impl FnOnce() -> PathBuf) -> Option<ControlRequest> {
    Some(match c {
        // `manual.search` is the GPUI app's: `next_call` answers it
        // `unavailable` here.
        Command::CommandsList | Command::Ping | Command::ManualSearch { .. } => return None,
        // Only the Co-Producer socket queues these (plan 8a Ruling 11).
        Command::CoProducerBegin {
            name,
            asked,
            window,
        } => ControlRequest::CoProducerBegin {
            name,
            asked,
            window: window_row(window),
        },
        Command::CoProducerNotes { window } => ControlRequest::CoProducerNotes {
            window: window_row(window),
        },
        Command::CoProducerNote { text, window } => ControlRequest::CoProducerNote {
            text,
            window: window_row(window),
        },
        Command::CoProducerExportFolder {
            what,
            parent,
            window,
        } => ControlRequest::CoProducerExportFolder {
            what: export_what_row(what),
            parent: parent.map(|p| p.to_string_lossy().into_owned()),
            window: window_row(window),
        },
        Command::CoProducerExport {
            what,
            parent,
            strips,
            window,
        } => ControlRequest::CoProducerExport {
            what: export_what_row(what),
            parent: parent.map(|p| p.to_string_lossy().into_owned()),
            strips,
            window: window_row(window),
        },
        Command::CoProducerPlugins { kind } => ControlRequest::CoProducerPlugins {
            kind: kind.map(|k| match k {
                PluginKindArg::Instrument => crate::catalog::PluginKindTag::Instrument,
                PluginKindArg::Effect => crate::catalog::PluginKindTag::Effect,
            }),
        },
        Command::CoProducerParams { slot, window } => ControlRequest::CoProducerParams {
            slot,
            window: window_row(window),
        },
        Command::CoProducerStarter { spec } => ControlRequest::CoProducerStarter {
            spec: spec.to_string(),
        },
        Command::CoProducerMidiNotes {
            seq,
            lane,
            range,
            kinds,
            window,
        } => ControlRequest::CoProducerMidiNotes {
            seq,
            lane,
            start: range.map(|r| r.0),
            end: range.map(|r| r.1),
            kinds,
            window: window_row(window),
        },
        Command::CoProducerAutomation {
            seq,
            target,
            start,
            end,
            window,
        } => ControlRequest::CoProducerAutomation {
            seq,
            target,
            start,
            end,
            window: window_row(window),
        },
        Command::CoProducerMetrics { days, window } => ControlRequest::CoProducerMetrics {
            days,
            window: window_row(window),
        },
        Command::CoProducerEnd { window } => ControlRequest::CoProducerEnd {
            window: window_row(window),
        },
        Command::CoProducerStatus { window } => ControlRequest::CoProducerStatus {
            window: window_row(window),
        },
        Command::CoProducerPreview { plan, window } => ControlRequest::CoProducerPreview {
            plan: plan
                .into_iter()
                .map(crate::co_producer::planned_row)
                .collect(),
            window: window_row(window),
        },
        Command::CoProducerApply {
            token,
            plan,
            window,
            client,
        } => ControlRequest::CoProducerApply {
            token,
            plan: plan
                .into_iter()
                .map(crate::co_producer::planned_row)
                .collect(),
            window: window_row(window),
            client,
        },
        Command::CommandRun { id, args, window } => ControlRequest::RunCommand {
            id,
            args: args
                .into_iter()
                .map(|(name, v)| ControlArg {
                    name,
                    value: match v {
                        ArgValue::Text(value) => ControlValue::Text { value },
                        ArgValue::Flag(value) => ControlValue::Flag { value },
                        ArgValue::Int(value) => ControlValue::Int { value },
                    },
                })
                .collect(),
            window: window_row(window),
        },
        Command::StateGet { target, window } => ControlRequest::State {
            target: match target {
                StateTarget::Transport => StateTargetRow::Transport,
                StateTarget::Document => StateTargetRow::Document,
                StateTarget::Editor => StateTargetRow::Editor,
                StateTarget::Selection => StateTargetRow::Selection,
                StateTarget::Windows => StateTargetRow::Windows,
                StateTarget::Media => StateTargetRow::Media,
                StateTarget::Project => StateTargetRow::Project,
                StateTarget::Record => StateTargetRow::Record,
                StateTarget::Input => StateTargetRow::Input,
                StateTarget::Automation => StateTargetRow::Automation,
                StateTarget::Surfaces => StateTargetRow::Surfaces,
                StateTarget::Layout => StateTargetRow::Layout,
                StateTarget::Mixer => StateTargetRow::Mixer,
                StateTarget::AudioEditor => StateTargetRow::AudioEditor,
                StateTarget::Regions { seq, lane } => StateTargetRow::Regions { seq, lane },
            },
            window: window_row(window),
        },
        Command::UiTree { window, max_depth } => ControlRequest::Tree {
            window: window_row(window),
            max_depth,
        },
        Command::UiClick {
            window,
            at,
            button,
            count,
            modifiers,
        } => ControlRequest::Click {
            window: window_row(window),
            at: pointer_row(at),
            button: match button {
                Button::Left => MouseButtonRow::Left,
                Button::Right => MouseButtonRow::Right,
            },
            count,
            modifiers: modifiers_row(modifiers),
        },
        Command::UiDrag {
            window,
            from,
            to,
            steps,
            modifiers,
        } => ControlRequest::Drag {
            window: window_row(window),
            from: pointer_row(from),
            to: pointer_row(to),
            steps,
            modifiers: modifiers_row(modifiers),
        },
        Command::UiKey {
            window,
            focus,
            strokes,
        } => ControlRequest::Key {
            window: window_row(window),
            focus: focus.map(element_row),
            strokes: strokes.into_iter().map(stroke_row).collect(),
        },
        Command::UiScreenshot {
            window,
            path,
            scale,
            live,
        } => ControlRequest::Screenshot {
            window: window_row(window),
            path: path
                .unwrap_or_else(screenshot)
                .to_string_lossy()
                .into_owned(),
            scale,
            live,
        },
        Command::AppNewDemo { audio } => ControlRequest::NewDemo { audio },
        Command::AppOpen { path, answers } => ControlRequest::Open {
            path: path.to_string_lossy().into_owned(),
            answers: RecoveryAnswersRow {
                plugins: answers.plugins.map(|a| match a {
                    CrashAnswer::Normal => CrashAnswerRow::Normal,
                    CrashAnswer::Off => CrashAnswerRow::PluginsOff,
                    CrashAnswer::Disable => CrashAnswerRow::Disable,
                }),
                restore_autosave: answers.restore_autosave,
            },
        },
        Command::AppQuit { discard } => ControlRequest::Quit { discard },
        Command::Wait {
            condition,
            window,
            timeout_ms,
        } => ControlRequest::Wait {
            condition: condition_row(condition),
            window: window_row(window),
            timeout_ms,
        },
    })
}

/// The name an element ID and its check are made of: the label, or the
/// title when the label is absent or empty (control spec §5.4).
fn id_label<'a>(label: Option<&'a str>, title: Option<&'a str>) -> &'a str {
    label.filter(|l| !l.is_empty()).or(title).unwrap_or("")
}

fn frame(x: f64, y: f64, width: f64, height: f64) -> Value {
    json!({ "x": x, "y": y, "width": width, "height": height })
}

fn alert_json(a: &AlertRow) -> Value {
    json!({ "title": a.title, "message": a.message })
}

fn detail_json(d: &DetailRow) -> Value {
    json!({ "kind": d.kind, "seq": d.seq, "lane": d.lane, "start": d.start, "end": d.end })
}

fn node_json(n: &UiNodeRow) -> Value {
    let mut o = Map::new();
    let name = id_label(n.label.as_deref(), n.title.as_deref());
    o.insert("id".into(), json!(el::element_id(&n.path, &n.role, name)));
    o.insert("role".into(), json!(n.role));
    for (k, v) in [
        ("subrole", &n.subrole),
        ("label", &n.label),
        ("title", &n.title),
        ("value", &n.value),
    ] {
        if let Some(v) = v.as_ref().filter(|v| !v.is_empty()) {
            o.insert(k.into(), json!(v));
        }
    }
    o.insert("frame".into(), frame(n.x, n.y, n.width, n.height));
    o.insert("enabled".into(), json!(n.enabled));
    if n.selected {
        o.insert("selected".into(), json!(true));
    }
    if n.focused {
        o.insert("focused".into(), json!(true));
    }
    if !n.actions.is_empty() {
        o.insert("actions".into(), json!(n.actions));
    }
    Value::Object(o)
}

/// Nests pre-order nodes by their paths (a node whose parent is missing
/// stays at the top).
fn tree_json(nodes: &[UiNodeRow]) -> Vec<Value> {
    let mut built: BTreeMap<Vec<u32>, Value> = nodes
        .iter()
        .map(|n| (n.path.clone(), node_json(n)))
        .collect();
    let mut paths: Vec<Vec<u32>> = built.keys().cloned().collect();
    // Deepest first, siblings in index order (the sort is stable).
    paths.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let mut roots = Vec::new();
    for p in paths {
        let Some(v) = built.remove(&p) else { continue };
        let parent = p.split_last().map(|(_, rest)| rest).unwrap_or(&[]);
        match built.get_mut(parent).and_then(Value::as_object_mut) {
            Some(o) if !parent.is_empty() => {
                if let Some(a) = o
                    .entry("children")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                {
                    a.push(v);
                }
            }
            _ => roots.push(v),
        }
    }
    // Children were added deepest-first; sibling order holds per parent,
    // roots come out in index order.
    roots
}

/// The maps the document read holds for sequence `seq`.
fn maps_of(
    read: &crate::regions_read::DocumentReadRow,
    seq: u64,
) -> Option<&crate::regions_read::SeqMapsRow> {
    read.maps.iter().find(|m| m.seq == seq)
}

/// The play settings the document read holds for track `lane` of `seq`.
fn play_of(
    read: &crate::regions_read::DocumentReadRow,
    seq: Option<u64>,
    lane: u64,
) -> Option<&crate::regions_read::LanePlayRow> {
    read.play
        .iter()
        .find(|p| Some(p.seq) == seq && p.lane == lane)
}

/// One row of `state.get regions`.
fn region_json(r: &crate::regions_read::RegionReadRow) -> Value {
    json!({
        "event": r.event, "lane": r.lane, "kind": r.kind, "name": r.name, "media": r.media,
        "mute": r.mute, "loop_count": r.loop_count, "events": r.events,
        "tick": r.tick, "length": r.length, "source_offset": r.source_offset,
        "gain_db": r.gain_db, "fade_in_ms": r.fade_in_ms, "fade_out_ms": r.fade_out_ms,
        "fade_in_shape": r.fade_in_shape, "fade_out_shape": r.fade_out_shape,
        "reference": r.reference.as_ref().map(|x| json!({
            "target": x.target, "target_name": x.target_name, "length": x.length,
            "loop_count": x.loop_count, "transpose": x.transpose,
        })),
    })
}

/// The song info's 13 fields, empty text when unset.
fn song_info_json(i: &crate::interchange::SongInfoRow) -> Value {
    let t = |f: &Option<String>| f.clone().unwrap_or_default();
    json!({
        "title": t(&i.title), "artist": t(&i.artist), "album": t(&i.album),
        "original_artist": t(&i.original_artist), "composer": t(&i.composer),
        "songwriter": t(&i.songwriter), "producer": t(&i.producer),
        "arranger": t(&i.arranger), "year": t(&i.year), "genre": t(&i.genre),
        "copyright": t(&i.copyright), "website": t(&i.website), "comment": t(&i.comment),
    })
}

/// `lane`, a track's row, without the flags of hiding and locking that are
/// off while the app does not offer them: what no one can use is not told.
fn told_flags(mut lane: Value) -> Value {
    use core_control::track_flags::{OFFERED, PARAMS};
    if !OFFERED && let Some(row) = lane.as_object_mut() {
        row.retain(|name, on| !PARAMS.contains(&name.as_str()) || *on != json!(false));
    }
    lane
}

/// A lane's input as the channel spells it (`channel`s from 1).
fn lane_input_json(i: &crate::edit::LaneInputRow) -> Value {
    match i {
        crate::edit::LaneInputRow::Audio {
            first,
            stereo,
            return_of,
        } => json!({
            "kind": "audio", "channel": u32::from(*first) + 1, "stereo": stereo,
            "return_of": return_of,
        }),
        crate::edit::LaneInputRow::Midi { port, channel } => json!({
            "kind": "midi", "port": port, "midi_channel": channel.map(|c| u32::from(c) + 1),
        }),
    }
}

fn monitor_name(m: crate::edit::MonitorModeRow) -> &'static str {
    match m {
        crate::edit::MonitorModeRow::Auto => "auto",
        crate::edit::MonitorModeRow::Input => "input",
        crate::edit::MonitorModeRow::Off => "off",
    }
}

fn transport_json(doc: &str, t: &TransportState) -> Value {
    json!({
        "doc": doc, "playing": t.playing, "seq": t.seq, "tick": t.tick,
        "position": t.position_bbu, "seconds": t.seconds, "sample_rate": t.sample_rate,
        "device": t.device, "faults": t.faults, "report": t.report,
        "rate_mismatch": t.rate_mismatch, "counting_in": t.counting_in,
        "click": t.click.map(|c| json!({
            "on": c.on, "level_db": c.level_db,
            "mode": crate::session::click::mode_text(c.mode),
        })),
    })
}

/// A Built-in Synth sound as `destination.set_sound` spells it.
fn builtin_sound_text(s: crate::BuiltinSound) -> &'static str {
    use crate::BuiltinSound as S;
    match s {
        S::Piano => "piano",
        S::Bass => "bass",
        S::Pad => "pad",
        S::Lead => "lead",
        S::Drums => "drums",
    }
}

/// A fade shape as `state.get audio_editor` spells it.
fn fade_shape_text(s: crate::events::FadeShapeRow) -> &'static str {
    use crate::events::FadeShapeRow as S;
    match s {
        S::Linear => "linear",
        S::EqualPower => "equal_power",
        S::Exponential => "exponential",
        S::SCurve => "s_curve",
    }
}

/// `state.get audio_editor` in Ruling 10's shape: `boxes` is an object
/// keyed by box name, and `gain_db` is rounded to thousandths.
fn audio_editor_json(doc: &str, e: &AudioEditorStateRow) -> Value {
    let fade = |f: &crate::events::FadeRow| json!({ "frames": f.length, "shape": fade_shape_text(f.shape) });
    let region = e.region.as_ref().map(|r| {
        json!({
            "event": r.event, "media": r.media, "name": r.name,
            "gain_db": (f64::from(r.gain_db) * 1000.0).round() / 1000.0,
            "fade_in": fade(&r.fade_in), "fade_out": fade(&r.fade_out),
            "source_offset": r.source_offset, "length": r.length,
            "media_frames": r.media_frames, "sample_rate": r.sample_rate,
            "offline": r.offline,
            "crossfade": r.crossfade.then(|| json!({
                "frames": r.fade_in.length, "shape": fade_shape_text(r.fade_in.shape),
                "with": r.crossfade_with,
            })),
        })
    });
    let boxes: serde_json::Map<String, Value> = e
        .boxes
        .iter()
        .map(|b| (b.name.clone(), Value::from(b.text.clone())))
        .collect();
    json!({
        "doc": doc, "shown": e.shown, "message": e.message,
        "frames_per_point": e.frames_per_point, "origin_frame": e.origin_frame,
        "amplitude": e.amplitude, "boxes": boxes, "region": region,
    })
}

/// A slot as `state.get mixer` spells it; `plugin` is its reference
/// text (plan 8d Ruling 5); `status` is `loading`, `live` or
/// `placeholder`, and `reason` a placeholder's reason, as the slot shows
/// it (slice 10a).
fn slot_json(s: &crate::snapshot::SlotRow) -> Value {
    use crate::snapshot::SlotStatus;
    let plugin = crate::mixer_chores::plugin_ref_text(&(&s.plugin).into());
    let (status, reason) = match &s.status {
        SlotStatus::Loading => ("loading", None),
        SlotStatus::Live => ("live", None),
        SlotStatus::Placeholder { reason } => ("placeholder", Some(reason.as_str())),
    };
    // Gap slice Task 19 (H7): the strip feeding its sidechain as
    // `mixer.set_sidechain` takes it back: a strip ID as text, or "none".
    let sidechain = s
        .sidechain
        .map_or_else(|| registry::NULL_TEXT.to_string(), |id| id.to_string());
    json!({
        "slot": s.id, "name": s.plugin.name, "plugin": plugin, "bypass": s.bypass,
        "status": status, "reason": reason, "sidechain": sidechain,
        "has_sidechain_input": s.has_sidechain_input,
    })
}

/// A swatch as `state.get mixer` spells it (the registry's colour names).
fn swatch_text(c: crate::mixer::SwatchRow) -> &'static str {
    use crate::mixer::SwatchRow as W;
    match c {
        W::Red => "red",
        W::Orange => "orange",
        W::Yellow => "yellow",
        W::Green => "green",
        W::Teal => "teal",
        W::Blue => "blue",
        W::Purple => "purple",
        W::Pink => "pink",
    }
}

/// A strip as `state.get mixer` spells it (plan 7b Ruling 11), with its
/// output's name (plan 8d Ruling 5): "Master", the bus's name, or null
/// for master itself. `all` is every strip of the snapshot.
fn strip_json(s: &crate::mixer::StripRow, all: &[crate::mixer::StripRow]) -> Value {
    use crate::mixer::{StripColourRow as K, StripKindRow};
    let output_name = match s.output {
        _ if s.kind == StripKindRow::Master => None,
        None => Some("Master".to_string()),
        Some(id) => Some(
            all.iter()
                .find(|x| x.id == id)
                .map_or_else(|| format!("Strip {id}"), |x| x.name.clone()),
        ),
    };
    json!({
        "output_name": output_name,
        "id": s.id, "name": s.name, "kind_label": s.kind_label,
        "co_producer": s.co_producer,
        "kind_colour": match s.kind_colour {
            K::Channel => "channel",
            K::Instrument => "instrument",
            K::AuxReturn => "aux_return",
            K::Bus => "bus",
            K::Master => "master",
        },
        "colour": s.colour.map(swatch_text),
        "group": s.group,
        "vcas": s.vcas, "vca_offset_db": s.vca_offset_db, "vca_mark": s.vca_mark,
        "gain_db": s.gain_db, "pan": s.pan, "mute": s.mute, "solo": s.solo,
        "output": s.output,
        "automation": crate::automation::mode_text(s.automation),
        "eq": s.eq.as_ref().map(slot_json),
        "inserts": s.inserts.iter().map(slot_json).collect::<Vec<_>>(),
        // Gap slice Task 19 (H8).
        "instrument": s.instrument.as_ref().map(slot_json),
        "free_outputs": s.free_outputs.len(),
        "solo_muted": s.solo_muted,
        "sends": s.sends.iter().map(|x| json!({
            "target": x.target, "level_db": x.level_db,
            "pre_fader": x.pre_fader, "enabled": x.enabled,
        })).collect::<Vec<_>>(),
    })
}

/// Adds `key` to `obj`, a JSON object (plugin-suite Task 7: the fields
/// only built-in rows carry).
fn put(obj: &mut Value, key: &str, value: Value) {
    if let Some(o) = obj.as_object_mut() {
        o.insert(key.into(), value);
    }
}

/// The reply's `result` for `r` (control spec §5.5).
pub fn result_json(r: &ControlResult) -> Value {
    match r {
        ControlResult::Ran {
            command,
            doc,
            window,
            undo_label,
            status,
        } => json!({
            "command": command, "doc": doc, "window": window, "undo": undo_label, "status": status,
        }),
        ControlResult::Interchange {
            command,
            doc,
            window,
            undo_label,
            report,
            written,
        } => json!({
            "command": command, "doc": doc, "window": window, "undo": undo_label,
            "report": report.as_ref().map(report_json), "written": written,
        }),
        ControlResult::Transport { doc, state } => transport_json(doc, state),
        ControlResult::Media { doc, items } => json!({
            "doc": doc,
            "items": items.iter().map(|m| json!({
                "id": m.id, "name": m.name, "path": m.path, "channels": m.channels,
                "frames": m.frames, "rate": m.sample_rate,
                "origin": match m.origin {
                    crate::media::MediaOriginRow::Imported => "imported",
                    crate::media::MediaOriginRow::Recorded => "recorded",
                    crate::media::MediaOriginRow::Bounced => "bounced",
                    crate::media::MediaOriginRow::ExternalEdit => "external_edit",
                    crate::media::MediaOriginRow::Looped => "looped",
                },
                "original_name": m.original_name,
                "offline": m.offline.is_some(),
                "offline_reason": m.offline.map(|r| match r {
                    crate::media::OfflineReasonRow::Missing => "missing",
                    crate::media::OfflineReasonRow::Unreadable => "unreadable",
                    crate::media::OfflineReasonRow::Format => "format",
                    crate::media::OfflineReasonRow::Length => "length",
                    crate::media::OfflineReasonRow::Changed => "changed",
                }),
                "uses": m.uses,
                "used_percent": m.used_percent,
                "peak": m.peak.map(|p| (f64::from(p) * 1000.0).round() / 1000.0),
            })).collect::<Vec<_>>(),
        }),
        ControlResult::Record { doc, state: r } => json!({
            "doc": doc, "recording": r.recording, "seq": r.seq,
            "spec": r.spec.as_ref().map(|s| json!({
                "replace": s.replace,
                "punch": s.punch.as_ref().map(|p| json!({"start": p.start, "end": p.end})),
                "loop": s.looped, "count_in": s.count_in_bars, "pre_roll": s.pre_roll_bars,
                "passes_as_takes": s.passes_as_takes,
            })),
            "pass": r.pass, "kept": r.kept, "discarded": r.discarded,
            "lanes": r.lanes.iter().map(|l| json!({
                "lane": l.lane, "audio": l.audio, "path": l.path, "clipped": l.clipped,
                "peak": (f64::from(l.peak) * 1000.0).round() / 1000.0,
                "return_frames": l.return_frames,
            })).collect::<Vec<_>>(),
            "pass_start_tick": r.pass_start_tick,
            "pass_start_file_frame": r.pass_start_file_frame,
            "range_start_tick": r.range_start_tick,
            "frames": r.frames, "overflows": r.overflows, "gap_frames": r.gap_frames,
            "underruns": r.underruns, "late_starts": r.late_starts,
            "free_bytes": r.free_bytes, "recovered": r.recovered,
            "recovered_files": r.recovered_files.iter().map(|f| json!({
                "path": f.path, "frames": f.frames, "size_known": f.size_known,
                "readable": f.readable,
            })).collect::<Vec<_>>(),
        }),
        ControlResult::Measured {
            doc,
            dest,
            return_latency_ms,
            onsets,
        } => json!({
            "doc": doc, "dest": dest,
            // Thousandths: an f32 printed as f64 would show its rounding.
            "return_latency_ms": (f64::from(*return_latency_ms) * 1000.0).round() / 1000.0,
            "onsets": onsets,
        }),
        ControlResult::Automation { doc, state } => json!({
            "doc": doc, "suspended": state.suspended, "writing": state.writing,
            "modes": state.modes.iter().map(|m| json!({
                "strip": m.strip, "mode": crate::automation::mode_text(m.mode),
            })).collect::<Vec<_>>(),
            "touched": state.touched.iter()
                .map(|t| crate::automation::automation_target_text(*t))
                .collect::<Vec<_>>(),
        }),
        ControlResult::Layout { doc, layout } => json!({
            "doc": doc,
            "main": layout.main,
            "left_strip": layout.left_strip,
            "left_shows": layout.left_shows,
            "views": layout.views.iter().map(|v| json!({
                "main": v.main,
                "panes": v.panes.iter().map(|p| json!({
                    "pane": p.pane, "shown": p.shown, "view": p.view,
                    "size": p.size, "views": p.views,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }),
        ControlResult::Mixer { doc, mixer } => json!({
            "doc": doc,
            "strips": mixer.strips.iter().map(|x| strip_json(x, &mixer.strips)).collect::<Vec<_>>(),
            "groups": mixer.groups.iter().map(|g| json!({
                "id": g.id, "name": g.name, "colour": swatch_text(g.colour),
                "members": g.members, "link_mute": g.link_mute, "link_solo": g.link_solo,
            })).collect::<Vec<_>>(),
            "vcas": mixer.vcas.iter().map(|v| json!({
                "id": v.id, "name": v.name, "colour": swatch_text(v.colour),
                "members": v.members, "gain_db": v.gain_db, "mute": v.mute, "solo": v.solo,
                "automation": crate::automation::mode_text(v.automation),
            })).collect::<Vec<_>>(),
        }),
        ControlResult::AudioEditor { doc, editor } => audio_editor_json(doc, editor),
        ControlResult::Surfaces { doc, state } => json!({
            "doc": doc,
            "surfaces": state.surfaces.iter().map(|u| json!({
                "id": u.id,
                "type": match u.kind {
                    crate::surfaces::SurfaceKindRow::Mcu => "mcu",
                    crate::surfaces::SurfaceKindRow::McuXt => "mcu_xt",
                    crate::surfaces::SurfaceKindRow::Hui => "hui",
                    crate::surfaces::SurfaceKindRow::KontrolMk3 => "kontrol_mk3",
                },
                "input": u.input, "output": u.output, "position": u.position,
                "connected": u.connected, "online": u.online, "ignored": u.ignored,
            })).collect::<Vec<_>>(),
            "feedback": state.feedback.iter().map(|f| json!({
                "surface": f.surface, "messages": f.messages, "meters_sent": f.meters_sent,
            })).collect::<Vec<_>>(),
            "learning": state.learning,
            "problems": state.problems,
        }),
        ControlResult::InputState { doc, info, levels } => {
            let a = crate::audio::audio_settings();
            let ms = if info.sample_rate > 0.0 {
                (f64::from(info.round_trip_frames) * 1000.0 / info.sample_rate * 100.0).round()
                    / 100.0
            } else {
                0.0
            };
            json!({
                "doc": doc, "device": info.device, "channels": info.channels,
                "names": info.names, "input_latency": info.input_latency_frames,
                "output_latency": info.output_latency_frames,
                "software_monitoring": a.software_monitoring,
                "buffer_frames": a.buffer_frames,
                "device_buffer_frames": info.buffer_frames,
                "round_trip_frames": info.round_trip_frames,
                "round_trip_ms": ms,
                "opening": info.opening,
                "levels": levels.iter().map(|l| (f64::from(*l) * 1000.0).round() / 1000.0).collect::<Vec<_>>(),
                "latency_trim": a.latency_trim,
                "midi_fx_dropped": info.midi_fx_dropped,
                "per_note_dropped": info.per_note_dropped,
                "mpe_stolen": info.mpe_stolen,
            })
        }
        ControlResult::Project {
            doc,
            info,
            song_info,
        } => json!({
            "doc": doc,
            "rate": info.format.sample_rate,
            "depth": match info.format.depth {
                crate::format::BitDepthRow::Int16 => "16",
                crate::format::BitDepthRow::Int24 => "24",
                crate::format::BitDepthRow::Float32 => "32f",
            },
            "label": crate::format::format_label(info.format),
            "mismatched": info.mismatched,
            "rate_mismatch": info.rate_mismatch,
            "device_rate": info.device_rate,
            "song_info": song_info_json(song_info),
        }),
        ControlResult::Document {
            doc,
            path,
            snapshot: s,
            selected_seq,
            lanes,
            markers,
            loop_range,
            destinations,
            alert,
            read,
        } => json!({
            "doc": doc, "title": s.title, "path": path, "dirty": s.dirty, "version": s.version,
            "undo": s.undo_label, "redo": s.redo_label, "selected_seq": selected_seq,
            "sequences": s.sequences.iter().map(|q| json!({
                "id": q.id, "name": q.name, "top_level": q.top_level, "uses": q.use_count,
                "length": q.length_ticks, "lanes": q.lane_count,
                "tempo": maps_of(read, q.id).map(|m| m.tempo.iter().enumerate().map(|(i, p)| json!({
                    // `index` is what transport.set_tempo takes: 0 is the
                    // point at the start of the song.
                    "index": i, "tick": p.tick, "bpm": p.bpm,
                    "shape": crate::regions_read::segment_word(crate::events::shape_of(p.shape)),
                })).collect::<Vec<_>>()).unwrap_or_default(),
                "meter": maps_of(read, q.id).map(|m| m.meter.iter().enumerate().map(|(i, e)| json!({
                    "index": i, "tick": e.tick, "meter": format!("{}/{}", e.num, e.den),
                })).collect::<Vec<_>>()).unwrap_or_default(),
                "comment": q.comment,
                "key_slot": q.keyboard_slot.as_ref().map(|k| json!({
                    "key": k.key,
                    "modifiers": core_control::bindings::slot_modifiers_text(k.modifiers),
                })),
            })).collect::<Vec<_>>(),
            "lanes": lanes.iter().map(|l| told_flags(json!({
                "id": l.id, "name": l.name, "destination": l.destination,
                "co_producer": l.co_producer,
                "events": l.midi_event_count, "midi_regions": l.midi_region_count,
                "regions": l.region_count,
                "references": l.reference_count, "mute": l.mute, "solo": l.solo, "arm": l.arm,
                "hidden": l.hidden, "locked": l.locked,
                "takes": l.take_count, "active_take": l.active_take,
                "audio_out": l.audio_out,
                "play_quantize": play_of(read, *selected_seq, l.id).map_or("off", |p| p.play_quantize.as_str()),
                "play_shift": play_of(read, *selected_seq, l.id).map_or(0, |p| p.play_shift),
                "take_list": l.takes.iter().map(|t| json!({
                    "id": t.id, "name": t.name, "active": t.id == l.active_take_id,
                })).collect::<Vec<_>>(),
                "input": l.input.as_ref().map(lane_input_json),
                "monitor": monitor_name(l.monitor),
                "input_fx": crate::input_fx::input_fx_json(&l.input_fx),
                "fx_acts_on": match l.fx_acts_on {
                    crate::edit::FxActsOnRow::Input => "input",
                    crate::edit::FxActsOnRow::Playback => "playback",
                },
                "mpe": crate::mpe::mpe_json(l.mpe),
                "kind": match l.kind {
                    crate::tracks::TrackKindRow::Audio => "audio",
                    crate::tracks::TrackKindRow::Instrument => "instrument",
                    crate::tracks::TrackKindRow::Midi => "midi",
                },
            }))).collect::<Vec<_>>(),
            // `index` is what marker.rename and marker.remove take.
            "markers": markers.iter().enumerate().map(|(i, m)| json!({
                "index": i + 1, "tick": m.tick, "name": m.name,
            })).collect::<Vec<_>>(),
            "loop_range": loop_range.map(|r| json!({"start": r.start, "end": r.end})),
            "destinations": destinations.iter().map(|d| json!({
                "id": d.id, "name": d.name, "external": d.external,
                // Thousandths: an f32 printed as f64 would show its rounding.
                "return_latency_ms": (f64::from(d.return_latency_ms) * 1000.0).round() / 1000.0,
                "midi_volume": d.midi_mix.volume, "midi_pan": d.midi_mix.pan,
                "midi_mute": d.midi_mix.mute,
                "sound": d.builtin_sound.map(builtin_sound_text),
                "mpe": crate::mpe::mpe_json(d.mpe),
            })).collect::<Vec<_>>(),
            "warnings": s.warnings,
            "edit_notes": s.edit_notes,
            "alert": alert.as_ref().map(alert_json),
        }),
        ControlResult::Regions { doc, seq, rows } => json!({
            "doc": doc, "seq": seq,
            "regions": rows.iter().map(region_json).collect::<Vec<_>>(),
        }),
        ControlResult::Editor { doc, editor: e } => json!({
            "doc": doc,
            "detail": e.detail.as_ref().map(detail_json),
            "windows": e.windows.iter().map(|w| json!({
                "id": w.id, "detail": detail_json(&w.detail),
            })).collect::<Vec<_>>(),
            "tool": e.tool,
            "snap": { "enabled": e.snap_enabled, "division": e.snap_division },
            "exact_mode": e.exact_mode, "gesture": e.gesture, "status": e.status,
            "step": e.step.as_ref().map(|s| json!({
                "seq": s.seq, "lane": s.lane, "tick": s.tick, "value": s.value,
                "dotted": s.dotted, "triplet": s.triplet, "steps": s.steps,
            })),
            "transport": {
                "locators": e.marks.locators, "punch_in": e.marks.punch_in,
                "punch_out": e.marks.punch_out, "punch": e.marks.punch, "overdub": e.marks.overdub,
            },
        }),
        ControlResult::Selection { doc, selection: s } => json!({
            "doc": doc,
            "time_range": s.time_range.map(|t| json!({ "start": t.start, "end": t.end })),
            "lanes": s.lanes.iter().map(|l| json!({ "seq": l.seq, "lane": l.lane })).collect::<Vec<_>>(),
            "events": s.events,
        }),
        ControlResult::Windows {
            windows,
            alerts,
            theme,
        } => json!({
            "windows": windows.iter().map(|w| json!({
                "number": w.number, "title": w.title, "kind": window_kind(w.kind), "doc": w.doc,
                "key": w.key, "main": w.main, "visible": w.visible,
                "frame": frame(w.x, w.y, w.width, w.height),
            })).collect::<Vec<_>>(),
            "alerts": alerts.iter().map(alert_json).collect::<Vec<_>>(),
            "theme": theme,
        }),
        ControlResult::Tree {
            window,
            nodes,
            truncated,
        } => json!({ "window": window, "truncated": truncated, "nodes": tree_json(nodes) }),
        ControlResult::Input {
            window,
            events,
            x,
            y,
        } => {
            json!({ "window": window, "events": events, "x": x, "y": y })
        }
        ControlResult::Screenshot {
            window,
            path,
            width,
            height,
        } => json!({ "window": window, "path": path, "width": width, "height": height }),
        ControlResult::Opened { doc, window } => json!({ "doc": doc, "window": window }),
        ControlResult::Quitting => json!({ "quitting": true }),
        ControlResult::Waited {
            condition,
            elapsed_ms,
        } => json!({ "condition": condition, "elapsed_ms": elapsed_ms }),
        ControlResult::CoProducerRequest {
            doc,
            request,
            undo_label,
        } => json!({
            "doc": doc,
            "request": request.as_ref().map(|r| json!({
                "name": r.name, "label": r.label,
                "group_open": r.group_open, "continued": r.continued,
            })),
            "undo_label": undo_label,
        }),
        ControlResult::CoProducerPreview { doc, preview } => json!({
            "doc": doc,
            "token": preview.token,
            "needs_yes": preview.needs_yes,
            "items": preview.items.iter().map(|i| json!({
                "thing": i.thing, "change": i.change, "composers_work": i.composers_work,
            })).collect::<Vec<_>>(),
        }),
        ControlResult::CoProducerApplied {
            doc,
            results,
            undo_label,
        } => json!({ "doc": doc, "results": results, "undo_label": undo_label }),
        ControlResult::CoProducerNotes { doc, notes } => json!({
            "doc": doc, "text": notes.text, "truncated": notes.truncated, "path": notes.path,
        }),
        ControlResult::CoProducerFolder { doc, path } => json!({ "doc": doc, "path": path }),
        ControlResult::CoProducerPlugins { plugins, truncated } => json!({
            "plugins": plugins.iter().map(|p| {
                let mut row = json!({
                    "plugin": p.plugin, "name": p.name, "maker": p.maker, "format": p.format,
                    "kind": match p.kind {
                        crate::catalog::PluginKindTag::Instrument => "instrument",
                        crate::catalog::PluginKindTag::Effect => "effect",
                    },
                    "version": p.version, "status": p.status, "blocklisted": p.blocklisted, "usable": p.usable,
                });
                // Plugin-suite Task 7: a built-in effect's category.
                if !p.category.is_empty() {
                    put(&mut row, "category", json!(p.category));
                }
                row
            }).collect::<Vec<_>>(),
            "truncated": truncated,
        }),
        ControlResult::CoProducerParams { doc, row } => {
            let mut j = json!({
                "doc": doc, "slot": row.slot, "plugin": row.plugin, "running": row.running,
                "params": row.params.iter().map(|p| {
                    let mut one = json!({
                        "id": p.id, "name": p.name, "module": p.module, "min": p.min, "max": p.max,
                        "default": p.default, "value": p.value, "stepped": p.stepped,
                        "automatable": p.automatable,
                    });
                    // Plugin-suite Task 7: a built-in's value text, value
                    // names and the values it only reports.
                    let unit = p.unit != crate::snapshot::ParamUnitTag::None;
                    if unit || !p.choices.is_empty() {
                        put(&mut one, "text", json!(p.text));
                    }
                    if !p.choices.is_empty() {
                        put(&mut one, "choices", json!(p.choices));
                    }
                    if p.read_only {
                        put(&mut one, "read_only", json!(true));
                    }
                    one
                }).collect::<Vec<_>>(),
            });
            if !row.presets.is_empty() {
                put(&mut j, "presets", json!(row.presets));
            }
            if !row.your_presets.is_empty() {
                put(&mut j, "your_presets", json!(row.your_presets));
            }
            j
        }
        ControlResult::CoProducerMidiNotes { doc, row } => {
            let mut out = json!({
                "doc": doc, "seq": row.seq, "lane": row.lane, "name": row.name,
                "notes": row.notes.iter()
                    .map(|n| json!([n.start, n.pitch, n.length, n.velocity, n.channel, n.mute]))
                    .collect::<Vec<_>>(),
                "per_note": row.notes.iter().enumerate()
                    .flat_map(|(i, n)| n.per_note.iter().map(move |p| json!({
                        "note": i, "offset": p.offset, "kind": p.kind, "number": p.number,
                        "value": p.value,
                    })))
                    .collect::<Vec<_>>(),
                "controllers": row.controllers.iter().map(|c| json!({
                    "tick": c.tick, "kind": c.kind, "number": c.number, "value": c.value,
                    "channel": c.channel,
                })).collect::<Vec<_>>(),
                "truncated": row.truncated,
            });
            // Only where there are some, as `commands.list` has loopers.
            if let Some(o) = out.as_object_mut().filter(|_| !row.patterns.is_empty()) {
                let patterns = row.patterns.iter().map(|p| {
                    json!({
                        "region": p.region, "name": p.name, "tick": p.tick,
                        "length": p.length, "hits": p.hits,
                    })
                });
                o.insert("patterns".into(), patterns.collect());
            }
            out
        }
        ControlResult::CoProducerAutomation { doc, row } => json!({
            "doc": doc, "target": row.target, "target_name": row.target_name,
            "unit": row.unit, "min": row.min, "max": row.max,
            "start_bar": row.start_bar, "end_bar": row.end_bar,
            "points": row.points.iter().map(|p| json!([p.tick, p.value])).collect::<Vec<_>>(),
            "shapes": row.points.iter().map(|p| json!(p.shape)).collect::<Vec<_>>(),
            "truncated": row.truncated,
        }),
        ControlResult::CoProducerStarter { doc, window, row } => json!({
            "doc": doc, "window": window, "title": row.title, "undo_label": row.undo_label,
            "tracks": row.tracks.iter()
                .map(|t| json!({ "name": t.name, "plays": t.plays }))
                .collect::<Vec<_>>(),
            "buses": row.buses.iter()
                .map(|b| json!({ "name": b.name, "effects": b.effects }))
                .collect::<Vec<_>>(),
            "lines": row.lines,
        }),
        ControlResult::CoProducerExported {
            doc,
            folder,
            written,
            summary,
        } => json!({ "doc": doc, "folder": folder, "written": written, "summary": summary }),
        ControlResult::CoProducerApprovalAnswered {
            app,
            kind,
            label,
            path,
            items,
        } => json!({
            "app": app, "kind": kind, "label": label, "path": path,
            "items": items.iter().map(|i| json!({
                "thing": i.thing, "change": i.change, "composers_work": i.composers_work,
            })).collect::<Vec<_>>(),
        }),
        ControlResult::CoProducerMetrics { on, row } => json!({
            "on": on, "since": row.since, "days": row.days, "all": metrics_totals_json(&row.all),
            "songs": row.songs.iter().map(|s| {
                let mut v = metrics_totals_json(&s.totals);
                if let Value::Object(m) = &mut v {
                    m.insert("name".into(), json!(s.name));
                    m.insert("this_song".into(), json!(s.this_song));
                    m.insert("untitled".into(), json!(s.untitled));
                }
                v
            }).collect::<Vec<_>>(),
            "more_songs": row.more_songs,
        }),
    }
}

/// Time records' totals as `{seconds: {...}, undo_bursts, repeats:
/// [[label, n]], hunts, hunt_ends: [[label, n]]}` (plan 8f Ruling 6).
fn metrics_totals_json(t: &crate::metrics::MetricsTotalsRow) -> Value {
    let pairs = |l: &[crate::metrics::MetricsCountRow]| {
        l.iter()
            .map(|c| json!([c.label, c.count]))
            .collect::<Vec<_>>()
    };
    let s = &t.seconds;
    json!({
        "seconds": {
            "composing": s.composing, "recording": s.recording, "editing": s.editing,
            "mixing": s.mixing, "other": s.other,
        },
        "undo_bursts": t.undo_bursts, "repeats": pairs(&t.repeats), "hunts": t.hunts,
        "hunt_ends": pairs(&t.hunt_ends),
    })
}

/// A report as `{summary, items: [{kind, what, count, details}]}`.
fn report_json(r: &crate::interchange::ReportRow) -> Value {
    use crate::interchange::ReportKindRow;
    json!({
        "summary": r.summary,
        "items": r.items.iter().map(|i| json!({
            "kind": match i.kind {
                ReportKindRow::Changed => "changed",
                ReportKindRow::LeftOut => "left_out",
                ReportKindRow::Note => "note",
                ReportKindRow::Conflict => "conflict",
            },
            "what": i.what, "count": i.count, "details": i.details,
        })).collect::<Vec<_>>(),
    })
}

fn window_kind(k: WindowKindRow) -> &'static str {
    match k {
        WindowKindRow::Document => "document",
        WindowKindRow::Mixer => "mixer",
        WindowKindRow::Editor => "editor",
        WindowKindRow::Plugin => "plugin",
        WindowKindRow::ModifyPanel => "modify_panel",
        WindowKindRow::PluginManager => "plugin_manager",
        WindowKindRow::Settings => "settings",
        WindowKindRow::Other => "other",
        WindowKindRow::MediaPool => "media_pool",
    }
}

/// The control socket the app listens on (`--control` / `VIZDAW_CONTROL`),
/// or the Co-Producer socket.
#[derive(uniffi::Object)]
pub struct ControlServer {
    server: Mutex<Server>,
    path: String,
}

impl ControlServer {
    fn with(path: String, config: Config) -> Result<Arc<ControlServer>, VizError> {
        let server =
            Server::start(std::path::Path::new(&path), config).map_err(|e| VizError::Io {
                message: e.to_string(),
            })?;
        Ok(Arc::new(ControlServer {
            server: Mutex::new(server),
            path,
        }))
    }
}

#[uniffi::export]
impl ControlServer {
    /// Listens on `path` (control spec §8); a call the app does not answer
    /// within `app_timeout_ms` is answered `timeout`.
    #[uniffi::constructor]
    pub fn start(path: String, app_timeout_ms: u64) -> Result<Arc<ControlServer>, VizError> {
        ffi_guard(|| {
            ControlServer::with(
                path,
                Config {
                    app_timeout: Duration::from_millis(app_timeout_ms.max(1)),
                    ..Config::default()
                },
            )
        })
    }

    /// The Co-Producer socket at `path` (plan 8a Rulings 10, 11): only
    /// what `core_control::co_producer::admit` allows reaches the app, and
    /// an idle connection stays open 15 minutes (a composer's yes may take
    /// a while). A call the app does not answer within `app_timeout_ms` is
    /// answered `timeout`.
    #[uniffi::constructor]
    pub fn start_co_producer(
        path: String,
        app_timeout_ms: u64,
    ) -> Result<Arc<ControlServer>, VizError> {
        ffi_guard(|| {
            ControlServer::with(
                path,
                Config {
                    role: Role::CoProducer,
                    app_timeout: Duration::from_millis(app_timeout_ms.max(1)),
                    idle_timeout: Duration::from_secs(900),
                    // Plan 8b Ruling 11: who connected, read at accept.
                    #[cfg(target_os = "macos")]
                    peer: Some(platform_macos::peer::audit_token),
                    ..Config::default()
                },
            )
        })
    }

    /// The socket's path.
    pub fn path(&self) -> String {
        self.path.clone()
    }

    /// The oldest call for the app, if any.
    pub fn next_call(&self) -> Result<Option<ControlCall>, VizError> {
        ffi_guard(|| {
            let server = lock(&self.server);
            while let Some(call) = server.next_call() {
                let token = call.token;
                let peer = call.audit_token.map(|t| PeerRow {
                    conn: call.conn,
                    audit_token: t.to_vec(),
                });
                if matches!(call.command, Command::ManualSearch { .. }) {
                    server.reply(
                        token,
                        Err(ControlError::new(
                            ErrorCode::Unavailable,
                            "manual.search is answered by the VizDAW app, not this host.",
                        )),
                    );
                    continue;
                }
                if let Some(request) = request_of(call.command, || server.screenshot_path()) {
                    return Ok(Some(ControlCall {
                        token,
                        request,
                        peer,
                    }));
                }
            }
            Ok(None)
        })
    }

    /// Answers `token` with `result`; false when nobody waits any more.
    pub fn reply(&self, token: u64, result: ControlResult) -> Result<bool, VizError> {
        ffi_guard(|| Ok(lock(&self.server).reply(token, Ok(result_json(&result)))))
    }

    /// Answers `token` with `failure`.
    pub fn fail(&self, token: u64, failure: ControlFailure) -> Result<bool, VizError> {
        ffi_guard(|| {
            let mut e = ControlError::new(code_of(failure.code), failure.message);
            e.dialog = failure.dialog;
            Ok(lock(&self.server).reply(token, Err(e)))
        })
    }

    /// Answers wait `token` with `timeout`, the condition and the last facts.
    pub fn wait_timed_out(
        &self,
        token: u64,
        condition: WaitConditionRow,
        facts: WaitFactsRow,
        timeout_ms: u64,
    ) -> Result<bool, VizError> {
        ffi_guard(|| {
            let c = condition_of(condition);
            let details = wait::timeout_details(&c, timeout_ms, &facts_of(facts));
            let e = ControlError::new(
                ErrorCode::Timeout,
                format!("{} did not happen within {timeout_ms} ms", c.describe()),
            )
            .with_details(details);
            Ok(lock(&self.server).reply(token, Err(e)))
        })
    }

    /// Gives `token` `timeout_ms` from now to be answered instead of the
    /// app timeout (a job that runs long); false when nobody waits.
    pub fn extend_timeout(&self, token: u64, timeout_ms: u64) -> Result<bool, VizError> {
        ffi_guard(|| Ok(lock(&self.server).extend(token, Duration::from_millis(timeout_ms))))
    }

    /// Whether a client still waits for `token`.
    pub fn is_waiting(&self, token: u64) -> bool {
        lock(&self.server).is_waiting(token)
    }

    /// Stops listening (pending calls get `shutting_down`). Idempotent.
    pub fn stop(&self) -> Result<(), VizError> {
        ffi_guard(|| {
            lock(&self.server).stop();
            Ok(())
        })
    }
}

/// Whether `condition` holds for `facts`.
#[uniffi::export]
pub fn control_wait_met(condition: WaitConditionRow, facts: WaitFactsRow) -> bool {
    wait::met(&condition_of(condition), &facts_of(facts))
}

/// The check an element ID carries: of its role and its label (its title
/// when it has no label).
#[uniffi::export]
pub fn control_element_check(role: String, label: Option<String>, title: Option<String>) -> u32 {
    el::check(&role, id_label(label.as_deref(), title.as_deref()))
}

/// Every registered menu command ID (the app checks it handles each).
#[uniffi::export]
pub fn control_command_ids() -> Vec<String> {
    registry::COMMANDS
        .iter()
        .map(|c| c.id.to_string())
        .collect()
}

/// Whether registry command `id` only reads or plays (Co-Producer class
/// `read`, plan 8a Ruling 5): the app runs those without entering the
/// request. False for an unknown ID.
#[uniffi::export]
pub fn control_command_reads(id: String) -> bool {
    ffi_guard(|| Ok(registry::find(&id).is_some_and(|c| c.class == registry::Class::Read)))
        .unwrap_or(false)
}

/// Whether a plugin call is on this (the main) thread's stack: a control
/// call now must answer `busy` (control spec §7).
#[uniffi::export]
pub fn control_host_busy() -> bool {
    crate::plugins::is_busy()
}
