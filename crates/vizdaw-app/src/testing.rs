//! A scripted `DocSession` (Swift: `FakeSession`): scripted errors, a busy
//! flag and a call log. Behind the `test-support` feature so the GPUI
//! crate's tests drive the same fake as this crate's.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Mutex;

use crate::DocSession;
use crate::looper::LooperLive;
use crate::session::CoreCalls;
use crate::session::IdleNews;
use core_control::registry::ArgValue;
use core_dsp::looper::{LoopId, Press};
use std::sync::Arc;
use vizdaw_ffi::SequenceTemplate;
use vizdaw_ffi::VizError;
use vizdaw_ffi::automation::{
    AutomationModeRow, AutomationStateRow, GestureHolderRow, GesturePhaseRow, PreviewPointRow,
    StripModeRow,
};
use vizdaw_ffi::blocks::{BlockKind, BlockRow, BlockRule};
use vizdaw_ffi::co_producer::{CoProducerApproval, CoProducerRequestRow, PlannedRow, PreviewRow};
use vizdaw_ffi::control::{ControlArg, ControlValue, ExportWhatRow};
use vizdaw_ffi::drum::{DrumEdit, DrumHitRow, DrumLaneRow, DrumRowRow};
use vizdaw_ffi::edit::{
    EditCommand, LaneEdit, LaneInputRow, LaneRef, MonitorModeRow, ReferenceEdit, SequenceEdit,
    ViewFilterRow,
};
use vizdaw_ffi::events::AutomationTargetRow;
use vizdaw_ffi::events::{
    EventKindRow, EventRow, LaneEvents, MarkerRow, MeterEntryRow, SequenceInfo, TempoPointRow,
};
use vizdaw_ffi::live::InputChannelsRow;
use vizdaw_ffi::looper::{LoopOutputRow, LooperRow, ToTrackReport};
use vizdaw_ffi::mixer::{
    BusRow, DestRow, GroupRow, LiveLoudnessRow, MidiMixRow, MixerLevels, MixerSnapshot,
    OutputPathRow, StripColourRow, StripKindRow, StripRow, SwatchRow, VcaRow,
};
use vizdaw_ffi::modify::{ModifyRow, ModifyTemplateRow, SettingsEdit};
use vizdaw_ffi::pattern::{PatternHitRow, PatternReadRow, PatternRow};
use vizdaw_ffi::record::{RecordLaneRow, RecordSpecRow, RecordStateRow, RecoveredFileRow};
use vizdaw_ffi::rescue::RescuedRecordingsRow;
use vizdaw_ffi::revs::LaneRev;
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::session::CopiesSizeRow;
use vizdaw_ffi::session::click::ClickModeRow;
use vizdaw_ffi::snapshot::ParamRow;
use vizdaw_ffi::snapshot::{
    DocSnapshot, LaneRow, PluginFormatTag, PluginRefRow, SeqRow, SlotRow, SlotStatus, TakeRow,
    TransportState,
};
use vizdaw_ffi::step::{StepInputRow, StepKindRow, StepRecordRow, StepResultRow, StepStateRow};
use vizdaw_ffi::surfaces::{
    CommandMapRow, LearnMapRow, LearnModeRow, LearnSourceRow, LearnStateRow, SurfaceEventRow,
    SurfaceKindRow, SurfacePortsRow, SurfaceRow, SurfaceStateRow,
};
use vizdaw_ffi::track_plays::TrackPlaysRow;
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_ffi::{
    AafExportRequestRow, AafImportRequestRow, AafInfoRow, BitDepthRow, BounceCheckRow,
    BounceRequestRow, BounceResultRow, BounceSettingsRow, ClipExportRequestRow, ClipNamesRow,
    DawprojectExportRequestRow, DawprojectImportRequestRow, DawprojectInfoRow,
    DawprojectMergeRequestRow, ExternalEditRow, ExternalEditStateRow, ForDawCheckRow,
    ForDawRequestRow, ImportTargetRow, JobKindRow, JobRow, JobStateRow, MediaOriginRow, MediaRow,
    MergePreviewRow, MidiFileInfoRow, MidiImportRequestRow, OpenOptions, ProjectFormatRow,
    ProjectInfoRow, RecoveryInfo, ReportRow, SmfExportRequestRow, SnapshotRow, SongInfoRow,
    StemsImportRequestRow, StemsInfoRow,
};
use vizdaw_ffi::{
    AudioSettingsRow, ClickRow, InputInfoRow, NoteInRow, OverviewRows, OverviewStateRow,
};
use vizdaw_ffi::{BuiltinSound, EditorResize, EditorSize};
use vizdaw_ffi::{CatalogRowFfi, PluginKey, PluginKindTag, PluginStatusRow, ScanProgress};
use vizdaw_ffi::{InPlaceCheckRow, InPlaceReportRow, InPlaceRequestRow};

struct State {
    snap: DocSnapshot,
    next_snapshot: Option<DocSnapshot>,
    transport: TransportState,
    saved_path: Option<String>,
    play_error: Option<VizError>,
    transport_error: Option<VizError>,
    step_error: Option<VizError>,
    save_error: Option<VizError>,
    loops_error: Option<VizError>,
    calls: Vec<String>,
    /// Between `co_producer_enter` and `co_producer_leave`.
    co_acting: bool,
    /// Whether `snapshot()` is listed in `calls`.
    log_snapshots: bool,
    lanes: HashMap<u64, Vec<LaneRow>>,
    /// What `regions(seq, _)` answers (gap slice Task 18).
    region_rows: HashMap<u64, Vec<vizdaw_ffi::regions_read::RegionReadRow>>,
    edits: Vec<EditCommand>,
    /// Every `new_sequence_from_template` that went through.
    templates: Vec<(String, SequenceTemplate)>,
    edit_error: Option<VizError>,
    unsaved: Option<Result<bool, VizError>>,
    idle_snapshot: Option<DocSnapshot>,
    selection: SelectionRow,
    span: Option<TickRange>,
    marker_ticks: Vec<i64>,
    infos: HashMap<u64, SequenceInfo>,
    /// Each loop range edit's sequence and the range it replaced, for
    /// Undo (the fake keeps no other undo).
    loop_undo: Vec<(u64, Option<TickRange>)>,
    blocks: HashMap<(u64, u64), Vec<BlockRow>>,
    events: HashMap<(u64, u64), Vec<EventRow>>,
    plays_from: Vec<(u64, i64, Option<i64>)>,
    step_bars: Vec<bool>,
    key_steps: Vec<bool>,
    winds: Vec<f64>,
    wind_attempts: usize,
    hold_ends: usize,
    jump_error: Option<VizError>,
    loop_error: Option<VizError>,
    looped: bool,
    info_reads: usize,
    block_rules: Vec<BlockRule>,
    locate_error: Option<VizError>,
    selection_error: Option<VizError>,
    keep_selection: Option<KeepSelection>,
    layout: Option<String>,
    /// The label of the edit `begin_edit` opened, while open.
    open_edit: Option<String>,
    gesture_applied: bool,
    gesture_edits: Vec<EditCommand>,
    edit_alls: Vec<(String, Vec<EditCommand>)>,
    /// Errors a call answers with every time, by call name.
    call_errors: HashMap<String, VizError>,
    /// Errors a call answers with once each, first, by call name.
    next_errors: HashMap<String, VecDeque<VizError>>,
    dests: Vec<DestRow>,
    dest_reads: usize,
    /// Each `track_synth` the fake took: seq, lane, first, stereo,
    /// arm_midi, mute_after.
    track_synth_calls: Vec<(u64, u64, u16, bool, bool, bool)>,
    /// What `output_paths` answers with.
    output_paths: Vec<OutputPathRow>,
    lanes_reads: usize,
    plays_reads: usize,
    /// The destinations a track's content plays besides its own.
    plays: HashMap<u64, Vec<u64>>,
    /// Lane revisions stay (as the core's do for a mixer edit).
    hold_revs: bool,
    event_reads: usize,
    pattern_reads: usize,
    auditions: Vec<(String, u8, u64, u16)>,
    /// What `audition` answers when it is not refused: false is "this
    /// session does not hold the engine".
    audition_sent: bool,
    mixer: MixerSnapshot,
    mixer_reads: usize,
    levels: MixerLevels,
    loudness: LiveLoudnessRow,
    loudness_resets: usize,
    levels_reads: usize,
    /// Every gesture phase taken: target, phase, `alone`.
    gestures: Vec<(AutomationTargetRow, GesturePhaseRow, bool)>,
    /// The last value of each open touch, applied at its release.
    touch_values: HashMap<AutomationTargetRow, Option<f64>>,
    automation: AutomationStateRow,
    heard: HashMap<AutomationTargetRow, f64>,
    heard_calls: Vec<Vec<AutomationTargetRow>>,
    mode_calls: Vec<(Vec<u64>, AutomationModeRow)>,
    surface_selections: Vec<Vec<u64>>,
    surface_mixers: Vec<Option<u64>>,
    /// Every `idle`.
    idle_calls: usize,
    run_mixers: Vec<(String, Vec<ControlArg>)>,
    /// The holder of each gesture phase taken, in order.
    holders: Vec<GestureHolderRow>,
    /// What `release_channel_touches` answers.
    channel_touches: u32,
    /// What the next `idle()` says of the slots (once).
    idle_slots_changed: bool,
    /// What every `idle()` says is still loading.
    plugins_loading: u32,
    /// What `automation_preview` answers, whatever the target.
    preview_rows: Vec<PreviewPointRow>,
    idle_media_changed: bool,
    idle_problems: Vec<String>,
    /// The scripted region waveforms and their reads.
    waves: Waves,
    /// The Audio Editor's reads, Normalize and the zero crossings.
    audio: AudioScript,
    /// The slots safe mode holds off.
    held: Vec<u64>,
    /// Every `load_plugins(slots)`.
    loaded: Vec<Vec<u64>>,
    /// Every `add_insert(strip, index, plugin)`.
    add_inserts: Vec<(u64, Option<u32>, PluginRefRow)>,
    /// Every `add_plugin_instrument(name, plugin)`.
    plugin_instruments: Vec<(String, PluginRefRow)>,
    /// Every `set_destination_plugin(dest, plugin)`.
    destination_plugins: Vec<(u64, PluginRefRow)>,
    /// Every `preview_midi_mix(dest, volume, pan)`.
    midi_previews: Vec<(u64, Option<u8>, Option<u8>)>,
    /// Every `set_midi_mix(dest, mix)`.
    midi_mixes: Vec<(u64, MidiMixRow)>,
    /// Files and jobs (slice 7a).
    files: Files,
    /// Recording, step entry, the click and the input (slice 8a).
    rec: Rec,
    /// Plug-in windows and the Built-in Synth's sounds (host H2).
    windows: Windows,
    /// The destination calls of slice 10i.
    destinations: DestLog,
    /// Control surfaces and MIDI learn (slice 9d).
    surfaces: Surfaces,
    /// Select and Modify templates and Modify Again (slice 10b).
    modify: Modify,
    /// The Drum Grid's drum tracks (slice 10d).
    drums: Drums,
    /// The external sample editor's copies and imports (slice 10g).
    external: External,
    /// Co-Producer's scripts (slice 10l).
    co: CoScript,
}

/// What the fake's Co-Producer calls answer (slice 10l Task 3).
#[derive(Default)]
struct CoScript {
    /// The open request (`begin` opens it, `end` closes it).
    request: Option<CoProducerRequestRow>,
    /// What `preview` and `pending` answer (`None`: a preview needing no yes).
    pending: Option<Result<PreviewRow, VizError>>,
    /// What `idle` answers.
    idle: Option<String>,
    /// Every `run_creative(id, args)`, refused or not.
    creatives: Vec<(String, Vec<ControlArg>)>,
    /// What `co_producer_export_plan` answers (`None`: a bounce into the
    /// dated folder).
    export_plan: Option<vizdaw_ffi::chores::ExportPlanRow>,
}

/// The fake's external sample editor (slice 10g Task 3; Swift
/// `T/FakeSession.swift:1255-1291`).
#[derive(Default)]
struct External {
    /// The copy `open_external` writes per region (else
    /// [`EXTERNAL_COPY`]).
    copies: HashMap<u64, String>,
    /// What `external_edit` answers per region: the copy `open_external`
    /// made, else `NoEdit`.
    states: HashMap<u64, ExternalEditStateRow>,
    /// Every `apply_external_edit(event, path)` that started a job.
    applied: Vec<(u64, String)>,
    /// What `apply_external_edit` refuses with, while set.
    apply_error: Option<VizError>,
    /// The External Edit jobs' rows, by ID (running until set).
    jobs: HashMap<u64, JobRow>,
}

/// The copy `open_external` writes when none is scripted (Swift
/// `T/FakeSession.swift:1277`).
pub const EXTERNAL_COPY: &str = "/tmp/p.vizdaw/Media/Edits/Kick edit 1.wav";

/// The fake's Drum Grid side (slice 10d): the drum tracks per sequence
/// and their reads.
#[derive(Default)]
struct Drums {
    lanes: HashMap<u64, Vec<DrumLaneRow>>,
    reads: usize,
}

/// The fake's Select and Modify side (slice 10b): the templates by name,
/// what Modify Again repeats, and the filtered edits.
#[derive(Default)]
struct Modify {
    templates: std::collections::BTreeMap<String, ModifyTemplateRow>,
    last: Option<ModifyRow>,
    /// Every `edit_filtered` that went through, with its filter.
    filtered: Vec<(EditCommand, Option<ViewFilterRow>)>,
    /// What `modify_templates` and `last_modify` fail with, while set.
    read_error: Option<VizError>,
    template_reads: usize,
    last_reads: usize,
}

/// The fake's surface side (slice 9d): scripted events, state and learn
/// maps, and every call.
#[derive(Default)]
struct Surfaces {
    /// Every `focus_surfaces`, refused or not.
    focus_calls: usize,
    /// Every `set_surface_count_in(on)`, refused or not (Swift's
    /// `surfaceCountIns`).
    count_ins: Vec<bool>,
    /// Every `inject_surface(surface, bytes)` taken.
    injections: Vec<(u32, Vec<u8>)>,
    /// What `surface_state` answers.
    state: SurfaceStateRow,
    /// What the next `take_surface_events` drains.
    events: Vec<SurfaceEventRow>,
    /// Events the next `idle` services into `events`, as the core's
    /// `service_surfaces` makes them only in `idle`.
    on_idle: Vec<SurfaceEventRow>,
    /// The project's learn maps.
    maps: Vec<LearnMapRow>,
    learn_targets: Vec<AutomationTargetRow>,
    unlearn_targets: Vec<AutomationTargetRow>,
    learn_modes: Vec<(LearnSourceRow, LearnModeRow)>,
    learn_pickups: Vec<(LearnSourceRow, bool)>,
    removed_learns: Vec<LearnSourceRow>,
}

/// The fake's plug-in window side (host H2): parameters, editors, saved
/// windows, the plug-in tick's news and the Built-in Synth's sounds.
#[derive(Default)]
struct Windows {
    /// Each slot's parameters (none: an empty list, not running).
    params: HashMap<u64, Vec<ParamRow>>,
    /// What `plugin_presets` answers for each slot.
    presets: HashMap<u64, vizdaw_ffi::PluginPresetsRow>,
    /// The loopers.
    loopers: HashMap<u64, (LooperRow, LooperLive)>,
    /// When each `looper_to_track` was asked for.
    to_track_times: Vec<u64>,
    /// What a done `LoopToTrack` job answers.
    to_track_report: Option<ToTrackReport>,
    /// What `bounce_in_place_check` answers.
    in_place_check: InPlaceCheckRow,
    /// What a done `BounceInPlace` job answers.
    in_place_report: Option<InPlaceReportRow>,
    /// Every `looper_press`, in order.
    looper_presses: Vec<(u64, Press, u64)>,
    /// The slots with an editor, and the size it opens at.
    editors: HashMap<u64, EditorSize>,
    /// Every `open_editor(slot, parent, scale)` that opened.
    opened: Vec<(u64, u64, f64)>,
    /// Every `close_editor(slot)` that closed.
    closed: Vec<u64>,
    /// Every `resize_editor(slot, width, height)` that answered.
    resized: Vec<(u64, u32, u32)>,
    /// What a resizable editor takes (`None`: what it was asked).
    resize_answer: Option<(u32, u32)>,
    /// The windows saved as open.
    open: std::collections::BTreeSet<u64>,
    /// What the next `idle()` says changed (once).
    idle_params_changed: Vec<u64>,
    idle_editor_resize: Vec<EditorResize>,
    /// Every `set_builtin_sound(dest, sound)` the session took.
    sounds: Vec<(u64, BuiltinSound)>,
}

/// A scripted tempo map: the seconds at a tick.
type SecondsMap = Arc<dyn Fn(i64) -> f64 + Send + Sync>;

/// The fake's recording side: a pass while `pass` is some, its fates,
/// the owed save, the click and the input.
#[derive(Default)]
struct Rec {
    /// The pass recording now.
    pass: Option<RecordStateRow>,
    /// The completed passes' fates: none undecided, some(true) kept.
    fates: Vec<Option<bool>>,
    save_after_pass: bool,
    save_as_refusal: Option<String>,
    /// The metronome (none: the core's default).
    click: Option<ClickRow>,
    /// Every `run_click(id, args)`.
    clicks_run: Vec<(String, Vec<ControlArg>)>,
    input: Option<InputInfoRow>,
    /// The peaks the next `input_levels` answers.
    levels: Vec<f32>,
    waveform: Option<OverviewRows>,
    /// Every `recording_waveform(lane, from, to, columns)` answered.
    waveform_asks: Vec<(u64, u64, u64, u32)>,
    /// The tempo map `seconds_at` follows (none: the transport's ticks
    /// per second throughout).
    seconds_map: Option<SecondsMap>,
    /// What the next `step_entry` calls answer, in turn.
    steps: VecDeque<StepResultRow>,
    step_inputs: Vec<(u64, u64, StepInputRow)>,
    chores: Vec<(String, Vec<ControlArg>)>,
    /// Every `run_translated(id, args)` the session took, in order.
    translated: Vec<(String, Vec<ControlArg>)>,
    injected: Vec<(String, Vec<u8>)>,
    /// What `inject_midi` answers: false is "nothing took them".
    inject_taken: bool,
    /// The free space `record_state` reports (none: no reading).
    free_bytes: Option<u64>,
}

/// One region's scripted waveform: its state, channels and every
/// column's lowest and highest sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScriptedWave {
    pub state: OverviewStateRow,
    pub channels: u16,
    pub min: f32,
    pub max: f32,
}

/// The fake's region waveforms: what each event answers, the reads made
/// (event, from, to, columns, thread) and the holds on the next reads.
#[derive(Default)]
struct Waves {
    rows: HashMap<u64, ScriptedWave>,
    asks: Vec<(u64, i64, i64, u32)>,
    threads: Vec<std::thread::ThreadId>,
    holds: VecDeque<Arc<ReadHold>>,
    idle_overviews_changed: bool,
}

/// The Audio Editor's seams (slice 10f): the overviews and envelopes
/// each item answers and the reads made, Normalize's calls and its error,
/// and the zero crossings.
#[derive(Default)]
struct AudioScript {
    overviews: HashMap<u64, ScriptedWave>,
    overview_asks: Vec<(u64, u64, u64, u32)>,
    envelopes: HashMap<u64, f32>,
    envelope_asks: Vec<(u64, u64, u64, u32)>,
    normalizations: Vec<(Vec<u64>, f32)>,
    normalize_error: Option<VizError>,
    crossing: Option<fn(u64, u64, u64) -> u64>,
    crossing_calls: Vec<(u64, u64, u64)>,
    /// The thread each `overview` and `region_envelope` read ran on.
    threads: Vec<std::thread::ThreadId>,
    envelope_holds: VecDeque<Arc<ReadHold>>,
    /// The thread each `normalize_regions` ran on, and the holds queued
    /// for it (slice 10g Task 2).
    normalize_threads: Vec<std::thread::ThreadId>,
    normalize_holds: VecDeque<Arc<ReadHold>>,
}

/// How a scripted job ends.
// A test script: the size of the done variant does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum JobEnd {
    /// Applied: what it wrote, reported, created, previewed and bounced.
    Done {
        written: Vec<String>,
        report: Option<ReportRow>,
        created: Vec<u64>,
        merge: Option<MergePreviewRow>,
        bounce: Option<BounceResultRow>,
        /// Files that failed while the rest went on.
        problems: Vec<String>,
    },
    /// Nothing changed: why, and the files that failed.
    Failed {
        message: String,
        problems: Vec<String>,
    },
    Cancelled,
}

/// A job's script: its progress at each `job(id)` while running, then
/// its end (the poll after the last step answers the end).
#[derive(Debug, Clone, PartialEq)]
pub struct JobScript {
    pub steps: Vec<f32>,
    /// What it says while it runs.
    pub says: Option<String>,
    pub end: JobEnd,
}

impl JobScript {
    /// Done at the first poll, having done nothing visible.
    pub fn done() -> Self {
        JobScript {
            steps: vec![],
            says: None,
            end: JobEnd::Done {
                written: vec![],
                report: None,
                created: vec![],
                merge: None,
                bounce: None,
                problems: vec![],
            },
        }
    }

    pub fn failed(message: &str) -> Self {
        JobScript {
            steps: vec![],
            says: None,
            end: JobEnd::Failed {
                message: message.into(),
                problems: vec![],
            },
        }
    }

    pub fn cancelled() -> Self {
        JobScript {
            steps: vec![],
            says: None,
            end: JobEnd::Cancelled,
        }
    }

    /// Running at these progresses first, one per poll.
    pub fn steps(mut self, steps: &[f32]) -> Self {
        self.steps = steps.to_vec();
        self
    }

    /// Its message while it runs.
    pub fn says(mut self, message: &str) -> Self {
        self.says = Some(message.into());
        self
    }

    fn done_mut(&mut self) -> Option<&mut JobEnd> {
        matches!(self.end, JobEnd::Done { .. }).then_some(&mut self.end)
    }

    /// A done job's written paths.
    pub fn written(mut self, paths: &[&str]) -> Self {
        if let Some(JobEnd::Done { written, .. }) = self.done_mut() {
            *written = paths.iter().map(|p| p.to_string()).collect();
        }
        self
    }

    /// A done job's report.
    pub fn report(mut self, r: ReportRow) -> Self {
        if let Some(JobEnd::Done { report, .. }) = self.done_mut() {
            *report = Some(r);
        }
        self
    }

    /// A done job's created media.
    pub fn created(mut self, ids: &[u64]) -> Self {
        if let Some(JobEnd::Done { created, .. }) = self.done_mut() {
            *created = ids.to_vec();
        }
        self
    }

    /// A done merge job's preview.
    pub fn merge(mut self, m: MergePreviewRow) -> Self {
        if let Some(JobEnd::Done { merge, .. }) = self.done_mut() {
            *merge = Some(m);
        }
        self
    }

    /// What a done bounce job's `bounce_result` answers.
    pub fn bounce(mut self, b: BounceResultRow) -> Self {
        if let Some(JobEnd::Done { bounce, .. }) = self.done_mut() {
            *bounce = Some(b);
        }
        self
    }

    /// The problems of a failed job (or of a done one: files that failed
    /// while the rest went on are on its row too).
    pub fn problems(mut self, list: &[&str]) -> Self {
        let list: Vec<String> = list.iter().map(|p| p.to_string()).collect();
        match &mut self.end {
            JobEnd::Failed { problems, .. } | JobEnd::Done { problems, .. } => *problems = list,
            JobEnd::Cancelled => {}
        }
        self
    }
}

/// What started a job, as given.
#[derive(Debug, Clone, PartialEq)]
pub enum JobRequest {
    /// To Track; the log has its looper and loop.
    LoopToTrack,
    BounceInPlace(InPlaceRequestRow),
    Import {
        paths: Vec<String>,
        target: Option<ImportTargetRow>,
    },
    Convert,
    Format(ProjectFormatRow),
    Relink {
        media: u64,
        path: String,
    },
    Search(String),
    Bounce(BounceRequestRow),
    ImportMidi(MidiImportRequestRow),
    ExportMidi(SmfExportRequestRow),
    ExportMidiClip(ClipExportRequestRow),
    ForDaw(ForDawRequestRow),
    ExportDawproject(DawprojectExportRequestRow),
    ImportDawproject(DawprojectImportRequestRow),
    MergeDawproject(DawprojectMergeRequestRow),
    ExportAaf(AafExportRequestRow),
    ImportAaf(AafImportRequestRow),
    ImportStems(StemsImportRequestRow),
}

/// A job the fake started.
#[derive(Debug, Clone, PartialEq)]
pub struct StartedJob {
    pub id: u64,
    pub kind: JobKindRow,
    pub request: JobRequest,
}

struct FakeJob {
    kind: JobKindRow,
    script: JobScript,
    /// Polls answered so far.
    polls: usize,
    cancelled: bool,
    /// `confirm_merge` or `cancel_merge` answered it.
    merge_closed: bool,
}

#[derive(Default)]
struct Files {
    scripts: VecDeque<JobScript>,
    jobs: Vec<(u64, FakeJob)>,
    started: Vec<StartedJob>,
    next_job: u64,
    cancelled: Vec<u64>,
    /// Reads by call name.
    reads: HashMap<String, usize>,
    /// Holds on the next `input_info` reads (queued).
    input_holds: VecDeque<Arc<ReadHold>>,
    media: Vec<MediaRow>,
    /// The regions using each media item (slice 10j).
    media_users: HashMap<u64, Vec<vizdaw_ffi::MediaUseRow>>,
    /// What `rename_media`, `remove_media` and `compact_media` refuse with.
    pool_error: Option<VizError>,
    /// The Co-Producer copies `co_producer_copies` lists.
    copies_list: Vec<vizdaw_ffi::session::CopyRow>,
    /// The problem lines `remove_co_producer_copies` answers.
    remove_problems: Vec<String>,
    /// What `notes_path` answers (`None`: [`DEFAULT_NOTES_PATH`]).
    notes_path: Option<Result<String, VizError>>,
    recheck: bool,
    project_info: Option<ProjectInfoRow>,
    bounce_check: Option<BounceCheckRow>,
    /// Every `bounce_check(req)`, in order.
    bounce_checks: Vec<BounceRequestRow>,
    /// The dry-run reports by call name.
    reports: HashMap<String, ReportRow>,
    for_daw_check: Option<ForDawCheckRow>,
    /// Every `export_for_daw_check(req)` and `export_dawproject_check(req)`, in order.
    for_daw_checks: Vec<ForDawRequestRow>,
    dawproject_checks: Vec<DawprojectExportRequestRow>,
    /// Every `export_aaf_check(req)`, in order.
    aaf_checks: Vec<AafExportRequestRow>,
    midi_info: HashMap<String, MidiFileInfoRow>,
    clip_names: Option<ClipNamesRow>,
    /// Every MIDI export dry run and clip names question, in order.
    smf_checks: Vec<SmfExportRequestRow>,
    clip_checks: Vec<ClipExportRequestRow>,
    clip_name_requests: Vec<ClipExportRequestRow>,
    snapshots: Vec<SnapshotRow>,
    merge_report: Option<ReportRow>,
    interchange_report: Option<ReportRow>,
    song_info: SongInfoRow,
    recovered: Vec<RecoveredFileRow>,
    copies: Option<CopiesSizeRow>,
    project_id: Option<String>,
    /// The exports whose snapshot the project keeps.
    snapshot_ids: Vec<String>,
}

/// What the session keeps of a selection it is given (after dropping
/// unknown lanes), as the core drops events that do not exist.
pub type KeepSelection = Box<dyn Fn(SelectionRow) -> SelectionRow + Send + Sync>;

/// One bar of 4/4, in ticks.
const BAR: i64 = 61_440;

pub struct FakeSession(Mutex<State>);

fn stopped() -> TransportState {
    TransportState {
        playing: false,
        seq: None,
        tick: 0,
        position_bbu: "1.1.0".into(),
        seconds: 0.0,
        sample_rate: 0.0,
        device: String::new(),
        faults: vec![],
        report: vec![],
        host_time_ns: 0,
        ticks_per_second: 30_720.0,
        rate_mismatch: false,
        counting_in: false,
        click: None,
    }
}

/// What the destination calls took, and what Measure finds (slice 10i).
struct DestLog {
    latencies: Vec<(u64, f32)>,
    added: Vec<(String, String, u8)>,
    edited: Vec<(u64, String, String, u8)>,
    measures: Vec<u64>,
    measured_ms: f32,
    onsets: u32,
}

impl Default for DestLog {
    fn default() -> Self {
        DestLog {
            latencies: vec![],
            added: vec![],
            edited: vec![],
            measures: vec![],
            measured_ms: 25.0,
            onsets: 5,
        }
    }
}

impl FakeSession {
    pub fn new(sequences: Vec<SeqRow>) -> Self {
        FakeSession(Mutex::new(State {
            snap: DocSnapshot {
                version: 0,
                step: 0,
                title: "Untitled".into(),
                dirty: false,
                undo_label: None,
                redo_label: None,
                sequences,
                warnings: vec![],
                lane_revs: vec![],
                edit_notes: vec![],
                hidden_tracks: false,
            },
            next_snapshot: None,
            transport: stopped(),
            saved_path: None,
            play_error: None,
            transport_error: None,
            step_error: None,
            save_error: None,
            loops_error: None,
            calls: vec![],
            co_acting: false,
            lanes: HashMap::new(),
            region_rows: HashMap::new(),
            edits: vec![],
            templates: vec![],
            edit_error: None,
            unsaved: None,
            idle_snapshot: None,
            selection: SelectionRow {
                time_range: None,
                lanes: vec![],
                events: vec![],
            },
            span: None,
            marker_ticks: vec![],
            infos: HashMap::new(),
            loop_undo: vec![],
            blocks: HashMap::new(),
            events: HashMap::new(),
            plays_from: vec![],
            step_bars: vec![],
            key_steps: vec![],
            winds: vec![],
            wind_attempts: 0,
            hold_ends: 0,
            log_snapshots: false,
            jump_error: None,
            loop_error: None,
            looped: false,
            info_reads: 0,
            block_rules: Vec::new(),
            locate_error: None,
            selection_error: None,
            keep_selection: None,
            layout: None,
            open_edit: None,
            gesture_applied: false,
            gesture_edits: vec![],
            edit_alls: vec![],
            call_errors: HashMap::new(),
            next_errors: HashMap::new(),
            dests: vec![],
            dest_reads: 0,
            track_synth_calls: vec![],
            output_paths: vec![],
            lanes_reads: 0,
            plays_reads: 0,
            plays: HashMap::new(),
            hold_revs: false,
            event_reads: 0,
            pattern_reads: 0,
            auditions: vec![],
            audition_sent: true,
            mixer: MixerSnapshot {
                version: 0,
                strips: vec![],
                buses: vec![],
                groups: vec![],
                vcas: vec![],
            },
            mixer_reads: 0,
            levels: MixerLevels::empty(),
            loudness: LiveLoudnessRow::default(),
            loudness_resets: 0,
            levels_reads: 0,
            gestures: vec![],
            touch_values: HashMap::new(),
            automation: AutomationStateRow {
                modes: vec![],
                touched: vec![],
                touched_values: vec![],
                suspended: false,
                writing: false,
            },
            heard: HashMap::new(),
            heard_calls: vec![],
            mode_calls: vec![],
            surface_selections: vec![],
            surface_mixers: vec![],
            idle_calls: 0,
            run_mixers: vec![],
            holders: vec![],
            channel_touches: 0,
            idle_slots_changed: false,
            plugins_loading: 0,
            preview_rows: vec![],
            idle_media_changed: false,
            idle_problems: vec![],
            waves: Waves::default(),
            audio: AudioScript::default(),
            held: vec![],
            loaded: vec![],
            add_inserts: vec![],
            plugin_instruments: vec![],
            destination_plugins: vec![],
            midi_previews: vec![],
            midi_mixes: vec![],
            files: Files {
                next_job: 1,
                ..Files::default()
            },
            rec: Rec::default(),
            windows: Windows::default(),
            destinations: DestLog::default(),
            surfaces: Surfaces::default(),
            modify: Modify::default(),
            drums: Drums::default(),
            external: External::default(),
            co: CoScript::default(),
        }))
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn snap(&self) -> DocSnapshot {
        let mut s = self.st();
        Self::sync_revs(&mut s);
        s.snap.clone()
    }

    /// The document changed by itself, as when a job lands.
    pub fn changed(&self) {
        self.st().snap.version += 1;
    }

    /// Makes the next command return `s`.
    pub fn bump(&self, s: DocSnapshot) {
        self.st().next_snapshot = Some(s);
    }

    /// Gives the current snapshot an undo step (`None`: nothing to undo).
    pub fn set_undo_label(&self, label: Option<&str>) {
        self.st().snap.undo_label = label.map(str::to_owned);
    }

    /// Marks the current snapshot edited (or clean).
    pub fn set_dirty(&self, dirty: bool) {
        self.st().snap.dirty = dirty;
    }

    pub fn set_step_error(&self, e: Option<VizError>) {
        self.st().step_error = e;
    }

    pub fn set_path(&self, p: Option<&str>) {
        self.st().saved_path = p.map(String::from);
    }

    pub fn set_save_error(&self, e: Option<VizError>) {
        self.st().save_error = e;
    }

    /// What `save_loops` fails with.
    pub fn set_loops_error(&self, e: Option<VizError>) {
        self.st().loops_error = e;
    }

    pub fn set_play_error(&self, e: Option<VizError>) {
        self.st().play_error = e;
    }

    pub fn set_transport_error(&self, e: Option<VizError>) {
        self.st().transport_error = e;
    }

    pub fn set_playing(&self, playing: bool) {
        self.st().transport.playing = playing;
    }

    /// Edits the scripted transport (what the next `transport()` reads).
    pub fn set_transport(&self, f: impl FnOnce(&mut TransportState)) {
        f(&mut self.st().transport);
    }

    /// Scripts the lanes `lanes(seq)` returns.
    pub fn set_lanes(&self, seq: u64, rows: Vec<LaneRow>) {
        let mut s = self.st();
        s.lanes.insert(seq, rows);
        Self::sync_hidden(&mut s);
    }

    /// Track `lane`'s content also plays `dests`, besides its own.
    pub fn set_plays(&self, lane: u64, dests: &[u64]) {
        self.st().plays.insert(lane, dests.to_vec());
    }

    /// `track_plays` calls.
    pub fn plays_reads(&self) -> usize {
        self.st().plays_reads
    }

    /// Whether edits leave the lane revisions as they are, as the core's
    /// do when no track changed.
    pub fn hold_revs(&self, on: bool) {
        self.st().hold_revs = on;
    }

    fn sync_hidden(s: &mut State) {
        s.snap.hidden_tracks = s.lanes.values().flatten().any(|l| l.hidden);
    }

    /// Scripts the regions `regions(seq, _)` returns.
    pub fn set_regions(&self, seq: u64, rows: Vec<vizdaw_ffi::regions_read::RegionReadRow>) {
        self.st().region_rows.insert(seq, rows);
    }

    /// Marks track `lane` of `seq` as Co-Producer's (or not), as the
    /// core's `co_producer` flag reads.
    pub fn set_co_producer(&self, seq: u64, lane: u64, on: bool) {
        if let Some(l) = Self::lane_mut(&mut self.st(), seq, lane) {
            l.co_producer = on;
        }
    }

    /// Marks strip `strip` as Co-Producer's (or not).
    pub fn set_strip_co_producer(&self, strip: u64, on: bool) {
        if let Some(s) = self.st().mixer.strips.iter_mut().find(|s| s.id == strip) {
            s.co_producer = on;
        }
    }

    /// Marks VCA `vca` as Co-Producer's (or not).
    pub fn set_vca_co_producer(&self, vca: u64, on: bool) {
        if let Some(v) = self.st().mixer.vcas.iter_mut().find(|v| v.id == vca) {
            v.co_producer = on;
        }
    }

    /// Sequence `seq`'s lanes as the session holds them now.
    pub fn lanes_of(&self, seq: u64) -> Vec<LaneRow> {
        self.st().lanes.get(&seq).cloned().unwrap_or_default()
    }

    /// What `has_unsaved_changes` answers; `None` follows the snapshot.
    pub fn set_unsaved(&self, v: Option<Result<bool, VizError>>) {
        self.st().unsaved = v;
    }

    /// The snapshot the next `idle()` returns (once).
    pub fn set_idle(&self, s: Option<DocSnapshot>) {
        self.st().idle_snapshot = s;
    }

    /// What `automation_preview` answers from now on.
    pub fn set_preview_rows(&self, rows: Vec<PreviewPointRow>) {
        self.st().preview_rows = rows;
    }

    /// Makes the next `idle()` say the slots changed (once).
    pub fn set_idle_slots_changed(&self) {
        self.st().idle_slots_changed = true;
    }

    /// How many plug-ins every `idle` from now on says are loading.
    pub fn set_plugins_loading(&self, n: u32) {
        self.st().plugins_loading = n;
    }

    /// The next `idle` says the media rows changed.
    pub fn set_idle_media_changed(&self) {
        self.st().idle_media_changed = true;
    }

    /// The problem lines the next `idle` brings (once).
    pub fn set_idle_problems(&self, lines: Vec<String>) {
        self.st().idle_problems = lines;
    }

    /// The next `idle` says the overviews changed (once).
    pub fn set_idle_overviews_changed(&self) {
        self.st().waves.idle_overviews_changed = true;
    }

    /// What `region_waveform(event, …)` answers from now on: every column
    /// `min`…`max` (default: `Pending`, mono silence).
    pub fn set_region_waveform(&self, event: u64, wave: ScriptedWave) {
        self.st().waves.rows.insert(event, wave);
    }

    /// Every `region_waveform` read: (event, from tick, to tick, columns).
    pub fn region_waveform_asks(&self) -> Vec<(u64, i64, i64, u32)> {
        self.st().waves.asks.clone()
    }

    /// The thread each `region_waveform` read ran on, in order.
    pub fn region_waveform_threads(&self) -> Vec<std::thread::ThreadId> {
        self.st().waves.threads.clone()
    }

    /// Holds the next `region_waveform` read (queued): it takes its
    /// answer, then waits for the release.
    pub fn hold_region_waveform(&self) -> Arc<ReadHold> {
        let h = Arc::new(ReadHold::default());
        self.st().waves.holds.push_back(h.clone());
        h
    }

    /// What `overview(media, …)` answers from now on: every column
    /// `min`…`max` (default: `Pending`, mono silence).
    pub fn set_overview(&self, media: u64, wave: ScriptedWave) {
        self.st().audio.overviews.insert(media, wave);
    }

    /// Every `overview` read: (media, from frame, to frame, columns).
    pub fn overview_asks(&self) -> Vec<(u64, u64, u64, u32)> {
        self.st().audio.overview_asks.clone()
    }

    /// What `region_envelope(event, …)` answers from now on: every column
    /// `value` (default 1.0).
    pub fn set_envelope(&self, event: u64, value: f32) {
        self.st().audio.envelopes.insert(event, value);
    }

    /// Every `region_envelope` read: (event, from frame, to frame, columns).
    pub fn envelope_asks(&self) -> Vec<(u64, u64, u64, u32)> {
        self.st().audio.envelope_asks.clone()
    }

    /// The thread each `overview` and `region_envelope` read ran on, in
    /// order.
    pub fn audio_read_threads(&self) -> Vec<std::thread::ThreadId> {
        self.st().audio.threads.clone()
    }

    /// Holds the next `region_envelope` read (queued): it takes its
    /// answer, then waits for the release.
    pub fn hold_region_envelope(&self) -> Arc<ReadHold> {
        let h = Arc::new(ReadHold::default());
        self.st().audio.envelope_holds.push_back(h.clone());
        h
    }

    /// Every `normalize_regions(events, peak_db)` that went through (Swift
    /// `normalizations`; a refused one is not listed).
    pub fn normalizations(&self) -> Vec<(Vec<u64>, f32)> {
        self.st().audio.normalizations.clone()
    }

    /// The thread each `normalize_regions` ran on, in order.
    pub fn normalize_threads(&self) -> Vec<std::thread::ThreadId> {
        self.st().audio.normalize_threads.clone()
    }

    /// Holds the next `normalize_regions` (queued): it takes its answer,
    /// then waits for the release.
    pub fn hold_normalize(&self) -> Arc<ReadHold> {
        let h = Arc::new(ReadHold::default());
        self.st().audio.normalize_holds.push_back(h.clone());
        h
    }

    /// Whether `snapshot()` is listed in [`FakeSession::calls`] from now on
    /// (off by default: every document reads one when it opens).
    pub fn log_snapshots(&self, on: bool) {
        self.st().log_snapshots = on;
    }

    /// The error `normalize_regions` answers with (`None`: it applies).
    pub fn set_normalize_error(&self, e: Option<VizError>) {
        self.st().audio.normalize_error = e;
    }

    /// Where `zero_crossing(media, frame, radius)` snaps (`None`: the
    /// frame itself).
    pub fn set_crossing(&self, f: Option<fn(u64, u64, u64) -> u64>) {
        self.st().audio.crossing = f;
    }

    /// Every `zero_crossing` call: (media, frame, radius).
    pub fn crossing_calls(&self) -> Vec<(u64, u64, u64)> {
        self.st().audio.crossing_calls.clone()
    }

    /// The error every `seconds_at` answers with (`None`: normally again).
    pub fn set_seconds_at_error(&self, e: Option<VizError>) {
        self.set_call_error("seconds_at", e);
    }

    /// Makes the session hold exactly `s` as its selection.
    pub fn force_selection(&self, s: SelectionRow) {
        self.st().selection = s;
    }

    pub fn set_edit_error(&self, e: Option<VizError>) {
        self.st().edit_error = e;
    }

    /// The selection's span `selection_span` answers.
    pub fn set_span(&self, span: Option<TickRange>) {
        self.st().span = span;
    }

    /// Where the markers are (any order).
    pub fn set_marker_ticks(&self, ticks: Vec<i64>) {
        self.st().marker_ticks = ticks;
    }

    /// Gives sequence `seq` a playing length (before the model reads it).
    pub fn set_length(&self, seq: u64, ticks: i64) {
        let mut s = self.st();
        if let Some(q) = s.snap.sequences.iter_mut().find(|q| q.id == seq) {
            q.length_ticks = ticks;
        }
    }

    /// Removes sequence `seq` from the document (the next snapshot lacks
    /// it).
    pub fn remove_sequence(&self, seq: u64) {
        self.st().snap.sequences.retain(|q| q.id != seq);
    }

    /// Scripts what `sequence_info(seq)` answers.
    pub fn set_info(&self, seq: u64, info: SequenceInfo) {
        self.st().infos.insert(seq, info);
    }

    /// Scripts what `blocks(seq, lane, _)` answers.
    pub fn set_blocks(&self, seq: u64, lane: u64, rows: Vec<BlockRow>) {
        self.st().blocks.insert((seq, lane), rows);
    }

    /// Scripts what `lane_events(seq, lane)` answers.
    pub fn set_events(&self, seq: u64, lane: u64, rows: Vec<EventRow>) {
        self.st().events.insert((seq, lane), rows);
    }

    /// The error every bar step, key step and wind answers with.
    pub fn set_jump_error(&self, e: Option<VizError>) {
        self.st().jump_error = e;
    }

    pub fn set_locate_error(&self, e: Option<VizError>) {
        self.st().locate_error = e;
    }

    pub fn set_loop_error(&self, e: Option<VizError>) {
        self.st().loop_error = e;
    }

    /// Whether `set_loop` last turned looping on.
    pub fn looped(&self) -> bool {
        self.st().looped
    }

    /// Every rule `blocks` was asked with, in order.
    pub fn block_rules(&self) -> Vec<BlockRule> {
        self.st().block_rules.clone()
    }

    /// How often `sequence_info` was read (reads stay out of the call log).
    pub fn info_reads(&self) -> usize {
        self.st().info_reads
    }

    /// Every `play_from(seq, from, to)`, in order.
    pub fn plays_from(&self) -> Vec<(u64, i64, Option<i64>)> {
        self.st().plays_from.clone()
    }

    /// The direction of every `transport_step_bar`.
    pub fn step_bars(&self) -> Vec<bool> {
        self.st().step_bars.clone()
    }

    /// The direction of every `transport_key_step`.
    pub fn key_steps(&self) -> Vec<bool> {
        self.st().key_steps.clone()
    }

    /// The quarters of every wind that went through.
    pub fn winds(&self) -> Vec<f64> {
        self.st().winds.clone()
    }

    /// Winds tried, refused ones included.
    pub fn wind_attempts(&self) -> usize {
        self.st().wind_attempts
    }

    /// `transport_hold_end` calls.
    pub fn hold_ends(&self) -> usize {
        self.st().hold_ends
    }

    /// Every `edit` command received, in order.
    pub fn edits(&self) -> Vec<EditCommand> {
        self.st().edits.clone()
    }

    /// Every `new_sequence_from_template` that went through: name and
    /// template.
    pub fn templates(&self) -> Vec<(String, SequenceTemplate)> {
        self.st().templates.clone()
    }

    /// Every `edit_filtered` that went through, with its filter (each is
    /// in [`FakeSession::edits`] too).
    pub fn filtered_edits(&self) -> Vec<(EditCommand, Option<ViewFilterRow>)> {
        self.st().modify.filtered.clone()
    }

    /// Scripts the saved templates (kept by name).
    pub fn set_templates(&self, rows: Vec<ModifyTemplateRow>) {
        self.st().modify.templates = rows.into_iter().map(|t| (t.name.clone(), t)).collect();
    }

    /// Scripts what Modify Again repeats.
    pub fn set_last_modify(&self, m: Option<ModifyRow>) {
        self.st().modify.last = m;
    }

    /// What `modify_templates` and `last_modify` fail with (`None`: they
    /// answer).
    pub fn set_fail_template_reads(&self, e: Option<VizError>) {
        self.st().modify.read_error = e;
    }

    /// How often `modify_templates` was read.
    pub fn template_reads(&self) -> usize {
        self.st().modify.template_reads
    }

    /// How often `last_modify` was read.
    pub fn last_modify_reads(&self) -> usize {
        self.st().modify.last_reads
    }

    /// Every call, in order, as `name` or `name(arg)`.
    pub fn calls(&self) -> Vec<String> {
        self.st().calls.clone()
    }

    /// Forgets the calls so far.
    pub fn clear_calls(&self) {
        self.st().calls.clear();
    }

    pub fn count(&self, name: &str) -> usize {
        self.calls().iter().filter(|c| c.as_str() == name).count()
    }

    fn lane_mut(s: &mut State, seq: u64, lane: u64) -> Option<&mut LaneRow> {
        s.lanes.get_mut(&seq)?.iter_mut().find(|l| l.id == lane)
    }

    /// What `sequence_info(seq)` answers: the scripted info, else 4/4
    /// with the sequence's name and length and no markers.
    fn info_of(s: &State, seq: u64) -> Result<SequenceInfo, VizError> {
        if let Some(i) = s.infos.get(&seq) {
            return Ok(i.clone());
        }
        let row = s.snap.sequences.iter().find(|q| q.id == seq).cloned();
        let Some(row) = row else {
            return Err(VizError::Model {
                message: format!("There is no sequence {seq}."),
            });
        };
        Ok(SequenceInfo {
            id: seq,
            name: row.name,
            comment: String::new(),
            keyboard_slot: None,
            start_offset: 0,
            length_ticks: row.length_ticks,
            tempo: vec![],
            meter: vec![MeterEntryRow {
                tick: 0,
                num: 4,
                den: 4,
                sharps: 0,
                minor: false,
            }],
            markers: vec![],
            loop_range: None,
            generated: false,
        })
    }

    /// `marker.add`'s marker joins the sequence's info, as the core's
    /// does (in tick order).
    fn add_marker(s: &mut State, args: &[ControlArg]) {
        let int = |n: &str| {
            args.iter()
                .find(|a| a.name == n)
                .and_then(|a| match a.value {
                    ControlValue::Int { value } => Some(value),
                    _ => None,
                })
        };
        let name = args
            .iter()
            .find(|a| a.name == "name")
            .and_then(|a| match &a.value {
                ControlValue::Text { value } => Some(value.clone()),
                _ => None,
            });
        let (Some(seq), Some(tick), Some(name)) = (int("seq"), int("tick"), name) else {
            return;
        };
        let Ok(seq) = u64::try_from(seq) else {
            return;
        };
        let Ok(mut info) = Self::info_of(s, seq) else {
            return;
        };
        let at = info.markers.partition_point(|m| m.tick <= tick);
        info.markers.insert(at, MarkerRow { tick, name });
        s.infos.insert(seq, info);
    }

    /// Insert Tempo Change or Insert Meter Change, as the core makes it
    /// (slice s88 Task 10b): a tempo point at `tick` (at `bpm`, else the
    /// tempo there), or a meter entry on the barline at or after `tick`
    /// (at `meter`, else the meter there). The fake refuses nothing.
    fn insert_map_change(s: &mut State, id: &str, args: &[ControlArg]) {
        let int = |n: &str| {
            args.iter()
                .find(|a| a.name == n)
                .and_then(|a| match a.value {
                    ControlValue::Int { value } => Some(value),
                    _ => None,
                })
        };
        let text = |n: &str| {
            args.iter()
                .find(|a| a.name == n)
                .and_then(|a| match &a.value {
                    ControlValue::Text { value } => Some(value.clone()),
                    _ => None,
                })
        };
        let (Some(seq), Some(tick)) = (int("seq"), int("tick")) else {
            return;
        };
        let Ok(seq) = u64::try_from(seq) else {
            return;
        };
        let Ok(mut info) = Self::info_of(s, seq) else {
            return;
        };
        if id == "transport.insert_tempo" {
            let in_force = info
                .tempo
                .iter()
                .rev()
                .find(|p| p.tick <= tick)
                .map_or(120., |p| p.bpm);
            let bpm = text("bpm").and_then(|t| t.parse().ok()).unwrap_or(in_force);
            info.tempo.retain(|p| p.tick != tick);
            let at = info.tempo.partition_point(|p| p.tick < tick);
            info.tempo.insert(
                at,
                TempoPointRow {
                    tick,
                    bpm,
                    shape: match text("shape").as_deref() {
                        Some("straight") => vizdaw_ffi::events::SegmentShapeRow::Straight,
                        Some("ease_in") => {
                            vizdaw_ffi::events::SegmentShapeRow::EaseIn { bend: 500 }
                        }
                        Some("ease_out") => {
                            vizdaw_ffi::events::SegmentShapeRow::EaseOut { bend: 500 }
                        }
                        Some("s_curve") => {
                            vizdaw_ffi::events::SegmentShapeRow::SCurve { bend: 500 }
                        }
                        _ => vizdaw_ffi::events::SegmentShapeRow::Hold,
                    },
                },
            );
        } else {
            let bar = crate::arrangement::bar_at(tick, &info.meter);
            let at = if tick == bar.start {
                tick
            } else {
                bar.start + bar.length
            };
            let mut entry = MeterEntryRow {
                tick: at,
                ..bar.meter
            };
            if let Some((num, den)) = text("meter").as_deref().and_then(|t| t.split_once('/')) {
                entry.num = num.parse().unwrap_or(entry.num);
                entry.den = den.parse().unwrap_or(entry.den);
            }
            info.meter.retain(|e| e.tick != at);
            let i = info.meter.partition_point(|e| e.tick < at);
            info.meter.insert(i, entry);
        }
        s.infos.insert(seq, info);
    }

    fn command_result(s: &mut State) -> DocSnapshot {
        match s.next_snapshot.take() {
            Some(n) => s.snap = n,
            None => s.snap.version += 1,
        }
        Self::sync_revs(s);
        s.snap.clone()
    }

    /// Like the core: the snapshot lists a revision for every lane.
    fn sync_revs(s: &mut State) {
        Self::sync_hidden(s);
        if s.hold_revs {
            return;
        }
        let mut seqs: Vec<&u64> = s.lanes.keys().collect();
        seqs.sort();
        let rev = s.snap.version;
        s.snap.lane_revs = seqs
            .into_iter()
            .flat_map(|seq| {
                s.lanes[seq].iter().map(move |l| LaneRev {
                    seq: *seq,
                    lane: l.id,
                    rev,
                })
            })
            .collect();
    }

    /// The scripted error of `call`, if any (a one-shot one first).
    fn scripted(s: &mut State, call: &str) -> Result<(), VizError> {
        if let Some(e) = s.next_errors.get_mut(call).and_then(VecDeque::pop_front) {
            return Err(e);
        }
        match s.call_errors.get(call) {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    /// Makes `call` (`begin_edit`, `edit_gesture`, `end_edit`,
    /// `abort_edit`, `edit_all`, `seconds_at`, `ticks_at`, `ui_layout`,
    /// `set_ui_layout`, `destinations`, `lanes`, `lane_events`, `audition`,
    /// `track_plays`,
    /// `set_destination_mpe`, `track_synth`) answer `e` every time
    /// (`None`: normally again).
    pub fn set_call_error(&self, call: &str, e: Option<VizError>) {
        let mut s = self.st();
        match e {
            Some(e) => s.call_errors.insert(call.to_owned(), e),
            None => s.call_errors.remove(call),
        };
    }

    /// Makes the next `call` answer `e` (queued: several answer in turn).
    pub fn fail_next(&self, call: &str, e: VizError) {
        self.st()
            .next_errors
            .entry(call.to_owned())
            .or_default()
            .push_back(e);
    }

    /// [`FakeSession::fail_next`] under the name the core fake uses.
    pub fn refuse_next(&self, call: &str, e: VizError) {
        self.fail_next(call, e);
    }

    /// The error `set_selection` answers with (the selection stays).
    pub fn set_selection_error(&self, e: Option<VizError>) {
        self.st().selection_error = e;
    }

    /// What the session keeps of each selection it is given.
    pub fn set_keep_selection(&self, keep: Option<KeepSelection>) {
        self.st().keep_selection = keep;
    }

    /// The `ui.json` the session holds (as read at open).
    pub fn set_layout(&self, json: Option<&str>) {
        self.st().layout = json.map(String::from);
    }

    /// The `ui.json` the session holds now.
    pub fn layout(&self) -> Option<String> {
        self.st().layout.clone()
    }

    /// Whether an edit is open (`begin_edit` without `end_edit`/`abort_edit`).
    pub fn edit_is_open(&self) -> bool {
        self.st().open_edit.is_some()
    }

    /// Every `edit_gesture` command, in order.
    pub fn gesture_edits(&self) -> Vec<EditCommand> {
        self.st().gesture_edits.clone()
    }

    /// The instrument list `destinations` answers with.
    pub fn set_destinations(&self, rows: Vec<DestRow>) {
        self.st().dests = rows;
    }

    /// The output paths `output_paths` answers with.
    pub fn set_output_paths(&self, rows: Vec<OutputPathRow>) {
        self.st().output_paths = rows;
    }

    /// What `output_paths` fails with every time (`None`: it answers).
    pub fn set_output_paths_error(&self, e: Option<VizError>) {
        self.set_call_error("output_paths", e);
    }

    /// Each `track_synth` the fake took (a refused one is not listed):
    /// seq, lane, first channel (0-based), stereo, arm_midi, mute_after.
    pub fn track_synth_calls(&self) -> Vec<(u64, u64, u16, bool, bool, bool)> {
        self.st().track_synth_calls.clone()
    }

    /// What `track_synth` fails with every time (`None`: it answers).
    pub fn set_synth_error(&self, e: Option<VizError>) {
        self.set_call_error("track_synth", e);
    }

    /// `destinations` calls.
    pub fn destination_reads(&self) -> usize {
        self.st().dest_reads
    }

    /// `lanes` calls.
    pub fn lanes_reads(&self) -> usize {
        self.st().lanes_reads
    }

    /// Scripts the drum tracks `drum_lanes(seq)` returns.
    pub fn set_drum_lanes(&self, seq: u64, rows: Vec<DrumLaneRow>) {
        self.st().drums.lanes.insert(seq, rows);
    }

    /// `drum_lanes` calls.
    pub fn drum_lanes_reads(&self) -> usize {
        self.st().drums.reads
    }

    /// `pattern_hits` calls.
    pub fn pattern_reads(&self) -> usize {
        self.st().pattern_reads
    }

    /// `lane_events` calls.
    pub fn event_reads(&self) -> usize {
        self.st().event_reads
    }

    /// Every audition note sent, in order: `("on" | "off", pitch, dest,
    /// velocity)` (a note-off carries velocity 0).
    pub fn auditions(&self) -> Vec<(String, u8, u64, u16)> {
        self.st().auditions.clone()
    }

    /// Whether `audition` sends (the default) or answers false, as a
    /// session that does not hold the engine does. A Busy refusal is
    /// scripted with `set_call_error("audition", ..)` or `fail_next`.
    pub fn set_audition_sent(&self, sent: bool) {
        self.st().audition_sent = sent;
    }

    /// Every `edit_all(label, cmds)`, in order.
    pub fn edit_alls(&self) -> Vec<(String, Vec<EditCommand>)> {
        self.st().edit_alls.clone()
    }

    // The mixer. Errors are scripted by call name (`mixer`, `levels`,
    // `gesture`, `automation_state`, `set_automation_mode`,
    // `heard_values`, `run_mixer`, `add_bus`, `new_bus_from`,
    // `remove_bus`, `rename_strip`, `set_output`, `add_send`, `edit_send`,
    // `remove_send`, `set_strip_colour`,
    // `release_channel_touches`, `set_surface_selection`, `remove_insert`,
    // `move_insert`, `set_bypass`, `set_sidechain`, `set_eq`,
    // `load_plugins`, `held_slots`, `set_midi_mix`, `preview_midi_mix`); a gesture phase
    // also answers `gesture_touch`, `gesture_value` or `gesture_release`
    // first.

    /// The mixer `mixer()` answers with.
    pub fn set_mixer(&self, m: MixerSnapshot) {
        self.st().mixer = m;
    }

    /// Edits the scripted mixer.
    pub fn edit_mixer(&self, f: impl FnOnce(&mut MixerSnapshot)) {
        f(&mut self.st().mixer);
    }

    pub fn mixer_snapshot(&self) -> MixerSnapshot {
        self.st().mixer.clone()
    }

    /// `mixer` calls (refused ones included).
    pub fn mixer_reads(&self) -> usize {
        self.st().mixer_reads
    }

    /// What every `levels()` answers with.
    pub fn set_levels(&self, l: MixerLevels) {
        self.st().levels = l;
    }

    /// What every `loudness()` answers with, until a reset.
    pub fn set_loudness(&self, l: LiveLoudnessRow) {
        self.st().loudness = l;
    }

    /// `reset_loudness` calls (refused ones included).
    pub fn loudness_resets(&self) -> usize {
        self.st().loudness_resets
    }

    /// `levels` calls (refused ones included).
    pub fn levels_reads(&self) -> usize {
        self.st().levels_reads
    }

    /// Every gesture phase the session took, in order, with `alone`.
    pub fn gestures(&self) -> Vec<(AutomationTargetRow, GesturePhaseRow, bool)> {
        self.st().gestures.clone()
    }

    pub fn clear_gestures(&self) {
        self.st().gestures.clear();
    }

    /// What `automation_state` answers with.
    pub fn set_automation_state(&self, a: AutomationStateRow) {
        self.st().automation = a;
    }

    /// The heard values `heard_values` answers while playing (dB, −1…1
    /// for a pan); other targets are `None`.
    pub fn set_heard(&self, heard: HashMap<AutomationTargetRow, f64>) {
        self.st().heard = heard;
    }

    /// The targets of every `heard_values` call.
    pub fn heard_calls(&self) -> Vec<Vec<AutomationTargetRow>> {
        self.st().heard_calls.clone()
    }

    /// Every `set_automation_mode(strips, mode)`.
    pub fn mode_calls(&self) -> Vec<(Vec<u64>, AutomationModeRow)> {
        self.st().mode_calls.clone()
    }

    /// Every `set_surface_selection(strips)`.
    pub fn surface_selections(&self) -> Vec<Vec<u64>> {
        self.st().surface_selections.clone()
    }

    /// Every `set_surface_mixer(first)`.
    pub fn surface_mixers(&self) -> Vec<Option<u64>> {
        self.st().surface_mixers.clone()
    }

    /// The holder of every gesture phase the session took, in order.
    pub fn holders(&self) -> Vec<GestureHolderRow> {
        self.st().holders.clone()
    }

    /// How many touches `release_channel_touches` says it released.
    pub fn set_channel_touches(&self, n: u32) {
        self.st().channel_touches = n;
    }

    /// The slots safe mode holds off (`held_slots`); `load_plugins` takes
    /// them out.
    pub fn set_held(&self, slots: Vec<u64>) {
        self.st().held = slots;
    }

    /// Every `load_plugins(slots)`.
    pub fn loaded(&self) -> Vec<Vec<u64>> {
        self.st().loaded.clone()
    }

    /// Every `add_insert(strip, index, plugin)` that was not refused
    /// (script a refusal with `set_call_error("add_insert", ..)`).
    pub fn add_inserts(&self) -> Vec<(u64, Option<u32>, PluginRefRow)> {
        self.st().add_inserts.clone()
    }

    /// Every `add_plugin_instrument(name, plugin)` that was not refused
    /// (`set_call_error("add_plugin_instrument", ..)`).
    pub fn plugin_instruments(&self) -> Vec<(String, PluginRefRow)> {
        self.st().plugin_instruments.clone()
    }

    /// Every `set_destination_plugin(dest, plugin)` that was not refused
    /// (`set_call_error("set_destination_plugin", ..)`).
    pub fn destination_plugins(&self) -> Vec<(u64, PluginRefRow)> {
        self.st().destination_plugins.clone()
    }

    /// Every `preview_midi_mix(dest, volume, pan)`.
    pub fn midi_previews(&self) -> Vec<(u64, Option<u8>, Option<u8>)> {
        self.st().midi_previews.clone()
    }

    /// Every `set_midi_mix(dest, mix)` the session took.
    pub fn midi_mixes(&self) -> Vec<(u64, MidiMixRow)> {
        self.st().midi_mixes.clone()
    }

    /// Edits the scripted destinations.
    pub fn edit_destinations(&self, f: impl FnOnce(&mut Vec<DestRow>)) {
        f(&mut self.st().dests);
    }

    /// Every `run_mixer(id, args)`.
    pub fn run_mixers(&self) -> Vec<(String, Vec<ControlArg>)> {
        self.st().run_mixers.clone()
    }

    /// A mixer edit: scripted error, logged call, the change, a new
    /// document version (the mixer's too).
    fn mixer_edit(
        &self,
        call: &str,
        logged: String,
        change: impl FnOnce(&mut MixerSnapshot) -> Result<(), VizError>,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, call)?;
        s.calls.push(logged);
        change(&mut s.mixer)?;
        let snap = Self::command_result(&mut s);
        s.mixer.version = snap.version;
        Ok(snap)
    }

    /// Applies a released touch's value to the mixer, as the core's step.
    fn land(m: &mut MixerSnapshot, t: AutomationTargetRow, v: f64) {
        use core_model::automation::{fader_db, pan_of};
        match t {
            AutomationTargetRow::StripFader { strip } => {
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                    s.gain_db = fader_db(v);
                }
            }
            AutomationTargetRow::StripPan { strip } => {
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                    s.pan = pan_of(v);
                }
            }
            AutomationTargetRow::StripMute { strip } => {
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                    s.mute = v >= 0.5;
                }
            }
            AutomationTargetRow::StripSolo { strip } => {
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                    s.solo = v >= 0.5;
                }
            }
            AutomationTargetRow::SendLevel { strip, send } => {
                if let Some(x) = m
                    .strips
                    .iter_mut()
                    .find(|s| s.id == strip)
                    .and_then(|s| s.sends.get_mut(usize::from(send)))
                {
                    x.level_db = fader_db(v);
                }
            }
            AutomationTargetRow::VcaFader { vca } => {
                if let Some(x) = m.vcas.iter_mut().find(|x| x.id == vca) {
                    x.gain_db = fader_db(v);
                }
            }
            AutomationTargetRow::PluginParam { .. } | AutomationTargetRow::VelocityScale { .. } => {
            }
        }
    }

    fn take_gesture(
        &self,
        target: AutomationTargetRow,
        phase: GesturePhaseRow,
        holder: GestureHolderRow,
        alone: bool,
    ) -> Result<(), VizError> {
        let mut s = self.st();
        let name = match phase {
            GesturePhaseRow::Touch { .. } => "gesture_touch",
            GesturePhaseRow::Value { .. } => "gesture_value",
            GesturePhaseRow::Release => "gesture_release",
        };
        Self::scripted(&mut s, name)?;
        Self::scripted(&mut s, "gesture")?;
        s.gestures.push((target, phase, alone));
        s.holders.push(holder);
        match phase {
            GesturePhaseRow::Touch { value } => {
                s.touch_values.insert(target, value);
            }
            GesturePhaseRow::Value { value } => {
                s.touch_values.insert(target, Some(value));
            }
            GesturePhaseRow::Release => {
                if let Some(Some(v)) = s.touch_values.remove(&target) {
                    Self::land(&mut s.mixer, target, v);
                    let snap = Self::command_result(&mut s);
                    s.mixer.version = snap.version;
                }
            }
        }
        Ok(())
    }
}

/// Plug-in windows (host H2): parameters, editors and their calls.
impl FakeSession {
    /// Slot `slot`'s parameters.
    pub fn set_params(&self, slot: u64, params: Vec<ParamRow>) {
        self.st().windows.params.insert(slot, params);
    }

    /// What the looper in slot `slot` holds and does.
    pub fn set_looper(&self, slot: u64, row: LooperRow, live: LooperLive) {
        self.st().windows.loopers.insert(slot, (row, live));
    }

    /// Every press on a looper that was taken: its slot, the press, and
    /// its time on the host clock (0: now).
    pub fn looper_presses(&self) -> Vec<(u64, Press, u64)> {
        self.st().windows.looper_presses.clone()
    }

    /// What every To Track that is done says it made.
    pub fn set_to_track_report(&self, report: ToTrackReport) {
        self.st().windows.to_track_report = Some(report);
    }

    /// What Bounce in Place's check answers (default: nothing to say).
    pub fn set_in_place_check(&self, row: InPlaceCheckRow) {
        self.st().windows.in_place_check = row;
    }

    /// What every Bounce in Place that is done says it added.
    pub fn set_in_place_report(&self, report: InPlaceReportRow) {
        self.st().windows.in_place_report = Some(report);
    }

    /// The host time of every To Track that was started.
    pub fn to_track_times(&self) -> Vec<u64> {
        self.st().windows.to_track_times.clone()
    }

    /// Slot `slot` holds no looper any more.
    pub fn forget_looper(&self, slot: u64) {
        self.st().windows.loopers.remove(&slot);
    }

    /// Slot `slot`'s factory presets and the one it holds (a built-in).
    pub fn set_presets(&self, slot: u64, names: &[&str], current: Option<u32>) {
        let current = current.and_then(|i| names.get(i as usize));
        self.set_preset_row(
            slot,
            vizdaw_ffi::PluginPresetsRow {
                factory: names.iter().map(|n| (*n).to_owned()).collect(),
                current: current.map(|n| vizdaw_ffi::CurrentPreset {
                    from: vizdaw_ffi::PresetFrom::Factory,
                    name: (*n).to_owned(),
                }),
                offered: true,
                ..Default::default()
            },
        );
    }

    /// What `plugin_presets` answers for slot `slot`.
    pub fn set_preset_row(&self, slot: u64, row: vizdaw_ffi::PluginPresetsRow) {
        self.st().windows.presets.insert(slot, row);
    }

    /// Preset work that begins: logged, or refused as scripted. Its files
    /// are none.
    fn preset_work(
        &self,
        call: &str,
        slot: u64,
        args: &str,
    ) -> Result<vizdaw_ffi::PresetWork, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, call)?;
        s.calls.push(format!("{call} slot={slot}{args}"));
        Ok(vizdaw_ffi::PresetWork::scripted(slot))
    }

    /// Slot `slot` has no parameters (it is not running).
    pub fn clear_params(&self, slot: u64) {
        self.st().windows.params.remove(&slot);
    }

    /// Slot `slot`'s editor and its open size (`None`: it has none).
    pub fn set_editor(&self, slot: u64, size: Option<EditorSize>) {
        let mut s = self.st();
        match size {
            Some(e) => s.windows.editors.insert(slot, e),
            None => s.windows.editors.remove(&slot),
        };
    }

    /// The size a resizable editor takes when asked (`None`: the asked).
    pub fn set_resize_answer(&self, size: Option<(u32, u32)>) {
        self.st().windows.resize_answer = size;
    }

    /// Every editor opened: slot, parent, scale.
    pub fn opened_editors(&self) -> Vec<(u64, u64, f64)> {
        self.st().windows.opened.clone()
    }

    /// Every editor closed.
    pub fn closed_editors(&self) -> Vec<u64> {
        self.st().windows.closed.clone()
    }

    /// Every resize an editor answered: slot, width, height.
    pub fn resized_editors(&self) -> Vec<(u64, u32, u32)> {
        self.st().windows.resized.clone()
    }

    /// The windows saved as open, in slot order.
    pub fn windows_open(&self) -> Vec<u64> {
        self.st().windows.open.iter().copied().collect()
    }

    /// The next `idle()` says these slots' parameters changed.
    pub fn set_idle_params_changed(&self, slots: Vec<u64>) {
        self.st().windows.idle_params_changed = slots;
    }

    /// The next `idle()` reports these editor resize requests.
    pub fn set_idle_editor_resize(&self, resizes: Vec<EditorResize>) {
        self.st().windows.idle_editor_resize = resizes;
    }

    /// Every `set_builtin_sound(dest, sound)` the session took.
    pub fn builtin_sounds(&self) -> Vec<(u64, BuiltinSound)> {
        self.st().windows.sounds.clone()
    }
}

/// Control surfaces and MIDI learn (slice 9d): scripted events, state
/// and maps, and the calls. Errors are scripted by call name
/// ([`FakeSession::set_call_error`], [`FakeSession::fail_next`]).
impl FakeSession {
    /// Events the next `take_surface_events` drains (appended).
    pub fn push_surface_events(&self, events: Vec<SurfaceEventRow>) {
        self.st().surfaces.events.extend(events);
    }

    /// Events the surfaces' input makes at the next `idle` (the core
    /// routes surface input only in `idle`); drained after it.
    pub fn push_surface_events_on_idle(&self, events: Vec<SurfaceEventRow>) {
        self.st().surfaces.on_idle.extend(events);
    }

    /// How many times `idle` was called.
    pub fn idle_calls(&self) -> usize {
        self.st().idle_calls
    }

    /// The project's learn maps, as `learn_maps` answers.
    pub fn set_learn_maps(&self, maps: Vec<LearnMapRow>) {
        self.st().surfaces.maps = maps;
    }

    /// What `surface_state` answers from now on.
    pub fn set_surface_state(&self, row: SurfaceStateRow) {
        self.st().surfaces.state = row;
    }

    /// How many times `focus_surfaces` was called, refused or not.
    pub fn focus_calls(&self) -> usize {
        self.st().surfaces.focus_calls
    }

    /// Every `set_surface_count_in(on)`, refused or not.
    pub fn surface_count_ins(&self) -> Vec<bool> {
        self.st().surfaces.count_ins.clone()
    }

    /// Every `inject_surface(surface, bytes)` taken.
    pub fn surface_injections(&self) -> Vec<(u32, Vec<u8>)> {
        self.st().surfaces.injections.clone()
    }

    /// Every `learn_target(target)` taken.
    pub fn learn_targets(&self) -> Vec<AutomationTargetRow> {
        self.st().surfaces.learn_targets.clone()
    }

    /// Every `unlearn_target(target)` taken.
    pub fn unlearn_targets(&self) -> Vec<AutomationTargetRow> {
        self.st().surfaces.unlearn_targets.clone()
    }

    /// Every `set_learn_mode(source, mode)` taken.
    pub fn learn_modes(&self) -> Vec<(LearnSourceRow, LearnModeRow)> {
        self.st().surfaces.learn_modes.clone()
    }

    /// Every `set_learn_pickup(source, on)` taken.
    pub fn learn_pickups(&self) -> Vec<(LearnSourceRow, bool)> {
        self.st().surfaces.learn_pickups.clone()
    }

    /// Every `remove_learn(source)` taken.
    pub fn removed_learns(&self) -> Vec<LearnSourceRow> {
        self.st().surfaces.removed_learns.clone()
    }

    /// A learn-map change: refused as scripted, else `change` runs on the
    /// state and the document is answered.
    fn learn_edit(
        &self,
        call: &str,
        change: impl FnOnce(&mut Surfaces),
    ) -> Result<DocSnapshot, VizError> {
        {
            let mut s = self.st();
            Self::scripted(&mut s, call)?;
            s.calls.push(call.to_owned());
            change(&mut s.surfaces);
            // As the core: one undo step, named for the edit.
            let label = if call == "set_learn_mode" || call == "set_learn_pickup" {
                "MIDI Learn"
            } else {
                "Remove MIDI Learn"
            };
            Self::command_result(&mut s);
            s.snap.undo_label = Some(label.into());
        }
        Ok(self.snap())
    }
}

/// The external sample editor (slice 10g Task 3).
impl FakeSession {
    /// The copy `open_external(event)` writes.
    pub fn set_external_copy(&self, event: u64, path: &str) {
        self.st().external.copies.insert(event, path.into());
    }

    /// What `external_edit(event)` answers.
    pub fn set_external_state(&self, event: u64, state: ExternalEditStateRow) {
        self.st().external.states.insert(event, state);
    }

    /// `apply_external_edit` refuses with `e` (`None`: it starts a job).
    pub fn set_apply_external_error(&self, e: Option<VizError>) {
        self.st().external.apply_error = e;
    }

    /// Every `apply_external_edit(event, path)` that started a job.
    pub fn applied_external(&self) -> Vec<(u64, String)> {
        self.st().external.applied.clone()
    }

    /// External Edit job `id` answers `state` from now on.
    pub fn set_job_state(&self, id: u64, state: JobStateRow) {
        if let Some(j) = self.st().external.jobs.get_mut(&id) {
            j.state = state;
            if state != JobStateRow::Running {
                j.progress = 1.0;
            }
        }
    }

    /// External Edit job `id`'s message (a failure's why).
    pub fn set_job_message(&self, id: u64, message: Option<&str>) {
        if let Some(j) = self.st().external.jobs.get_mut(&id) {
            j.message = message.map(String::from);
        }
    }
}

/// Files and jobs (slice 7a): scripted jobs and the file reads.
impl FakeSession {
    /// The next job started runs `script` (queued: several start in turn;
    /// with none queued a job is done at its first poll).
    pub fn script_job(&self, script: JobScript) {
        self.st().files.scripts.push_back(script);
    }

    /// Every job started, in order, with what started it.
    pub fn jobs_started(&self) -> Vec<StartedJob> {
        self.st().files.started.clone()
    }

    /// Every `cancel_job(id)`, in order.
    pub fn cancelled_jobs(&self) -> Vec<u64> {
        self.st().files.cancelled.clone()
    }

    /// How many times read call `name` (`job`, `media`, `project_info`,
    /// the checks …) was answered.
    pub fn reads(&self, name: &str) -> usize {
        self.st().files.reads.get(name).copied().unwrap_or(0)
    }

    pub fn set_media(&self, rows: Vec<MediaRow>) {
        self.st().files.media = rows;
    }

    /// What `recheck_media` answers (the offline set changed).
    pub fn set_recheck_media(&self, changed: bool) {
        self.st().files.recheck = changed;
    }

    /// What `project_info` answers (default: 48 kHz, 24-bit, nothing
    /// mismatched, no device rate).
    pub fn set_project_info(&self, info: ProjectInfoRow) {
        self.st().files.project_info = Some(info);
    }

    /// What `bounce_check` answers (default: no frames, no files).
    pub fn set_bounce_check(&self, row: BounceCheckRow) {
        self.st().files.bounce_check = Some(row);
    }

    /// Every request `bounce_check` was asked about, in order.
    pub fn bounce_checks(&self) -> Vec<BounceRequestRow> {
        self.st().files.bounce_checks.clone()
    }

    /// What dry run `call` (`export_midi_check`, `export_midi_clip_check`,
    /// `export_dawproject_check`, `export_aaf_check`) answers (default: an
    /// empty report).
    pub fn set_check_report(&self, call: &str, report: ReportRow) {
        self.st().files.reports.insert(call.to_owned(), report);
    }

    /// What `export_for_daw_check` answers (unscripted: refused).
    pub fn set_for_daw_check(&self, row: ForDawCheckRow) {
        self.st().files.for_daw_check = Some(row);
    }

    /// What `midi_file_info(path)` answers (unscripted: refused as
    /// unreadable).
    pub fn set_midi_file_info(&self, path: &str, info: MidiFileInfoRow) {
        self.st().files.midi_info.insert(path.to_owned(), info);
    }

    /// What `export_midi_clip_names` answers (default: none).
    pub fn set_clip_names(&self, row: ClipNamesRow) {
        self.st().files.clip_names = Some(row);
    }

    /// Every `export_for_daw_check(req)`, in order.
    pub fn for_daw_checks(&self) -> Vec<ForDawRequestRow> {
        self.st().files.for_daw_checks.clone()
    }

    /// Every `export_dawproject_check(req)`, in order.
    pub fn dawproject_checks(&self) -> Vec<DawprojectExportRequestRow> {
        self.st().files.dawproject_checks.clone()
    }

    /// Every `export_aaf_check(req)`, in order.
    pub fn aaf_checks(&self) -> Vec<AafExportRequestRow> {
        self.st().files.aaf_checks.clone()
    }

    /// Every `export_midi_check(req)`, in order.
    pub fn smf_checks(&self) -> Vec<SmfExportRequestRow> {
        self.st().files.smf_checks.clone()
    }

    /// Every `export_midi_clip_check(req)`, in order.
    pub fn clip_checks(&self) -> Vec<ClipExportRequestRow> {
        self.st().files.clip_checks.clone()
    }

    /// Every `export_midi_clip_names(req)`, in order.
    pub fn clip_name_requests(&self) -> Vec<ClipExportRequestRow> {
        self.st().files.clip_name_requests.clone()
    }

    pub fn set_snapshots(&self, rows: Vec<SnapshotRow>) {
        self.st().files.snapshots = rows;
    }

    /// What `confirm_merge` answers (default: an empty report).
    pub fn set_merge_report(&self, report: ReportRow) {
        self.st().files.merge_report = Some(report);
    }

    pub fn set_interchange_report(&self, report: Option<ReportRow>) {
        self.st().files.interchange_report = report;
    }

    /// The song info the session holds now.
    pub fn song(&self) -> SongInfoRow {
        self.st().files.song_info.clone()
    }

    /// What `song_info` answers (default: no texts).
    pub fn set_song(&self, info: SongInfoRow) {
        self.st().files.song_info = info;
    }

    pub fn set_recovered_files(&self, rows: Vec<RecoveredFileRow>) {
        self.st().files.recovered = rows;
    }

    /// What `project_id` answers.
    pub fn set_project_id(&self, id: Option<&str>) {
        self.st().files.project_id = id.map(str::to_owned);
    }

    /// The exports `has_snapshot` answers true for.
    pub fn set_snapshot_ids(&self, ids: &[&str]) {
        self.st().files.snapshot_ids = ids.iter().map(|i| i.to_string()).collect();
    }

    pub fn set_copies_size(&self, row: CopiesSizeRow) {
        self.st().files.copies = Some(row);
    }

    fn read(s: &mut State, call: &str) -> Result<(), VizError> {
        Self::scripted(s, call)?;
        *s.files.reads.entry(call.to_owned()).or_default() += 1;
        Ok(())
    }

    /// Starts a job of `kind` for `request`: its ID.
    fn start_job(
        &self,
        call: &str,
        logged: String,
        kind: JobKindRow,
        request: JobRequest,
    ) -> Result<u64, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, call)?;
        s.calls.push(logged);
        let f = &mut s.files;
        let id = f.next_job;
        f.next_job += 1;
        let script = f.scripts.pop_front().unwrap_or_else(JobScript::done);
        f.jobs.push((
            id,
            FakeJob {
                kind,
                script,
                polls: 0,
                cancelled: false,
                merge_closed: false,
            },
        ));
        f.started.push(StartedJob { id, kind, request });
        Ok(id)
    }

    fn job_mut(f: &mut Files, id: u64) -> Result<&mut FakeJob, VizError> {
        f.jobs
            .iter_mut()
            .find(|(j, _)| *j == id)
            .map(|(_, j)| j)
            .ok_or_else(|| VizError::Model {
                message: format!("unknown job {id}"),
            })
    }

    /// The row of a job, as a poll answers it (advancing it one step).
    fn poll(f: &mut Files, id: u64) -> Result<JobRow, VizError> {
        let job = Self::job_mut(f, id)?;
        let mut row = JobRow {
            id,
            kind: job.kind,
            progress: 0.0,
            state: JobStateRow::Running,
            message: None,
            problems: vec![],
            created: vec![],
            report: None,
            written: vec![],
            merge: None,
        };
        let step = job.polls;
        job.polls += 1;
        if job.cancelled {
            row.state = JobStateRow::Cancelled;
            return Ok(row);
        }
        if let Some(p) = job.script.steps.get(step) {
            row.progress = *p;
            row.message = job.script.says.clone();
            return Ok(row);
        }
        match &job.script.end {
            JobEnd::Done {
                written,
                report,
                created,
                merge,
                problems,
                ..
            } => {
                row.progress = 1.0;
                row.state = JobStateRow::Done;
                row.written = written.clone();
                row.report = report.clone();
                row.created = created.clone();
                row.merge = merge.clone();
                row.problems = problems.clone();
            }
            JobEnd::Failed { message, problems } => {
                row.state = JobStateRow::Failed;
                row.message = Some(message.clone());
                row.problems = problems.clone();
            }
            JobEnd::Cancelled => row.state = JobStateRow::Cancelled,
        }
        Ok(row)
    }

    /// A job that ended done just now: what it changes in the fake.
    fn landed(f: &mut Files, id: u64) {
        let Some(StartedJob {
            request: JobRequest::Format(format),
            ..
        }) = f.started.iter().find(|j| j.id == id)
        else {
            return;
        };
        let format = *format;
        let info = f.project_info.get_or_insert_with(default_project_info);
        info.format = format;
    }

    /// A merge job done, not cancelled, and not yet confirmed or dropped.
    fn held_merge(f: &mut Files, job: u64) -> Result<&mut FakeJob, VizError> {
        let no = || VizError::Model {
            message: vizdaw_ffi::dawproject::NO_MERGE_WAITING.into(),
        };
        let j = Self::job_mut(f, job).map_err(|_| no())?;
        let ended = j.polls > j.script.steps.len();
        let done = matches!(j.script.end, JobEnd::Done { .. });
        if j.kind != JobKindRow::MergeDawproject || !ended || !done || j.cancelled || j.merge_closed
        {
            return Err(no());
        }
        Ok(j)
    }

    fn check_report(&self, call: &str) -> Result<ReportRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, call)?;
        Ok(s.files
            .reports
            .get(call)
            .cloned()
            .unwrap_or_else(empty_report))
    }

    /// The name an export of `seq` suggests: the song title, else the
    /// sequence's name.
    fn song_name(s: &State, seq: u64) -> Result<String, VizError> {
        if let Some(t) = s.files.song_info.title.as_ref().filter(|t| !t.is_empty()) {
            return Ok(t.clone());
        }
        s.snap
            .sequences
            .iter()
            .find(|q| q.id == seq)
            .map(|q| q.name.clone())
            .ok_or_else(|| VizError::Model {
                message: format!("unknown sequence {seq}"),
            })
    }
}

/// Recording, step entry, the click and the input (slice 8a).
impl FakeSession {
    /// The loop wraps: the next pass plays (the one playing completes).
    pub fn next_pass(&self) {
        if let Some(r) = self.st().rec.pass.as_mut() {
            r.pass += 1;
        }
    }

    /// The count-in is over: the transport rolls and pass 1 plays.
    pub fn count_in_done(&self) {
        let mut s = self.st();
        if let Some(r) = s.rec.pass.as_mut() {
            r.pass = r.pass.max(1);
            r.pass_start_tick = Some(r.range_start_tick);
        }
        s.transport.counting_in = false;
        s.transport.playing = true;
    }

    /// The pass ends by itself (the punch out passed, the input went
    /// away): it lands as Stop lands it, with no Stop called.
    pub fn end_pass_by_itself(&self) {
        let mut s = self.st();
        Self::land_pass(&mut s);
    }

    /// As [`Self::end_pass_by_itself`], and the next idle says why, as
    /// the core does: `Recording stopped: <why>.`.
    pub fn end_pass_by_itself_because(&self, why: &str) {
        let mut s = self.st();
        Self::land_pass(&mut s);
        s.idle_problems.push(format!("Recording stopped: {why}."));
    }

    /// A pass lands: the take is one undo step "Record", the transport
    /// stops, and a Save made meanwhile saves now.
    fn land_pass(s: &mut State) {
        if s.rec.pass.take().is_none() {
            return;
        }
        s.rec.fates.clear();
        s.transport.playing = false;
        s.transport.counting_in = false;
        Self::command_result(s);
        s.snap.undo_label = Some("Record".into());
        if std::mem::take(&mut s.rec.save_after_pass) {
            s.calls.push("save".into());
            s.snap.dirty = false;
        }
    }

    /// `Busy` "Stop recording first." while a pass records.
    fn not_recording(s: &State) -> Result<(), VizError> {
        match s.rec.pass {
            Some(_) => Err(VizError::Busy {
                message: "Stop recording first.".into(),
            }),
            None => Ok(()),
        }
    }

    /// What `save_as_refusal` answers (default none).
    pub fn set_save_as_refusal(&self, text: Option<&str>) {
        self.st().rec.save_as_refusal = text.map(str::to_owned);
    }

    /// The metronome `click` answers.
    pub fn set_click_row(&self, click: ClickRow) {
        self.st().rec.click = Some(click);
    }

    /// Every `run_click(id, args)`, in order.
    pub fn clicks_run(&self) -> Vec<(String, Vec<ControlArg>)> {
        self.st().rec.clicks_run.clone()
    }

    /// Holds the next `input_info` read (queued): it takes its answer,
    /// then waits for the release.
    pub fn hold_input_info(&self) -> Arc<ReadHold> {
        let h = Arc::new(ReadHold::default());
        self.st().files.input_holds.push_back(h.clone());
        h
    }

    /// What `input_info` answers (default: no input).
    pub fn set_input(&self, info: InputInfoRow) {
        self.st().rec.input = Some(info);
    }

    /// The recording pass's clipped-sample count of track `lane` (as the
    /// core counts them while it records).
    pub fn set_pass_clipped(&self, lane: u64, clipped: u64) {
        if let Some(r) = self.st().rec.pass.as_mut() {
            for l in r.lanes.iter_mut().filter(|l| l.lane == lane) {
                l.clipped = clipped;
            }
        }
    }

    /// The peaks the next `input_levels` answers (then silence).
    pub fn set_input_levels(&self, levels: Vec<f32>) {
        self.st().rec.levels = levels;
    }

    /// What `recording_waveform` answers for a recording audio track
    /// (default: silent columns).
    pub fn set_recording_waveform(&self, rows: OverviewRows) {
        self.st().rec.waveform = Some(rows);
    }

    /// Every `recording_waveform` answered: (track, from frame, to frame,
    /// columns).
    pub fn recording_waveform_asks(&self) -> Vec<(u64, u64, u64, u32)> {
        self.st().rec.waveform_asks.clone()
    }

    /// Changes the pass recording now (as the core reports it next).
    pub fn with_pass(&self, f: impl FnOnce(&mut RecordStateRow)) {
        if let Some(r) = self.st().rec.pass.as_mut() {
            f(r);
        }
    }

    /// The tempo map `seconds_at` follows from now on (`None`: the
    /// transport's ticks per second throughout); `ticks_at` keeps the
    /// constant rate.
    pub fn set_seconds_at_map(&self, map: Option<SecondsMap>) {
        self.st().rec.seconds_map = map;
    }

    /// What the next `step_entry` answers (queued).
    pub fn script_step(&self, result: StepResultRow) {
        self.st().rec.steps.push_back(result);
    }

    /// Every `step_entry(seq, lane, _, input)`, in order.
    pub fn step_inputs(&self) -> Vec<(u64, u64, StepInputRow)> {
        self.st().rec.step_inputs.clone()
    }

    /// Every `run_chore(id, args)`, in order.
    pub fn chores_run(&self) -> Vec<(String, Vec<ControlArg>)> {
        self.st().rec.chores.clone()
    }

    /// Every `run_translated(id, args)`, in order.
    pub fn translated_run(&self) -> Vec<(String, Vec<ControlArg>)> {
        self.st().rec.translated.clone()
    }

    /// Every `inject_midi(port, bytes)`, in order.
    pub fn injected(&self) -> Vec<(String, Vec<u8>)> {
        self.st().rec.injected.clone()
    }

    /// What `inject_midi` answers (default false: nothing took them).
    pub fn set_inject_taken(&self, taken: bool) {
        self.st().rec.inject_taken = taken;
    }

    /// The free space on the project's volume that `record_state`
    /// reports, idle or recording (default none: no reading).
    pub fn set_free_bytes(&self, bytes: Option<u64>) {
        self.st().rec.free_bytes = bytes;
    }

    /// The record state while idle, as the core answers it.
    fn idle_record() -> RecordStateRow {
        RecordStateRow {
            recording: false,
            seq: None,
            spec: None,
            pass: 0,
            kept: 0,
            discarded: 0,
            lanes: vec![],
            frames: 0,
            overflows: 0,
            gap_frames: 0,
            free_bytes: None,
            underruns: 0,
            late_starts: 0,
            recovered: vec![],
            recovered_files: vec![],
            pass_start_tick: None,
            pass_start_file_frame: 0,
            range_start_tick: 0,
        }
    }

    /// `keep_pass` / `discard_pass`: decides the completed loop passes
    /// still undecided (the one playing is not touched).
    fn press_pass(&self, call: &str, keep: bool) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, call)?;
        let bad = |m: &str| VizError::Model { message: m.into() };
        let Some(r) = s.rec.pass.as_ref() else {
            return Err(bad("nothing is recording"));
        };
        if !r.spec.as_ref().is_some_and(|p| p.looped) {
            return Err(bad(
                "keep and discard act on loop passes; this recording does not loop",
            ));
        }
        let completed = r.pass.saturating_sub(1) as usize;
        s.calls.push(call.to_owned());
        let fates = &mut s.rec.fates;
        if fates.len() < completed {
            fates.resize(completed, None);
        }
        for f in fates.iter_mut().take(completed) {
            f.get_or_insert(keep);
        }
        Ok(())
    }

    /// A step's length now, as the core's.
    fn step_len(st: &StepStateRow) -> i64 {
        vizdaw_ffi::step_length(st.value, st.dotted, st.triplet)
    }
}

fn core_click() -> ClickRow {
    ClickRow {
        on: false,
        level_db: -6.0,
        mode: ClickModeRow::PlayAndRecord,
    }
}

fn no_input() -> InputInfoRow {
    InputInfoRow {
        device: String::new(),
        channels: 0,
        names: vec![],
        input_latency_frames: 0,
        output_latency_frames: 0,
        buffer_frames: 0,
        round_trip_frames: 0,
        opening: false,
        sample_rate: 0.0,
        midi_fx_dropped: 0,
        per_note_dropped: 0,
        mpe_stolen: 0,
    }
}

fn default_project_info() -> ProjectInfoRow {
    ProjectInfoRow {
        format: ProjectFormatRow {
            sample_rate: 48_000,
            depth: BitDepthRow::Int24,
        },
        mismatched: 0,
        rate_mismatch: false,
        device_rate: 0.0,
    }
}

fn empty_report() -> ReportRow {
    ReportRow {
        summary: String::new(),
        items: vec![],
    }
}

/// The destination calls of slice 10i.
impl FakeSession {
    /// Every `set_return_latency(dest, ms)` the session took.
    pub fn return_latencies(&self) -> Vec<(u64, f32)> {
        self.st().destinations.latencies.clone()
    }

    /// Every `add_midi_destination(name, port, channel)` it took.
    pub fn added_destinations(&self) -> Vec<(String, String, u8)> {
        self.st().destinations.added.clone()
    }

    /// Every `edit_midi_destination(dest, name, port, channel)` it took.
    pub fn edited_destinations(&self) -> Vec<(u64, String, String, u8)> {
        self.st().destinations.edited.clone()
    }

    /// Every `measure_return(dest)` it took.
    pub fn measures(&self) -> Vec<u64> {
        self.st().destinations.measures.clone()
    }

    /// What `measure_return` finds from now on (default 25.0 ms, 5 notes).
    pub fn set_measured(&self, ms: f32, onsets: u32) {
        let mut s = self.st();
        s.destinations.measured_ms = ms;
        s.destinations.onsets = onsets;
    }
}

impl DocSession for FakeSession {
    fn params(&self, slot: u64) -> Result<Vec<ParamRow>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "params")?;
        Ok(s.windows.params.get(&slot).cloned().unwrap_or_default())
    }
    fn plugin_presets(&self, slot: u64) -> Result<vizdaw_ffi::PluginPresetsRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "plugin_presets")?;
        Ok(s.windows.presets.get(&slot).cloned().unwrap_or_default())
    }
    fn preset_list(&self, slot: u64) -> Result<vizdaw_ffi::PresetWork, VizError> {
        self.preset_work("preset_list", slot, "")
    }
    fn preset_load(
        &self,
        slot: u64,
        name: String,
        from: Option<vizdaw_ffi::PresetFrom>,
        mark: Option<String>,
    ) -> Result<vizdaw_ffi::PresetWork, VizError> {
        let args = format!(" name={name} from={from:?} mark={mark:?}");
        self.preset_work("preset_load", slot, &args)
    }
    fn preset_save(
        &self,
        slot: u64,
        name: String,
        replace: Option<String>,
    ) -> Result<vizdaw_ffi::PresetWork, VizError> {
        let args = format!(" name={name} replace={replace:?}");
        self.preset_work("preset_save", slot, &args)
    }
    fn preset_rename(
        &self,
        slot: u64,
        name: String,
        to: String,
        mark: String,
    ) -> Result<vizdaw_ffi::PresetWork, VizError> {
        let args = format!(" name={name} to={to} mark={mark}");
        self.preset_work("preset_rename", slot, &args)
    }
    fn preset_delete(
        &self,
        slot: u64,
        name: String,
        mark: String,
    ) -> Result<vizdaw_ffi::PresetWork, VizError> {
        self.preset_work("preset_delete", slot, &format!(" name={name} mark={mark}"))
    }
    fn preset_command(
        &self,
        id: &str,
        args: &[(String, ArgValue)],
    ) -> Result<vizdaw_ffi::PresetWork, VizError> {
        let slot = args.iter().find_map(|(n, v)| match v {
            ArgValue::Int(i) if n == "slot" => u64::try_from(*i).ok(),
            _ => None,
        });
        self.preset_work(id, slot.unwrap_or(0), &format!(" {args:?}"))
    }
    fn presets_folder(&self, slot: u64) -> Result<String, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "presets_folder")?;
        Ok(format!("/presets/slot {slot}"))
    }
    fn preset_finish(&self, done: vizdaw_ffi::PresetDone) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "preset_finish")?;
        s.calls.push(format!("preset_finish slot={}", done.slot()));
        if let Some(next) = s.next_snapshot.take() {
            s.snap = next;
        }
        Ok(s.snap.clone())
    }
    fn looper(&self, slot: u64) -> Option<(LooperRow, LooperLive)> {
        self.st().windows.loopers.get(&slot).cloned()
    }
    /// Logged as the command that makes it.
    fn looper_press(&self, slot: u64, press: Press, host_time_ns: u64) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "looper_press")?;
        s.calls.push(match press {
            Press::Loop(LoopId::One) => format!("looper.loop_1 slot={slot}"),
            Press::Loop(LoopId::Two) => format!("looper.loop_2 slot={slot}"),
            Press::Stop => format!("looper.stop slot={slot}"),
            Press::StopLoop(id) => format!("stop {id:?} slot={slot}"),
            Press::Clear(LoopId::One) => format!("looper.clear slot={slot} loop=1"),
            Press::Clear(LoopId::Two) => format!("looper.clear slot={slot} loop=2"),
            Press::ClearAll => format!("looper.clear_all slot={slot}"),
            Press::SongPlay | Press::SongStop => format!("song press slot={slot}"),
        });
        s.windows.looper_presses.push((slot, press, host_time_ns));
        Ok(())
    }
    /// Logged as the command that starts it.
    fn looper_to_track(
        &self,
        slot: u64,
        loop_: u8,
        split: bool,
        host_time_ns: u64,
    ) -> Result<u64, VizError> {
        let id = self.start_job(
            "looper_to_track",
            format!(
                "looper.to_track slot={slot} loop={} split={split}",
                loop_ + 1
            ),
            JobKindRow::LoopToTrack,
            JobRequest::LoopToTrack,
        )?;
        self.st().windows.to_track_times.push(host_time_ns);
        Ok(id)
    }
    fn looper_to_track_report(&self, job: u64) -> Result<Option<ToTrackReport>, VizError> {
        let mut s = self.st();
        let j = Self::job_mut(&mut s.files, job)?;
        let done = j.polls > j.script.steps.len() && matches!(j.script.end, JobEnd::Done { .. });
        Ok(s.windows.to_track_report.clone().filter(|_| done))
    }
    fn bounce_in_place_check(&self, r: InPlaceRequestRow) -> Result<InPlaceCheckRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "bounce_in_place_check")?;
        let _ = r;
        Ok(s.windows.in_place_check.clone())
    }
    fn bounce_in_place(
        &self,
        r: InPlaceRequestRow,
        without_missing: bool,
    ) -> Result<u64, VizError> {
        self.start_job(
            "bounce_in_place",
            format!("bounce_in_place without_missing={without_missing}"),
            JobKindRow::BounceInPlace,
            JobRequest::BounceInPlace(r),
        )
    }
    fn bounce_in_place_report(&self, job: u64) -> Option<InPlaceReportRow> {
        let mut s = self.st();
        let j = Self::job_mut(&mut s.files, job).ok()?;
        let done = j.polls > j.script.steps.len() && matches!(j.script.end, JobEnd::Done { .. });
        s.windows.in_place_report.clone().filter(|_| done)
    }
    /// Logged as "id name=value …".
    fn looper_change(
        &self,
        id: &str,
        args: &[(String, ArgValue)],
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "looper_change")?;
        let words = args.iter().map(|(name, v)| match v {
            ArgValue::Text(t) => format!(" {name}={t}"),
            ArgValue::Flag(f) => format!(" {name}={f}"),
            ArgValue::Int(i) => format!(" {name}={i}"),
        });
        let line = format!("{id}{}", words.collect::<String>());
        s.calls.push(line);
        if id == "looper.set_output" {
            set_loop_output(&mut s.windows.loopers, args);
        }
        Ok(Self::command_result(&mut s))
    }
    fn new_bus_for_loop(&self, slot: u64, loop_: u8, name: &str) -> Result<DocSnapshot, VizError> {
        let mut bus = 0;
        let logged = format!("new_bus_for_loop({slot},{loop_},{name})");
        let snap = self.mixer_edit("new_bus_for_loop", logged, |m| {
            bus = add_bus_strip(m, name);
            Ok(())
        })?;
        let mut s = self.st();
        let row = s.windows.loopers.get_mut(&slot);
        if let Some(l) = row.and_then(|(r, _)| r.loops.get_mut(usize::from(loop_))) {
            l.output = LoopOutputRow::Bus(bus);
        }
        Ok(snap)
    }
    fn open_editor(&self, slot: u64, parent: u64, scale: f64) -> Result<EditorSize, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "open_editor")?;
        let size = s
            .windows
            .editors
            .get(&slot)
            .copied()
            .ok_or_else(|| VizError::Engine {
                message: "editor unavailable: the plugin has no editor".into(),
            })?;
        s.windows.opened.push((slot, parent, scale));
        Ok(size)
    }
    fn resize_editor(&self, slot: u64, width: u32, height: u32) -> Result<EditorSize, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "resize_editor")?;
        let answer = s.windows.resize_answer.unwrap_or((width, height));
        let Some(e) = s.windows.editors.get_mut(&slot) else {
            return Err(VizError::Engine {
                message: "editor unavailable: the plugin has no editor".into(),
            });
        };
        if e.resizable {
            (e.width, e.height) = answer;
        }
        let e = *e;
        s.windows.resized.push((slot, width, height));
        Ok(e)
    }
    fn close_editor(&self, slot: u64) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "close_editor")?;
        s.windows.closed.push(slot);
        // As the core: a resize it asked for and idle has not reported
        // yet goes with it.
        s.windows.idle_editor_resize.retain(|e| e.slot != slot);
        Ok(())
    }
    fn set_window_open(&self, slot: u64, open: bool) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_window_open")?;
        if open {
            s.windows.open.insert(slot);
        } else {
            s.windows.open.remove(&slot);
        }
        Ok(())
    }
    fn open_windows(&self) -> Result<Vec<u64>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "open_windows")?;
        Ok(s.windows.open.iter().copied().collect())
    }
    fn set_builtin_sound(&self, dest: u64, sound: BuiltinSound) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_builtin_sound")?;
        let Some(d) = s.dests.iter_mut().find(|d| d.id == dest) else {
            return Err(VizError::Model {
                message: format!("unknown destination {dest}"),
            });
        };
        if d.plugin.is_some() || d.external {
            return Err(VizError::Model {
                message: "Only a Built-in Synth has these sounds.".into(),
            });
        }
        d.builtin_sound = Some(sound);
        s.windows.sounds.push((dest, sound));
        Self::command_result(&mut s);
        Ok(())
    }
    fn focus_surfaces(&self) -> Result<(), VizError> {
        let mut s = self.st();
        s.surfaces.focus_calls += 1;
        Self::scripted(&mut s, "focus_surfaces")
    }
    fn set_surface_count_in(&self, on: bool) -> Result<(), VizError> {
        let mut s = self.st();
        s.surfaces.count_ins.push(on);
        Self::scripted(&mut s, "set_surface_count_in")
    }
    fn inject_surface(&self, surface: u32, bytes: Vec<u8>) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "inject_surface")?;
        s.surfaces.injections.push((surface, bytes));
        Ok(())
    }
    fn surface_state(&self) -> Result<SurfaceStateRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "surface_state")?;
        Ok(s.surfaces.state.clone())
    }
    fn take_surface_events(&self) -> Result<Vec<SurfaceEventRow>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "take_surface_events")?;
        Ok(std::mem::take(&mut s.surfaces.events))
    }
    fn learn_target(&self, target: AutomationTargetRow) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "learn_target")?;
        s.surfaces.learn_targets.push(target);
        Ok(())
    }
    fn learn_maps(&self) -> Result<Vec<LearnMapRow>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "learn_maps")?;
        Ok(s.surfaces.maps.clone())
    }
    fn set_learn_mode(
        &self,
        source: LearnSourceRow,
        mode: LearnModeRow,
    ) -> Result<DocSnapshot, VizError> {
        self.learn_edit("set_learn_mode", |f| {
            for m in f.maps.iter_mut().filter(|m| m.source == source) {
                m.mode = mode;
            }
            f.learn_modes.push((source, mode));
        })
    }
    fn set_learn_pickup(&self, source: LearnSourceRow, on: bool) -> Result<DocSnapshot, VizError> {
        self.learn_edit("set_learn_pickup", |f| {
            for m in f.maps.iter_mut().filter(|m| m.source == source) {
                m.pickup = on;
            }
            f.learn_pickups.push((source, on));
        })
    }
    fn remove_learn(&self, source: LearnSourceRow) -> Result<DocSnapshot, VizError> {
        self.learn_edit("remove_learn", |f| {
            f.maps.retain(|m| m.source != source);
            f.removed_learns.push(source);
        })
    }
    fn unlearn_target(&self, target: AutomationTargetRow) -> Result<DocSnapshot, VizError> {
        self.learn_edit("unlearn_target", |f| {
            f.maps.retain(|m| m.target != target);
            f.unlearn_targets.push(target);
        })
    }
    fn path(&self) -> Result<Option<String>, VizError> {
        Ok(self.st().saved_path.clone())
    }
    fn save(&self) -> Result<(), VizError> {
        let mut s = self.st();
        s.calls.push("save".into());
        if let Some(e) = s.save_error.clone() {
            return Err(e);
        }
        if s.saved_path.is_none() {
            return Err(VizError::Io {
                message: "use Save As".into(),
            });
        }
        s.snap.dirty = false;
        // The take lands at Stop: it is saved then too, as the core's.
        if s.rec.pass.is_some() {
            s.rec.save_after_pass = true;
        }
        Ok(())
    }
    fn save_as(&self, path: String) -> Result<(), VizError> {
        let mut s = self.st();
        s.calls.push(format!("save_as({path})"));
        let name = std::path::Path::new(&path)
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        s.saved_path = Some(path);
        s.snap.dirty = false;
        s.snap.title = name;
        Ok(())
    }
    fn snapshot(&self) -> Result<DocSnapshot, VizError> {
        {
            let mut s = self.st();
            if s.log_snapshots {
                s.calls.push("snapshot".into());
            }
        }
        Ok(self.snap())
    }
    fn undo(&self) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        if let Some(e) = s.step_error.clone() {
            return Err(e);
        }
        // As the core's: a recording's group undoes only its own steps,
        // and a loop range step cannot be one of them.
        if s.rec.pass.is_some() && s.snap.undo_label.as_deref() == Some("Set Loop Range") {
            return Err(VizError::Model {
                message: "invalid: nothing to undo".into(),
            });
        }
        s.calls.push("undo".into());
        // Like the core: undoing a loop range step puts the old range back.
        if s.snap.undo_label.as_deref() == Some("Set Loop Range")
            && let Some((seq, range)) = s.loop_undo.pop()
            && let Some(info) = s.infos.get_mut(&seq)
        {
            info.loop_range = range;
        }
        Ok(Self::command_result(&mut s))
    }
    fn redo(&self) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        if let Some(e) = s.step_error.clone() {
            return Err(e);
        }
        if s.rec.pass.is_some() && s.snap.redo_label.as_deref() == Some("Set Loop Range") {
            return Err(VizError::Model {
                message: "invalid: nothing to redo".into(),
            });
        }
        s.calls.push("redo".into());
        Ok(Self::command_result(&mut s))
    }
    fn transport(&self) -> Result<TransportState, VizError> {
        let s = self.st();
        match s.transport_error.clone() {
            Some(e) => Err(e),
            None => Ok(s.transport.clone()),
        }
    }
    fn play(&self, seq: u64) -> Result<(), VizError> {
        let mut s = self.st();
        Self::not_recording(&s)?;
        if let Some(e) = s.play_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("play({seq})"));
        s.transport.playing = true;
        s.transport.seq = Some(seq);
        Ok(())
    }
    fn play_from(&self, seq: u64, from: i64, to: Option<i64>) -> Result<(), VizError> {
        let mut s = self.st();
        Self::not_recording(&s)?;
        if let Some(e) = s.play_error.clone() {
            return Err(e);
        }
        s.plays_from.push((seq, from, to));
        s.calls.push(format!("play_from({seq},{from},{to:?})"));
        s.transport.playing = true;
        s.transport.seq = Some(seq);
        s.transport.tick = from;
        Ok(())
    }
    fn stop(&self) -> Result<(), VizError> {
        let mut s = self.st();
        s.calls.push("stop".into());
        // Stop while recording finishes the pass, as the core's.
        Self::land_pass(&mut s);
        s.transport.playing = false;
        s.transport.counting_in = false;
        Ok(())
    }
    fn locate(&self, tick: i64) -> Result<(), VizError> {
        let mut s = self.st();
        Self::not_recording(&s)?;
        if let Some(e) = s.locate_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("locate({tick})"));
        s.transport.tick = tick;
        Ok(())
    }
    fn close(&self) -> Result<(), VizError> {
        self.st().calls.push("close".into());
        Ok(())
    }
    fn has_unsaved_changes(&self) -> Result<bool, VizError> {
        let s = self.st();
        match s.unsaved.clone() {
            Some(r) => r,
            None => Ok(s.snap.dirty),
        }
    }
    fn idle(&self) -> Result<IdleNews, VizError> {
        let mut s = self.st();
        s.idle_calls += 1;
        let serviced = std::mem::take(&mut s.surfaces.on_idle);
        s.surfaces.events.extend(serviced);
        let n = s.idle_snapshot.take();
        if let Some(n) = &n {
            s.snap = n.clone();
        }
        Ok(IdleNews {
            snapshot: n,
            slots_changed: std::mem::take(&mut s.idle_slots_changed),
            media_changed: std::mem::take(&mut s.idle_media_changed),
            plugins_loading: Some(s.plugins_loading),
            params_changed: std::mem::take(&mut s.windows.idle_params_changed),
            editor_resize: std::mem::take(&mut s.windows.idle_editor_resize),
            problems: std::mem::take(&mut s.idle_problems),
            overviews_changed: std::mem::take(&mut s.waves.idle_overviews_changed),
        })
    }
    fn lanes(&self, seq: u64) -> Result<Vec<LaneRow>, VizError> {
        let mut s = self.st();
        s.lanes_reads += 1;
        Self::scripted(&mut s, "lanes")?;
        Ok(s.lanes.get(&seq).cloned().unwrap_or_default())
    }
    fn track_plays(&self) -> Result<Vec<TrackPlaysRow>, VizError> {
        let mut s = self.st();
        s.plays_reads += 1;
        Self::scripted(&mut s, "track_plays")?;
        let mut seqs: Vec<&u64> = s.lanes.keys().collect();
        seqs.sort();
        let row = |seq: u64, l: &LaneRow| {
            let own = l.midi_dest.filter(|_| l.audio_out.is_none());
            let content = s.plays.get(&l.id).into_iter().flatten().copied();
            let dests: BTreeSet<u64> = own.into_iter().chain(content).collect();
            TrackPlaysRow {
                seq,
                lane: l.id,
                hidden: l.hidden,
                paths: l.audio_out.into_iter().collect(),
                dests: dests.into_iter().collect(),
            }
        };
        let rows = seqs
            .into_iter()
            .flat_map(|q| s.lanes[q].iter().map(|l| row(*q, l)));
        Ok(rows.collect())
    }
    fn new_track(
        &self,
        seq: u64,
        kind: TrackKindRow,
        after: Option<u64>,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        s.calls.push(format!("new_track({seq},{kind:?},{after:?})"));
        let id = s.lanes.values().flatten().map(|l| l.id).max().unwrap_or(0) + 1;
        let mut row = lane_row(id, &format!("Track {id}"), false);
        row.kind = kind;
        let rows = s.lanes.entry(seq).or_default();
        let at = after
            .and_then(|a| rows.iter().position(|l| l.id == a))
            .map_or(rows.len(), |i| i + 1);
        rows.insert(at, row);
        Ok(Self::command_result(&mut s))
    }
    fn duplicate_track(&self, seq: u64, lane: u64) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        s.calls.push(format!("duplicate_track({seq},{lane})"));
        let id = s.lanes.values().flatten().map(|l| l.id).max().unwrap_or(0) + 1;
        if let Some(rows) = s.lanes.get_mut(&seq)
            && let Some(i) = rows.iter().position(|l| l.id == lane)
        {
            let mut copy = rows[i].clone();
            copy.id = id;
            copy.name = format!("{} copy", copy.name);
            rows.insert(i + 1, copy);
        }
        Ok(Self::command_result(&mut s))
    }
    fn new_sequence_from_template(
        &self,
        name: String,
        template: SequenceTemplate,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "new_sequence_from_template")?;
        s.calls.push(format!("new_sequence_from_template({name})"));
        s.templates.push((name, template));
        Ok(Self::command_result(&mut s))
    }
    fn make_mine_track(&self, seq: u64, lane: u64) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "make_mine_track")?;
        s.calls.push(format!("make_mine_track({seq},{lane})"));
        if let Some(l) = Self::lane_mut(&mut s, seq, lane) {
            l.co_producer = false;
        }
        Ok(Self::command_result(&mut s))
    }
    fn make_mine_strip(&self, strip: u64) -> Result<DocSnapshot, VizError> {
        self.mixer_edit(
            "make_mine_strip",
            format!("make_mine_strip({strip})"),
            |m| {
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                    s.co_producer = false;
                }
                Ok(())
            },
        )
    }
    fn edit(&self, cmd: EditCommand) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        if s.open_edit.is_some() {
            return Err(VizError::Busy {
                message: "Finish the open edit first.".into(),
            });
        }
        if let Some(e) = s.edit_error.clone() {
            return Err(e);
        }
        // As the core's: an input or arm change waits for Stop.
        if s.rec.pass.is_some() && vizdaw_ffi::edit::waits_for_recording(&cmd) {
            return Err(VizError::Busy {
                message: vizdaw_ffi::session::RECORDING_LANES.into(),
            });
        }
        // As the core's: the loop range waits for Stop, with its own words
        // (slice s88 preflight F8).
        if s.rec.pass.is_some() && vizdaw_ffi::edit::sets_loop_range(&cmd) {
            return Err(VizError::Busy {
                message: vizdaw_ffi::session::RECORDING_LOOP.into(),
            });
        }
        // Select and Modify, as the core's: templates by name, the last
        // modification for Modify Again.
        match &cmd {
            EditCommand::ModifyAgain if s.modify.last.is_none() => {
                return Err(VizError::Model {
                    message: crate::select_modify::model::NO_MODIFICATION.into(),
                });
            }
            EditCommand::SelectAndModify {
                modify: Some(m), ..
            } => s.modify.last = Some(m.clone()),
            EditCommand::Settings {
                edit: SettingsEdit::SaveTemplate { template },
            } => {
                s.modify
                    .templates
                    .insert(template.name.clone(), template.clone());
            }
            EditCommand::Settings {
                edit: SettingsEdit::DeleteTemplate { name },
            } => {
                s.modify.templates.remove(name);
            }
            _ => {}
        }
        s.calls.push("edit".into());
        // The core's undo names of the track input edits.
        let label = match &cmd {
            EditCommand::Lane {
                edit: LaneEdit::SetInput { .. },
            } => Some("Set Track Input"),
            EditCommand::Lane {
                edit: LaneEdit::SetMonitor { .. },
            } => Some("Set Track Monitor"),
            EditCommand::Lane {
                edit: LaneEdit::SetFxActsOn { .. },
            } => Some("Set MIDI Effects Mode"),
            EditCommand::Reference { edit } => Some(match edit {
                ReferenceEdit::Insert { .. } => "Insert Reference",
                ReferenceEdit::FromSelection { .. } => "Make Reference from Selection",
                ReferenceEdit::RePoint { .. } => "Re-point Reference",
                ReferenceEdit::MakePrivateCopy { .. } => "Make Private Copy",
                ReferenceEdit::Flatten { .. } => "Flatten Reference",
                ReferenceEdit::SetParams { .. } => "Set Reference Parameters",
            }),
            EditCommand::Sequence {
                edit: SequenceEdit::SetLoopRange { .. },
            } => Some("Set Loop Range"),
            _ => None,
        };
        // Like the core: marking a lane gives it (or takes away) its drum
        // layout.
        if let EditCommand::Drum {
            edit: DrumEdit::MarkLane { seq, lane, drum },
        } = &cmd
            && let Some(l) = Self::lane_mut(&mut s, *seq, *lane)
        {
            l.is_drum = *drum;
        }
        // As the core's: a chain that breaks the model's rules (more than
        // eight effects, a value out of range) is refused. It reached the
        // core, so the attempt is listed in `edits`; nothing applies.
        if let EditCommand::Lane {
            edit: LaneEdit::SetInputFx { chain, .. },
        } = &cmd
        {
            let model: Vec<core_model::input_fx::InputFx> = chain.iter().map(Into::into).collect();
            if let Err(e) = core_model::input_fx::check_chain(&model) {
                s.edits.push(cmd);
                return Err(e.into());
            }
        }
        if let EditCommand::Lane { edit } = &cmd {
            match edit {
                LaneEdit::SetMpe { seq, lane, mpe } => {
                    if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                        l.mpe = *mpe;
                    }
                }
                LaneEdit::SetInputFx { seq, lane, chain } => {
                    if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                        l.input_fx = chain.clone();
                    }
                }
                LaneEdit::SetFxActsOn { seq, lane, acts_on } => {
                    if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                        l.fx_acts_on = *acts_on;
                    }
                }
                LaneEdit::Rename { seq, lane, name } => {
                    if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                        l.name = name.clone();
                    }
                }
                LaneEdit::SetFlags {
                    seq,
                    lane,
                    mute,
                    solo,
                    arm,
                } => {
                    if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                        l.mute = mute.unwrap_or(l.mute);
                        l.solo = solo.unwrap_or(l.solo);
                        l.arm = arm.unwrap_or(l.arm);
                        // Arming a hidden track shows it, as in the core.
                        l.hidden &= *arm != Some(true);
                    }
                }
                LaneEdit::SetHidden { seq, lanes, hidden } => {
                    for lane in lanes {
                        if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                            l.hidden = *hidden;
                            l.arm &= !hidden;
                        }
                    }
                }
                LaneEdit::SetLocked { seq, lanes, locked } => {
                    for lane in lanes {
                        if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                            l.locked = *locked;
                            l.arm &= !locked;
                        }
                    }
                }
                LaneEdit::SetMonitor { seq, lane, monitor } => {
                    if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                        l.monitor = *monitor;
                    }
                }
                LaneEdit::SetInput { seq, lane, input } => {
                    if let Some(l) = Self::lane_mut(&mut s, *seq, *lane) {
                        l.input = input.clone();
                    }
                }
                LaneEdit::Remove { seq, lane } => {
                    if let Some(rows) = s.lanes.get_mut(seq) {
                        rows.retain(|l| l.id != *lane);
                    }
                    // Like the core: a removed lane leaves the selection.
                    s.selection
                        .lanes
                        .retain(|r| !(r.seq == *seq && r.lane == *lane));
                }
                _ => {}
            }
        }
        // As the core's: a replaced event takes its new row (keeping its
        // ID), so the next `lane_events` answers with it.
        if let EditCommand::Event {
            edit: vizdaw_ffi::edit::EventEdit::Replace { event, row },
        } = &cmd
            && let Some(e) = s
                .events
                .values_mut()
                .flat_map(|rows| rows.iter_mut())
                .find(|e| e.id == *event)
        {
            *e = EventRow {
                id: *event,
                // A region keeps its pattern when the row has none.
                pattern: row.pattern.clone().or(e.pattern.take()),
                ..row.clone()
            };
        }
        // As the core's: the tempo, meter and marker maps and the loop
        // range take the edit, so the next `sequence_info` answers with it.
        if let EditCommand::Sequence { edit } = &cmd {
            let seq = match edit {
                SequenceEdit::SetTempo { seq, .. }
                | SequenceEdit::SetMeter { seq, .. }
                | SequenceEdit::SetMarkers { seq, .. }
                | SequenceEdit::SetLoopRange { seq, .. } => Some(*seq),
                _ => None,
            };
            if let Some(seq) = seq
                && let Ok(mut info) = Self::info_of(&s, seq)
            {
                match edit {
                    SequenceEdit::SetTempo { tempo, .. } => info.tempo = tempo.clone(),
                    SequenceEdit::SetMeter { meter, .. } => info.meter = meter.clone(),
                    SequenceEdit::SetMarkers { markers, .. } => info.markers = markers.clone(),
                    SequenceEdit::SetLoopRange { range, .. } => {
                        s.loop_undo.push((seq, info.loop_range));
                        info.loop_range = *range;
                    }
                    _ => {}
                }
                s.infos.insert(seq, info);
            }
        }
        s.edits.push(cmd);
        Self::command_result(&mut s);
        if let Some(label) = label {
            s.snap.undo_label = Some(label.into());
        }
        Ok(s.snap.clone())
    }
    fn edit_filtered(
        &self,
        cmd: EditCommand,
        filter: Option<ViewFilterRow>,
    ) -> Result<DocSnapshot, VizError> {
        let snap = self.edit(cmd.clone())?;
        self.st().modify.filtered.push((cmd, filter));
        Ok(snap)
    }
    fn modify_templates(&self) -> Result<Vec<ModifyTemplateRow>, VizError> {
        let mut s = self.st();
        s.modify.template_reads += 1;
        if let Some(e) = s.modify.read_error.clone() {
            return Err(e);
        }
        Ok(s.modify.templates.values().cloned().collect())
    }
    fn last_modify(&self) -> Result<Option<ModifyRow>, VizError> {
        let mut s = self.st();
        s.modify.last_reads += 1;
        if let Some(e) = s.modify.read_error.clone() {
            return Err(e);
        }
        Ok(s.modify.last.clone())
    }
    fn set_lane_mute(&self, seq: u64, lane: u64, mute: bool) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        if let Some(e) = s.edit_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("set_lane_mute({seq},{lane},{mute})"));
        if let Some(l) = Self::lane_mut(&mut s, seq, lane) {
            l.mute = mute;
        }
        Ok(Self::command_result(&mut s))
    }
    fn selection(&self) -> Result<SelectionRow, VizError> {
        Ok(self.st().selection.clone())
    }
    fn set_selection(&self, mut sel: SelectionRow) -> Result<(), VizError> {
        let mut s = self.st();
        if let Some(e) = s.selection_error.clone() {
            return Err(e);
        }
        s.calls.push("set_selection".into());
        // Like the core: lanes that do not exist are dropped.
        let known = |s: &State, r: &LaneRef| {
            s.lanes
                .get(&r.seq)
                .is_some_and(|rows| rows.iter().any(|l| l.id == r.lane))
        };
        sel.lanes.retain(|r| known(&s, r));
        if let Some(keep) = &s.keep_selection {
            sel = keep(sel);
        }
        s.selection = sel;
        Ok(())
    }
    fn set_loop(&self, on: bool) -> Result<(), VizError> {
        let mut s = self.st();
        Self::not_recording(&s)?;
        if let Some(e) = s.loop_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("set_loop({on})"));
        s.looped = on;
        Ok(())
    }
    fn marker_step(&self, seq: u64, tick: i64, forward: bool) -> Result<Option<i64>, VizError> {
        let mut s = self.st();
        s.calls.push(format!("marker_step({seq},{tick},{forward})"));
        let ticks = s.marker_ticks.iter().copied();
        Ok(if forward {
            ticks.filter(|t| *t > tick).min()
        } else {
            ticks.filter(|t| *t < tick).max()
        })
    }
    fn transport_step_bar(&self, forward: bool) -> Result<i64, VizError> {
        let mut s = self.st();
        if let Some(e) = s.jump_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("transport_step_bar({forward})"));
        s.step_bars.push(forward);
        let to = (s.transport.tick + if forward { BAR } else { -BAR }).max(0);
        s.transport.tick = to;
        Ok(to)
    }
    fn transport_key_step(&self, forward: bool) -> Result<i64, VizError> {
        let mut s = self.st();
        if let Some(e) = s.jump_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("transport_key_step({forward})"));
        s.key_steps.push(forward);
        let to = (s.transport.tick + if forward { BAR } else { -BAR }).max(0);
        s.transport.tick = to;
        Ok(to)
    }
    fn transport_wind(&self, quarters: f64) -> Result<i64, VizError> {
        let mut s = self.st();
        s.wind_attempts += 1;
        if let Some(e) = s.jump_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("transport_wind({quarters})"));
        s.winds.push(quarters);
        let to = (s.transport.tick + (quarters * 15_360.0).round() as i64).max(0);
        s.transport.tick = to;
        Ok(to)
    }
    fn transport_hold_end(&self) -> Result<i64, VizError> {
        let mut s = self.st();
        s.calls.push("transport_hold_end".into());
        s.hold_ends += 1;
        Ok(s.transport.tick)
    }
    fn selection_span(&self, seq: u64) -> Result<Option<TickRange>, VizError> {
        let mut s = self.st();
        s.calls.push(format!("selection_span({seq})"));
        Ok(s.span)
    }
    fn sequence_info(&self, seq: u64) -> Result<SequenceInfo, VizError> {
        let mut s = self.st();
        s.info_reads += 1;
        Self::info_of(&s, seq)
    }
    fn regions(
        &self,
        seq: u64,
        lane: Option<u64>,
    ) -> Result<Vec<vizdaw_ffi::regions_read::RegionReadRow>, VizError> {
        let s = self.st();
        let bad = |message: String| VizError::Model { message };
        if !s.snap.sequences.iter().any(|q| q.id == seq) {
            return Err(bad(format!("state.get: `seq` {seq} names no sequence")));
        }
        if let Some(l) = lane
            && !s
                .lanes
                .get(&seq)
                .is_some_and(|ls| ls.iter().any(|r| r.id == l))
        {
            return Err(bad(format!(
                "state.get: `lane` {l} is not a track of sequence {seq}"
            )));
        }
        Ok(s.region_rows
            .get(&seq)
            .into_iter()
            .flatten()
            .filter(|r| lane.is_none_or(|l| r.lane == l))
            .cloned()
            .collect())
    }
    fn document_read(&self) -> Result<vizdaw_ffi::regions_read::DocumentReadRow, VizError> {
        Ok(vizdaw_ffi::regions_read::DocumentReadRow::default())
    }
    fn blocks(&self, seq: u64, lane: u64, rule: BlockRule) -> Result<Vec<BlockRow>, VizError> {
        let mut s = self.st();
        s.block_rules.push(rule);
        let scripted = s.blocks.get(&(seq, lane)).cloned().unwrap_or_default();
        let rows = s.events.get(&(seq, lane)).map_or(&[][..], Vec::as_slice);
        Ok(as_core_blocks(scripted, rows))
    }
    fn has_loose_events(&self, seq: u64) -> bool {
        // Scripted rows with no owner, of a kind a region may own.
        use EventKindRow as K;
        self.st().events.iter().any(|((s, _), rows)| {
            *s == seq
                && rows.iter().any(|r| {
                    r.region.is_none()
                        && !matches!(
                            r.kind,
                            K::Reference | K::AudioRegion | K::Automation | K::MidiRegion
                        )
                })
        })
    }
    fn loop_ghosts(&self, seq: u64, lane: u64, region: u64) -> Result<Vec<TickRange>, VizError> {
        // The scripted rows: a count repeats the window, an until-next loop
        // stops at the next MIDI region (none without one).
        let s = self.st();
        let rows = s.events.get(&(seq, lane)).map_or(&[][..], Vec::as_slice);
        let Some(r) = rows
            .iter()
            .find(|r| r.id == region && r.kind == EventKindRow::MidiRegion)
        else {
            return Err(VizError::Model {
                message: format!("event {region} is no MIDI region on that track"),
            });
        };
        let len = r.duration.max(1);
        let stop = match r.ref_loops {
            0 => rows
                .iter()
                .filter(|n| n.kind == EventKindRow::MidiRegion && n.tick > r.tick)
                .map(|n| n.tick)
                .min()
                .unwrap_or(r.tick + len),
            n => r.tick + len * i64::from(n),
        };
        let mut out = vec![];
        let mut at = r.tick + len;
        while at < stop {
            out.push(TickRange {
                start: at,
                end: (at + len).min(stop),
            });
            at += len;
        }
        Ok(out)
    }
    fn lane_events(&self, seq: u64, lane: u64) -> Result<LaneEvents, VizError> {
        let mut s = self.st();
        s.event_reads += 1;
        Self::scripted(&mut s, "lane_events")?;
        Ok(LaneEvents {
            seq,
            lane,
            rev: s.snap.version,
            events: s.events.get(&(seq, lane)).cloned().unwrap_or_default(),
        })
    }
    fn pattern(&self, region: u64) -> Result<Option<PatternRow>, VizError> {
        // Of the scripted rows.
        let s = self.st();
        let row = s.events.values().flatten().find(|r| r.id == region);
        row.map(|r| r.pattern.clone())
            .ok_or_else(|| VizError::Model {
                message: format!("no such event: {region}"),
            })
    }
    fn pattern_hits(&self, seq: u64, lane: u64) -> Result<Vec<PatternHitRow>, VizError> {
        // Of the scripted rows, worked out by the core.
        let mut s = self.st();
        s.pattern_reads += 1;
        Self::scripted(&mut s, "pattern_hits")?;
        let mut hits = Vec::new();
        for r in s.events.get(&(seq, lane)).into_iter().flatten() {
            if r.pattern.is_some() {
                let e = vizdaw_ffi::events::spec(r)?.with_id(core_model::ids::EventId(r.id));
                hits.extend(vizdaw_ffi::pattern::region_hits(&e));
            }
        }
        Ok(hits)
    }
    fn has_pattern(&self) -> bool {
        let s = self.st();
        s.events.values().flatten().any(|r| r.pattern.is_some())
    }
    fn pattern_read(&self, region: u64) -> Result<PatternReadRow, VizError> {
        self.st().calls.push(format!("pattern_read({region})"));
        Err(VizError::Model {
            message: "the fake reads no pattern".into(),
        })
    }
    fn markers(&self, _seq: u64) -> Result<Vec<MarkerRow>, VizError> {
        Ok(vec![])
    }
    fn destinations(&self) -> Result<Vec<DestRow>, VizError> {
        let mut s = self.st();
        s.dest_reads += 1;
        Self::scripted(&mut s, "destinations")?;
        Ok(s.dests.clone())
    }
    fn output_paths(&self) -> Result<Vec<OutputPathRow>, VizError> {
        let mut s = self.st();
        s.calls.push("output_paths".into());
        Self::scripted(&mut s, "output_paths")?;
        Ok(s.output_paths.clone())
    }
    fn begin_edit(&self, label: &str) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "begin_edit")?;
        if s.open_edit.is_some() {
            return Err(VizError::Model {
                message: "an edit is already open".into(),
            });
        }
        s.calls.push(format!("begin_edit({label})"));
        s.open_edit = Some(label.to_owned());
        s.gesture_applied = false;
        Ok(())
    }
    fn edit_gesture(&self, cmd: EditCommand) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        if let Err(e) = Self::scripted(&mut s, "edit_gesture") {
            // Logged: a drag's refused or busy move is part of its story.
            s.calls.push("edit_gesture refused".into());
            return Err(e);
        }
        if s.open_edit.is_none() {
            return Err(VizError::Model {
                message: "no edit is open".into(),
            });
        }
        s.calls.push("edit_gesture".into());
        s.gesture_edits.push(cmd);
        s.gesture_applied = true;
        Ok(Self::command_result(&mut s))
    }
    fn end_edit(&self) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "end_edit")?;
        s.calls.push("end_edit".into());
        let label = s.open_edit.take();
        if s.gesture_applied {
            s.gesture_applied = false;
            let mut snap = Self::command_result(&mut s);
            snap.undo_label = label;
            snap.redo_label = None;
            s.snap = snap.clone();
            return Ok(snap);
        }
        Self::sync_revs(&mut s);
        Ok(s.snap.clone())
    }
    fn abort_edit(&self) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "abort_edit")?;
        s.calls.push("abort_edit".into());
        s.open_edit = None;
        s.gesture_applied = false;
        Ok(Self::command_result(&mut s))
    }
    fn edit_all(&self, label: &str, cmds: Vec<EditCommand>) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "edit_all")?;
        if s.open_edit.is_some() {
            return Err(VizError::Busy {
                message: "Finish the open edit first.".into(),
            });
        }
        s.calls.push(format!("edit_all({label})"));
        s.edit_alls.push((label.to_owned(), cmds));
        Ok(Self::command_result(&mut s))
    }
    fn seconds_at(&self, seq: u64, ticks: Vec<i64>) -> Result<Vec<f64>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "seconds_at")?;
        s.calls.push(format!("seconds_at({seq})"));
        let per_second = s.transport.ticks_per_second;
        if let Some(map) = &s.rec.seconds_map {
            return Ok(ticks.into_iter().map(|t| map(t)).collect());
        }
        Ok(ticks.into_iter().map(|t| t as f64 / per_second).collect())
    }
    fn ticks_at(&self, seq: u64, seconds: Vec<f64>) -> Result<Vec<i64>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "ticks_at")?;
        s.calls.push(format!("ticks_at({seq})"));
        let per_second = s.transport.ticks_per_second;
        Ok(seconds
            .into_iter()
            .map(|x| (x * per_second).round() as i64)
            .collect())
    }
    fn ui_layout(&self) -> Result<Option<String>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "ui_layout")?;
        Ok(s.layout.clone())
    }
    fn audition(&self, dest: u64, pitch: u8, velocity: u16, on: bool) -> Result<bool, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "audition")?;
        if !s.audition_sent {
            return Ok(false);
        }
        s.auditions.push((
            (if on { "on" } else { "off" }).into(),
            pitch,
            dest,
            velocity,
        ));
        Ok(true)
    }
    fn set_ui_layout(&self, json: String) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_ui_layout")?;
        // Like the core: only JSON is held.
        if let Err(e) = serde_json::from_str::<serde_json::Value>(&json) {
            return Err(VizError::Model {
                message: format!("the layout is not JSON: {e}"),
            });
        }
        s.calls.push("set_ui_layout".into());
        s.layout = Some(json);
        Ok(())
    }
    fn automation_preview(
        &self,
        _target: AutomationTargetRow,
    ) -> Result<Vec<PreviewPointRow>, VizError> {
        let mut s = self.st();
        s.calls.push("automation_preview".into());
        Self::scripted(&mut s, "automation_preview")?;
        Ok(s.preview_rows.clone())
    }
    fn drum_lanes(&self, seq: u64) -> Result<Vec<DrumLaneRow>, VizError> {
        let mut s = self.st();
        s.drums.reads += 1;
        s.calls.push("drum_lanes".into());
        Self::scripted(&mut s, "drum_lanes")?;
        Ok(s.drums.lanes.get(&seq).cloned().unwrap_or_default())
    }
    fn set_return_latency(&self, dest: u64, ms: f32) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_return_latency")?;
        s.calls.push(format!("set_return_latency({dest},{ms})"));
        s.destinations.latencies.push((dest, ms));
        if let Some(d) = s.dests.iter_mut().find(|d| d.id == dest) {
            d.return_latency_ms = ms;
        }
        Ok(Self::command_result(&mut s))
    }
    fn add_midi_destination(
        &self,
        name: String,
        port: String,
        channel: u8,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "add_midi_destination")?;
        s.calls
            .push(format!("add_midi_destination({name},{port},{channel})"));
        let id = s.dests.iter().map(|d| d.id).max().map_or(1, |m| m + 1);
        s.dests.push(DestRow {
            external: true,
            channel: Some(channel),
            port: Some(port.clone()),
            ..dest_row(id, &name)
        });
        s.destinations.added.push((name, port, channel));
        Ok(Self::command_result(&mut s))
    }
    fn edit_midi_destination(
        &self,
        dest: u64,
        name: String,
        port: String,
        channel: u8,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "edit_midi_destination")?;
        s.calls.push(format!(
            "edit_midi_destination({dest},{name},{port},{channel})"
        ));
        if let Some(d) = s.dests.iter_mut().find(|d| d.id == dest) {
            d.name = name.clone();
            d.port = Some(port.clone());
            d.channel = Some(channel);
        }
        s.destinations.edited.push((dest, name, port, channel));
        Ok(Self::command_result(&mut s))
    }
    fn measure_return(&self, dest: u64) -> Result<vizdaw_ffi::synth::MeasureRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "measure_return")?;
        s.calls.push(format!("measure_return({dest})"));
        s.destinations.measures.push(dest);
        let (ms, onsets) = (s.destinations.measured_ms, s.destinations.onsets);
        if let Some(d) = s.dests.iter_mut().find(|d| d.id == dest) {
            d.return_latency_ms = ms;
        }
        Ok(vizdaw_ffi::synth::MeasureRow {
            return_latency_ms: ms,
            onsets,
            snapshot: Self::command_result(&mut s),
        })
    }
    fn mixer(&self) -> Result<MixerSnapshot, VizError> {
        let mut s = self.st();
        s.mixer_reads += 1;
        Self::scripted(&mut s, "mixer")?;
        Ok(s.mixer.clone())
    }
    fn levels(&self) -> Result<MixerLevels, VizError> {
        let mut s = self.st();
        s.levels_reads += 1;
        Self::scripted(&mut s, "levels")?;
        Ok(s.levels.clone())
    }
    fn loudness(&self) -> Result<LiveLoudnessRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "loudness")?;
        Ok(s.loudness)
    }
    fn reset_loudness(&self) -> Result<(), VizError> {
        let mut s = self.st();
        s.loudness_resets += 1;
        Self::scripted(&mut s, "reset_loudness")?;
        s.loudness = LiveLoudnessRow::default();
        Ok(())
    }
    fn gesture(&self, target: AutomationTargetRow, phase: GesturePhaseRow) -> Result<(), VizError> {
        self.take_gesture(target, phase, GestureHolderRow::Mouse, false)
    }
    fn gesture_as(
        &self,
        target: AutomationTargetRow,
        phase: GesturePhaseRow,
        holder: GestureHolderRow,
        alone: bool,
    ) -> Result<(), VizError> {
        self.take_gesture(target, phase, holder, alone)
    }
    fn automation_state(&self) -> Result<AutomationStateRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "automation_state")?;
        Ok(s.automation.clone())
    }
    fn set_automation_mode(
        &self,
        strips: Vec<u64>,
        mode: AutomationModeRow,
    ) -> Result<DocSnapshot, VizError> {
        self.st().mode_calls.push((strips.clone(), mode));
        let logged = format!("set_automation_mode({strips:?},{mode:?})");
        self.mixer_edit("set_automation_mode", logged, |m| {
            for s in m.strips.iter_mut().filter(|s| strips.contains(&s.id)) {
                s.automation = mode;
            }
            Ok(())
        })
    }
    fn heard_values(
        &self,
        targets: Vec<AutomationTargetRow>,
    ) -> Result<Vec<Option<f64>>, VizError> {
        let mut s = self.st();
        s.heard_calls.push(targets.clone());
        Self::scripted(&mut s, "heard_values")?;
        if targets.len() > 4096 {
            return Err(VizError::Model {
                message: "at most 4096 targets".into(),
            });
        }
        let playing = s.transport.playing;
        Ok(targets
            .iter()
            .map(|t| s.heard.get(t).copied().filter(|_| playing))
            .collect())
    }
    fn run_mixer(&self, id: &str, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        self.st().run_mixers.push((id.to_owned(), args.clone()));
        if id != "track.new_plugin_instrument" {
            return self.mixer_edit("run_mixer", format!("run_mixer({id})"), |_| Ok(()));
        }
        // As the core's: an instrument track "Inst N" in `seq`, below
        // `after` (else at the end).
        let int = |name: &str| {
            args.iter().find_map(|a| match &a.value {
                vizdaw_ffi::control::ControlValue::Int { value } if a.name == name => {
                    u64::try_from(*value).ok()
                }
                _ => None,
            })
        };
        let mut s = self.st();
        Self::scripted(&mut s, "run_mixer")?;
        s.calls.push(format!("run_mixer({id})"));
        let Some(seq) = int("seq") else {
            return Err(VizError::Model {
                message: "track.new_plugin_instrument: `seq` is a sequence ID".into(),
            });
        };
        let lane = s.lanes.values().flatten().map(|l| l.id).max().unwrap_or(0) + 1;
        let rows = s.lanes.entry(seq).or_default();
        let mut row = lane_row(lane, &format!("Inst {}", rows.len() + 1), false);
        row.kind = TrackKindRow::Instrument;
        let at = int("after")
            .and_then(|a| rows.iter().position(|l| l.id == a))
            .map_or(rows.len(), |i| i + 1);
        rows.insert(at, row);
        let snap = Self::command_result(&mut s);
        s.mixer.version = snap.version;
        Ok(snap)
    }
    fn add_bus(&self, name: &str) -> Result<DocSnapshot, VizError> {
        let name = name.to_owned();
        self.mixer_edit("add_bus", format!("add_bus({name})"), |m| {
            add_bus_strip(m, &name);
            Ok(())
        })
    }
    fn new_bus_from(&self, strip: u64, name: &str) -> Result<DocSnapshot, VizError> {
        let name = name.to_owned();
        self.mixer_edit(
            "new_bus_from",
            format!("new_bus_from({strip},{name})"),
            |m| {
                let bus = add_bus_strip(m, &name);
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                    s.sends.push(vizdaw_ffi::mixer::SendRow {
                        target: bus,
                        level_db: 0.0,
                        pre_fader: false,
                        enabled: true,
                    });
                }
                Ok(())
            },
        )
    }
    fn remove_bus(&self, strip: u64) -> Result<DocSnapshot, VizError> {
        self.mixer_edit("remove_bus", format!("remove_bus({strip})"), |m| {
            m.strips.retain(|s| s.id != strip);
            m.buses.retain(|b| b.id != strip);
            for s in &mut m.strips {
                if s.output == Some(strip) {
                    s.output = None;
                }
            }
            Ok(())
        })
    }
    fn rename_strip(&self, strip: u64, name: &str) -> Result<DocSnapshot, VizError> {
        let name = name.to_owned();
        self.mixer_edit(
            "rename_strip",
            format!("rename_strip({strip},{name})"),
            |m| {
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                    s.name = name.clone();
                }
                if let Some(b) = m.buses.iter_mut().find(|b| b.id == strip) {
                    b.name = name;
                }
                Ok(())
            },
        )
    }
    fn set_output(&self, strip: u64, bus: Option<u64>) -> Result<DocSnapshot, VizError> {
        self.mixer_edit("set_output", format!("set_output({strip},{bus:?})"), |m| {
            if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                s.output = bus;
            }
            Ok(())
        })
    }
    fn add_send(&self, strip: u64, target: u64) -> Result<DocSnapshot, VizError> {
        self.mixer_edit("add_send", format!("add_send({strip},{target})"), |m| {
            if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                s.sends.push(vizdaw_ffi::mixer::SendRow {
                    target,
                    level_db: 0.0,
                    pre_fader: false,
                    enabled: true,
                });
            }
            Ok(())
        })
    }
    fn edit_send(
        &self,
        strip: u64,
        index: u32,
        send: vizdaw_ffi::mixer::SendRow,
    ) -> Result<DocSnapshot, VizError> {
        let logged = format!(
            "edit_send({strip},{index},{},{:?},{},{})",
            send.target, send.level_db, send.pre_fader, send.enabled
        );
        self.mixer_edit("edit_send", logged, |m| {
            if let Some(x) = m
                .strips
                .iter_mut()
                .find(|s| s.id == strip)
                .and_then(|s| s.sends.get_mut(index as usize))
            {
                *x = send;
            }
            Ok(())
        })
    }
    fn remove_send(&self, strip: u64, index: u32) -> Result<DocSnapshot, VizError> {
        self.mixer_edit(
            "remove_send",
            format!("remove_send({strip},{index})"),
            |m| {
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip)
                    && (index as usize) < s.sends.len()
                {
                    s.sends.remove(index as usize);
                }
                Ok(())
            },
        )
    }
    fn set_strip_colour(
        &self,
        strip: u64,
        colour: Option<SwatchRow>,
    ) -> Result<DocSnapshot, VizError> {
        self.mixer_edit(
            "set_strip_colour",
            format!("set_strip_colour({strip},{colour:?})"),
            |m| {
                if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                    s.colour = colour;
                }
                Ok(())
            },
        )
    }
    fn release_channel_touches(&self) -> Result<u32, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "release_channel_touches")?;
        s.calls.push("release_channel_touches".into());
        Ok(s.channel_touches)
    }
    fn set_surface_selection(&self, strips: Vec<u64>) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_surface_selection")?;
        s.surface_selections.push(strips);
        Ok(())
    }
    fn set_surface_mixer(&self, first: Option<u64>) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_surface_mixer")?;
        s.surface_mixers.push(first);
        Ok(())
    }
    fn add_insert(
        &self,
        strip: u64,
        index: Option<u32>,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "add_insert")?;
        s.calls
            .push(format!("add_insert({strip},{index:?},{})", plugin.id));
        s.add_inserts.push((strip, index, plugin.clone()));
        // A new slot id past every one the mixer has.
        let id = slots_mut(&mut s.mixer).map(|x| x.id).max().unwrap_or(0) + 1000;
        if let Some(st) = s.mixer.strips.iter_mut().find(|x| x.id == strip) {
            let at = index.map_or(st.inserts.len(), |i| (i as usize).min(st.inserts.len()));
            st.inserts.insert(
                at,
                SlotRow {
                    plugin,
                    ..slot_row(id, "Insert")
                },
            );
        }
        let snap = Self::command_result(&mut s);
        s.mixer.version = snap.version;
        Ok(snap)
    }
    fn add_plugin_instrument(
        &self,
        name: String,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "add_plugin_instrument")?;
        s.calls
            .push(format!("add_plugin_instrument({name},{})", plugin.id));
        s.plugin_instruments.push((name, plugin));
        let snap = Self::command_result(&mut s);
        s.mixer.version = snap.version;
        Ok(snap)
    }
    fn set_destination_plugin(
        &self,
        dest: u64,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_destination_plugin")?;
        s.calls
            .push(format!("set_destination_plugin({dest},{})", plugin.id));
        s.destination_plugins.push((dest, plugin.clone()));
        // Like the core (Swift `FakeSession.setDestinationPlugin`): the
        // destination plays it, keeping a name the user gave it, and its
        // strip (or the Built-in Synth's) and tracks show it at once; the
        // new instrument's slot is 900 + `dest`.
        if let Some(i) = s.dests.iter().position(|d| d.id == dest) {
            let old = s.dests[i].clone();
            let default_name = old.plugin.as_ref().map_or("Built-in Synth", |p| &p.name);
            let follows = old.name == default_name;
            s.dests[i].plugin = Some(plugin.clone());
            if follows {
                s.dests[i].name = plugin.name.clone();
            }
            let name = s.dests[i].name.clone();
            let was_synth = old.plugin.is_none() && !old.external;
            if let Some(st) = s.mixer.strips.iter_mut().find(|x| {
                x.kind == StripKindRow::Instrument { dest }
                    || (x.kind == StripKindRow::BuiltinSynth && was_synth)
            }) {
                if follows {
                    st.name = name.clone();
                }
                st.kind = StripKindRow::Instrument { dest };
                st.kind_label = name.clone();
                st.instrument = Some(SlotRow {
                    plugin,
                    instrument: true,
                    ..slot_row(900 + dest, &name)
                });
            }
            for rows in s.lanes.values_mut() {
                for l in rows.iter_mut().filter(|l| l.midi_dest == Some(dest)) {
                    l.destination = Some(name.clone());
                }
            }
        }
        let snap = Self::command_result(&mut s);
        s.mixer.version = snap.version;
        Ok(snap)
    }
    fn remove_insert(&self, slot: u64) -> Result<DocSnapshot, VizError> {
        self.mixer_edit("remove_insert", format!("remove_insert({slot})"), |m| {
            for s in &mut m.strips {
                s.inserts.retain(|x| x.id != slot);
            }
            Ok(())
        })
    }
    fn move_insert(&self, slot: u64, strip: u64, index: u32) -> Result<DocSnapshot, VizError> {
        self.mixer_edit(
            "move_insert",
            format!("move_insert({slot},{strip},{index})"),
            |m| {
                let mut moved = None;
                for s in &mut m.strips {
                    if let Some(at) = s.inserts.iter().position(|x| x.id == slot) {
                        moved = Some(s.inserts.remove(at));
                    }
                }
                if let (Some(x), Some(s)) = (moved, m.strips.iter_mut().find(|s| s.id == strip)) {
                    let at = (index as usize).min(s.inserts.len());
                    s.inserts.insert(at, x);
                }
                Ok(())
            },
        )
    }
    fn set_bypass(&self, slot: u64, bypass: bool) -> Result<DocSnapshot, VizError> {
        self.mixer_edit("set_bypass", format!("set_bypass({slot},{bypass})"), |m| {
            for x in slots_mut(m) {
                if x.id == slot {
                    x.bypass = bypass;
                }
            }
            Ok(())
        })
    }
    fn set_sidechain(&self, slot: u64, source: Option<u64>) -> Result<DocSnapshot, VizError> {
        self.mixer_edit(
            "set_sidechain",
            format!("set_sidechain({slot},{source:?})"),
            |m| {
                for x in slots_mut(m) {
                    if x.id == slot {
                        x.sidechain = source;
                    }
                }
                Ok(())
            },
        )
    }
    fn set_eq(&self, strip: u64, plugin: Option<PluginRefRow>) -> Result<DocSnapshot, VizError> {
        let name = plugin.as_ref().map(|p| p.id.clone());
        self.mixer_edit("set_eq", format!("set_eq({strip},{name:?})"), |m| {
            if let Some(s) = m.strips.iter_mut().find(|s| s.id == strip) {
                s.eq = plugin.map(|p| SlotRow {
                    plugin: p,
                    ..slot_row(900 + strip, "EQ")
                });
            }
            Ok(())
        })
    }
    fn load_plugins(&self, slots: Vec<u64>) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "load_plugins")?;
        s.calls.push(format!("load_plugins({slots:?})"));
        s.held.retain(|h| !slots.contains(h));
        s.loaded.push(slots);
        Ok(())
    }
    fn held_slots(&self) -> Result<Vec<u64>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "held_slots")?;
        Ok(s.held.clone())
    }
    fn set_midi_mix(&self, dest: u64, mix: MidiMixRow) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_midi_mix")?;
        s.calls.push(format!("set_midi_mix({dest})"));
        s.midi_mixes.push((dest, mix.clone()));
        if let Some(d) = s.dests.iter_mut().find(|d| d.id == dest) {
            d.midi_mix = mix;
        }
        Ok(Self::command_result(&mut s))
    }
    fn set_destination_mpe(
        &self,
        dest: u64,
        mpe: Option<vizdaw_ffi::mpe::MpeRow>,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_destination_mpe")?;
        let shown = match mpe {
            None => "None".to_owned(),
            Some(m) => format!("Some({:?},{},{})", m.zone, m.members, m.bend_range),
        };
        s.calls.push(format!("set_destination_mpe({dest},{shown})"));
        if let Some(d) = s.dests.iter_mut().find(|d| d.id == dest) {
            d.mpe = mpe;
        }
        Ok(Self::command_result(&mut s))
    }
    fn track_synth(
        &self,
        seq: u64,
        lane: u64,
        first: u16,
        stereo: bool,
        arm_midi: bool,
        mute_after: bool,
    ) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "track_synth")?;
        // As the core's `check_idle`: not with an edit open.
        if s.open_edit.is_some() {
            return Err(VizError::Busy {
                message: "Finish the open edit first.".into(),
            });
        }
        s.calls.push(format!(
            "track_synth({seq},{lane},{first},{stereo},{arm_midi},{mute_after})"
        ));
        s.track_synth_calls
            .push((seq, lane, first, stereo, arm_midi, mute_after));
        Ok(Self::command_result(&mut s))
    }
    fn preview_midi_mix(
        &self,
        dest: u64,
        volume: Option<u8>,
        pan: Option<u8>,
    ) -> Result<bool, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "preview_midi_mix")?;
        s.midi_previews.push((dest, volume, pan));
        Ok(true)
    }
    fn media(&self) -> Result<Vec<MediaRow>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "media")?;
        Ok(s.files.media.clone())
    }
    fn recheck_media(&self) -> Result<bool, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "recheck_media")?;
        s.calls.push("recheck_media".into());
        Ok(std::mem::take(&mut s.files.recheck))
    }
    fn project_info(&self) -> Result<ProjectInfoRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "project_info")?;
        Ok(s.files
            .project_info
            .clone()
            .unwrap_or_else(default_project_info))
    }
    fn set_project_format(&self, format: ProjectFormatRow) -> Result<u64, VizError> {
        self.start_job(
            "set_project_format",
            format!(
                "set_project_format({},{:?})",
                format.sample_rate, format.depth
            ),
            JobKindRow::Format,
            JobRequest::Format(format),
        )
    }
    fn convert_media(&self) -> Result<u64, VizError> {
        self.start_job(
            "convert_media",
            "convert_media".into(),
            JobKindRow::Convert,
            JobRequest::Convert,
        )
    }
    fn convert_media_item(&self, media: u64) -> Result<u64, VizError> {
        self.start_job(
            "convert_media_item",
            format!("convert_media_item {media}"),
            JobKindRow::Convert,
            JobRequest::Convert,
        )
    }
    fn import_audio(
        &self,
        paths: Vec<String>,
        target: Option<ImportTargetRow>,
    ) -> Result<u64, VizError> {
        self.start_job(
            "import_audio",
            format!("import_audio({paths:?})"),
            JobKindRow::Import,
            JobRequest::Import { paths, target },
        )
    }
    fn job(&self, id: u64) -> Result<JobRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "job")?;
        if let Some(j) = s.external.jobs.get(&id) {
            return Ok(j.clone());
        }
        let row = Self::poll(&mut s.files, id)?;
        let just_ended = Self::job_mut(&mut s.files, id)
            .is_ok_and(|j| j.polls == j.script.steps.len() + 1 && !j.cancelled);
        if row.state == JobStateRow::Done && just_ended {
            Self::landed(&mut s.files, id);
        }
        Ok(row)
    }
    fn cancel_job(&self, id: u64) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "cancel_job")?;
        s.calls.push(format!("cancel_job({id})"));
        s.files.cancelled.push(id);
        // Like the core: a job that ended stays as it ended.
        if let Ok(j) = Self::job_mut(&mut s.files, id)
            && j.polls <= j.script.steps.len()
        {
            j.cancelled = true;
        }
        Ok(())
    }
    fn relink_media(&self, media: u64, path: String) -> Result<u64, VizError> {
        self.start_job(
            "relink_media",
            format!("relink_media({media},{path})"),
            JobKindRow::Relink,
            JobRequest::Relink { media, path },
        )
    }
    fn search_media(&self, folder: String) -> Result<u64, VizError> {
        self.start_job(
            "search_media",
            format!("search_media({folder})"),
            JobKindRow::Relink,
            JobRequest::Search(folder),
        )
    }
    fn bounce(&self, req: BounceRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "bounce",
            format!("bounce({:?})", req.path),
            JobKindRow::Bounce,
            JobRequest::Bounce(req),
        )
    }
    fn bounce_check(&self, req: BounceRequestRow) -> Result<BounceCheckRow, VizError> {
        let mut s = self.st();
        s.files.bounce_checks.push(req);
        Self::read(&mut s, "bounce_check")?;
        Ok(s.files.bounce_check.clone().unwrap_or(BounceCheckRow {
            external_lanes: 0,
            frames: 0,
            files: vec![],
            warning: None,
        }))
    }
    fn bounce_result(&self, job: u64) -> Result<Option<BounceResultRow>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "bounce_result")?;
        let j = Self::job_mut(&mut s.files, job)?;
        let ended = j.polls > j.script.steps.len() && !j.cancelled;
        Ok(match &j.script.end {
            JobEnd::Done { bounce, .. } if ended => bounce.clone(),
            _ => None,
        })
    }
    fn midi_file_info(&self, path: String) -> Result<MidiFileInfoRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "midi_file_info")?;
        s.files
            .midi_info
            .get(&path)
            .cloned()
            .ok_or_else(|| VizError::Io {
                message: format!("{path} could not be read"),
            })
    }
    fn import_midi(&self, req: MidiImportRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "import_midi",
            format!("import_midi({})", req.path),
            JobKindRow::ImportMidi,
            JobRequest::ImportMidi(req),
        )
    }
    fn export_midi(&self, req: SmfExportRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "export_midi",
            format!("export_midi({})", req.path),
            JobKindRow::ExportMidi,
            JobRequest::ExportMidi(req),
        )
    }
    fn export_midi_check(&self, req: SmfExportRequestRow) -> Result<ReportRow, VizError> {
        self.st().files.smf_checks.push(req);
        self.check_report("export_midi_check")
    }
    fn export_midi_clip(&self, req: ClipExportRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "export_midi_clip",
            format!("export_midi_clip({})", req.path),
            JobKindRow::ExportMidi,
            JobRequest::ExportMidiClip(req),
        )
    }
    fn export_midi_clip_check(&self, req: ClipExportRequestRow) -> Result<ReportRow, VizError> {
        self.st().files.clip_checks.push(req);
        self.check_report("export_midi_clip_check")
    }
    fn export_midi_clip_names(&self, req: ClipExportRequestRow) -> Result<ClipNamesRow, VizError> {
        let mut s = self.st();
        s.files.clip_name_requests.push(req);
        Self::read(&mut s, "export_midi_clip_names")?;
        Ok(s.files.clip_names.clone().unwrap_or(ClipNamesRow {
            names: vec![],
            taken: vec![],
        }))
    }
    fn export_for_daw(&self, req: ForDawRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "export_for_daw",
            format!("export_for_daw({})", req.path),
            JobKindRow::ExportProject,
            JobRequest::ForDaw(req),
        )
    }
    fn export_for_daw_check(&self, req: ForDawRequestRow) -> Result<ForDawCheckRow, VizError> {
        let mut s = self.st();
        s.files.for_daw_checks.push(req);
        Self::read(&mut s, "export_for_daw_check")?;
        s.files
            .for_daw_check
            .clone()
            .ok_or_else(|| VizError::Model {
                message: "export_for_daw_check is not scripted".into(),
            })
    }
    fn export_dawproject(&self, req: DawprojectExportRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "export_dawproject",
            format!("export_dawproject({})", req.path),
            JobKindRow::ExportDawproject,
            JobRequest::ExportDawproject(req),
        )
    }
    fn export_dawproject_check(
        &self,
        req: DawprojectExportRequestRow,
    ) -> Result<ReportRow, VizError> {
        self.st().files.dawproject_checks.push(req);
        self.check_report("export_dawproject_check")
    }
    fn import_dawproject(&self, req: DawprojectImportRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "import_dawproject",
            format!("import_dawproject({})", req.path),
            JobKindRow::ImportProject,
            JobRequest::ImportDawproject(req),
        )
    }
    fn dawproject_name(&self, seq: u64) -> Result<String, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "dawproject_name")?;
        Ok(format!("{}.dawproject", Self::song_name(&s, seq)?))
    }
    fn dawproject_snapshots(&self) -> Result<Vec<SnapshotRow>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "dawproject_snapshots")?;
        Ok(s.files.snapshots.clone())
    }
    fn merge_dawproject(&self, req: DawprojectMergeRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "merge_dawproject",
            format!("merge_dawproject({},{:?})", req.path, req.step),
            JobKindRow::MergeDawproject,
            JobRequest::MergeDawproject(req),
        )
    }
    fn confirm_merge(&self, job: u64) -> Result<ReportRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "confirm_merge")?;
        Self::held_merge(&mut s.files, job)?.merge_closed = true;
        s.calls.push(format!("confirm_merge({job})"));
        let report = s.files.merge_report.clone().unwrap_or_else(empty_report);
        s.files.interchange_report = Some(report.clone());
        Self::command_result(&mut s);
        Ok(report)
    }
    fn cancel_merge(&self, job: u64) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "cancel_merge")?;
        Self::held_merge(&mut s.files, job)?.merge_closed = true;
        s.calls.push(format!("cancel_merge({job})"));
        Ok(())
    }
    fn export_aaf(&self, req: AafExportRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "export_aaf",
            format!("export_aaf({})", req.path),
            JobKindRow::ExportAaf,
            JobRequest::ExportAaf(req),
        )
    }
    fn export_aaf_check(&self, req: AafExportRequestRow) -> Result<ReportRow, VizError> {
        self.st().files.aaf_checks.push(req);
        self.check_report("export_aaf_check")
    }
    fn import_aaf(&self, req: AafImportRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "import_aaf",
            format!("import_aaf({})", req.path),
            JobKindRow::ImportAaf,
            JobRequest::ImportAaf(req),
        )
    }
    fn import_stems(&self, req: StemsImportRequestRow) -> Result<u64, VizError> {
        self.start_job(
            "import_stems",
            format!("import_stems({})", req.path),
            JobKindRow::ImportStems,
            JobRequest::ImportStems(req),
        )
    }
    fn aaf_folder_name(&self, seq: u64) -> Result<String, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "aaf_folder_name")?;
        Ok(format!("{} AAF", Self::song_name(&s, seq)?))
    }
    fn interchange_report(&self) -> Result<Option<ReportRow>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "interchange_report")?;
        Ok(s.files.interchange_report.clone())
    }
    fn song_info(&self) -> Result<SongInfoRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "song_info")?;
        Ok(s.files.song_info.clone())
    }
    fn set_song_info(&self, info: SongInfoRow) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "set_song_info")?;
        s.calls.push("set_song_info".into());
        s.files.song_info = info;
        Ok(Self::command_result(&mut s))
    }
    fn recovered_files(&self) -> Result<Vec<RecoveredFileRow>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "recovered_files")?;
        Ok(s.files.recovered.clone())
    }
    fn recover_recordings(&self, import: bool) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "recover_recordings")?;
        if s.files.recovered.is_empty() {
            return Err(VizError::Model {
                message: "there are no recovered recordings".into(),
            });
        }
        s.calls.push(format!("recover_recordings({import})"));
        s.files.recovered.clear();
        Ok(Self::command_result(&mut s))
    }
    fn co_producer_copies_size(&self) -> Result<CopiesSizeRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "co_producer_copies_size")?;
        Ok(s.files
            .copies
            .clone()
            .unwrap_or(CopiesSizeRow { count: 0, bytes: 0 }))
    }
    fn project_id(&self) -> Result<Option<String>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "project_id")?;
        Ok(s.files.project_id.clone())
    }
    fn has_snapshot(&self, export_id: String) -> Result<bool, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "has_snapshot")?;
        Ok(s.files.snapshot_ids.contains(&export_id))
    }
    fn record(&self, seq: u64, spec: RecordSpecRow) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "record")?;
        if s.rec.pass.is_some() {
            return Err(VizError::Busy {
                message: "A recording is already running.".into(),
            });
        }
        if s.open_edit.is_some() {
            return Err(VizError::Busy {
                message: "Finish the open edit first.".into(),
            });
        }
        let lanes: Vec<RecordLaneRow> = s
            .lanes
            .get(&seq)
            .into_iter()
            .flatten()
            .filter(|l| l.arm)
            .filter_map(|l| {
                let audio = matches!(l.input.as_ref()?, LaneInputRow::Audio { .. });
                Some(RecordLaneRow {
                    lane: l.id,
                    audio,
                    path: audio.then(|| format!("Media/Recorded/Take {}.caf", l.id)),
                    clipped: 0,
                    peak: 0.0,
                    return_frames: 0,
                })
            })
            .collect();
        if lanes.is_empty() {
            return Err(VizError::Model {
                message: "arm a track that has an input to record".into(),
            });
        }
        s.calls.push(format!("record({seq})"));
        let counting = spec.count_in_bars > 0;
        let at = s.transport.tick;
        s.rec.fates.clear();
        s.rec.pass = Some(RecordStateRow {
            recording: true,
            seq: Some(seq),
            spec: Some(spec),
            pass: u32::from(!counting),
            lanes,
            pass_start_tick: (!counting).then_some(at),
            range_start_tick: at,
            ..Self::idle_record()
        });
        s.transport.seq = Some(seq);
        s.transport.counting_in = counting;
        s.transport.playing = !counting;
        Ok(())
    }
    fn keep_pass(&self) -> Result<(), VizError> {
        self.press_pass("keep_pass", true)
    }
    fn discard_pass(&self) -> Result<(), VizError> {
        self.press_pass("discard_pass", false)
    }
    fn record_state(&self) -> Result<RecordStateRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "record_state")?;
        let mut row = match &s.rec.pass {
            Some(r) => {
                let mut r = r.clone();
                let count = |v: bool| s.rec.fates.iter().filter(|f| **f == Some(v)).count();
                r.kept = u32::try_from(count(true)).unwrap_or(u32::MAX);
                r.discarded = u32::try_from(count(false)).unwrap_or(u32::MAX);
                r
            }
            None => Self::idle_record(),
        };
        row.free_bytes = s.rec.free_bytes;
        row.recovered_files = s.files.recovered.clone();
        row.recovered = row.recovered_files.iter().map(|r| r.path.clone()).collect();
        Ok(row)
    }
    fn recording_waveform(
        &self,
        lane: u64,
        from: u64,
        to: u64,
        columns: u32,
    ) -> Result<OverviewRows, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "recording_waveform")?;
        let bad = |m: String| VizError::Model { message: m };
        vizdaw_ffi::overviews::check_columns(columns)?;
        if from >= to {
            return Err(bad("from_file_frame must be before to_file_frame".into()));
        }
        let r = s
            .rec
            .pass
            .as_ref()
            .ok_or_else(|| bad("nothing is recording".into()))?;
        if !r.lanes.iter().any(|l| l.lane == lane && l.audio) {
            return Err(bad(format!("track {lane} records no audio in this pass")));
        }
        s.rec.waveform_asks.push((lane, from, to, columns));
        Ok(s.rec.waveform.clone().unwrap_or_else(|| OverviewRows {
            state: OverviewStateRow::Ready,
            channels: 1,
            columns,
            min: vec![0.0; columns as usize],
            max: vec![0.0; columns as usize],
        }))
    }
    fn region_waveform(
        &self,
        event: u64,
        from_tick: i64,
        to_tick: i64,
        columns: u32,
    ) -> Result<OverviewRows, VizError> {
        let (answer, hold) = {
            let mut s = self.st();
            s.calls.push("region_waveform".into());
            s.waves.asks.push((event, from_tick, to_tick, columns));
            s.waves.threads.push(std::thread::current().id());
            let hold = s.waves.holds.pop_front();
            let answer = Self::scripted(&mut s, "region_waveform")
                .and_then(|()| vizdaw_ffi::overviews::check_columns(columns))
                .and_then(|()| {
                    if from_tick >= to_tick {
                        return Err(VizError::Model {
                            message: "from_tick must be before to_tick".into(),
                        });
                    }
                    let w = s.waves.rows.get(&event).copied().unwrap_or(ScriptedWave {
                        state: OverviewStateRow::Pending,
                        channels: 1,
                        min: 0.0,
                        max: 0.0,
                    });
                    let n = usize::from(w.channels) * columns as usize;
                    Ok(OverviewRows {
                        state: w.state,
                        channels: w.channels,
                        columns,
                        min: vec![w.min; n],
                        max: vec![w.max; n],
                    })
                });
            (answer, hold)
        };
        if let Some(h) = hold {
            h.hold();
        }
        answer
    }
    fn overview(
        &self,
        media: u64,
        from_frame: u64,
        to_frame: u64,
        columns: u32,
    ) -> Result<OverviewRows, VizError> {
        let mut s = self.st();
        s.calls.push("overview".into());
        s.audio
            .overview_asks
            .push((media, from_frame, to_frame, columns));
        s.audio.threads.push(std::thread::current().id());
        Self::scripted(&mut s, "overview")?;
        vizdaw_ffi::overviews::check_columns(columns)?;
        if from_frame >= to_frame {
            return Err(VizError::Model {
                message: "from_frame must be before to_frame".into(),
            });
        }
        let w = s
            .audio
            .overviews
            .get(&media)
            .copied()
            .unwrap_or(ScriptedWave {
                state: OverviewStateRow::Pending,
                channels: 1,
                min: 0.0,
                max: 0.0,
            });
        let n = usize::from(w.channels) * columns as usize;
        Ok(OverviewRows {
            state: w.state,
            channels: w.channels,
            columns,
            min: vec![w.min; n],
            max: vec![w.max; n],
        })
    }
    fn region_envelope(
        &self,
        event: u64,
        from_frame: u64,
        to_frame: u64,
        columns: u32,
    ) -> Result<Vec<f32>, VizError> {
        let (answer, hold) = {
            let mut s = self.st();
            s.calls.push("region_envelope".into());
            s.audio
                .envelope_asks
                .push((event, from_frame, to_frame, columns));
            s.audio.threads.push(std::thread::current().id());
            let hold = s.audio.envelope_holds.pop_front();
            let answer = Self::scripted(&mut s, "region_envelope")
                .and_then(|()| vizdaw_ffi::overviews::check_columns(columns))
                .and_then(|()| {
                    if from_frame >= to_frame {
                        return Err(VizError::Model {
                            message: "from_frame must be before to_frame".into(),
                        });
                    }
                    let v = s.audio.envelopes.get(&event).copied().unwrap_or(1.0);
                    Ok(vec![v; columns as usize])
                });
            (answer, hold)
        };
        if let Some(h) = hold {
            h.hold();
        }
        answer
    }
    fn normalize_regions_joined(
        &self,
        events: Vec<u64>,
        peak_db: f32,
        co_producer: bool,
    ) -> Result<DocSnapshot, VizError> {
        if co_producer {
            self.st()
                .calls
                .push("normalize_regions(co_producer)".into());
        }
        self.normalize_regions(events, peak_db)
    }
    fn normalize_regions(&self, events: Vec<u64>, peak_db: f32) -> Result<DocSnapshot, VizError> {
        let (answer, hold) = {
            let mut s = self.st();
            s.calls.push("normalize_regions".into());
            s.audio.normalize_threads.push(std::thread::current().id());
            let hold = s.audio.normalize_holds.pop_front();
            let answer = match s.audio.normalize_error.clone() {
                Some(e) => Err(e),
                None => {
                    s.audio.normalizations.push((events, peak_db));
                    Ok(Self::command_result(&mut s))
                }
            };
            (answer, hold)
        };
        if let Some(h) = hold {
            h.hold();
        }
        answer
    }
    fn open_external(&self, event: u64) -> Result<ExternalEditRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "open_external")?;
        s.calls.push(format!("open_external({event})"));
        let path = s
            .external
            .copies
            .get(&event)
            .cloned()
            .unwrap_or_else(|| EXTERNAL_COPY.into());
        let row = ExternalEditRow {
            event,
            path,
            from: 1,
        };
        s.external
            .states
            .insert(event, ExternalEditStateRow::Copy { row: row.clone() });
        Ok(row)
    }
    fn external_edit(&self, event: u64) -> Result<ExternalEditStateRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "external_edit")?;
        Ok(s.external
            .states
            .get(&event)
            .cloned()
            .unwrap_or(ExternalEditStateRow::NoEdit))
    }
    fn apply_external_edit(&self, event: u64, path: String) -> Result<u64, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "apply_external_edit")?;
        if let Some(e) = s.external.apply_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("apply_external_edit({event},{path})"));
        s.external.applied.push((event, path));
        // Swift's IDs: 5001, 5002 … (`T/FakeSession.swift:1285`).
        let id = 5000 + s.external.applied.len() as u64;
        s.external.jobs.insert(
            id,
            JobRow {
                id,
                kind: JobKindRow::ExternalEdit,
                progress: 0.4,
                state: JobStateRow::Running,
                message: None,
                problems: vec![],
                created: vec![],
                report: None,
                written: vec![],
                merge: None,
            },
        );
        Ok(id)
    }
    fn zero_crossing(&self, media: u64, frame: u64, radius: u64) -> Result<u64, VizError> {
        let mut s = self.st();
        s.audio.crossing_calls.push((media, frame, radius));
        Self::scripted(&mut s, "zero_crossing")?;
        Ok(s.audio.crossing.map_or(frame, |c| c(media, frame, radius)))
    }
    fn recovered_recordings(&self) -> Result<Vec<String>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "recovered_recordings")?;
        Ok(s.files.recovered.iter().map(|r| r.path.clone()).collect())
    }
    fn move_record_arm(&self, seq: u64, forward: bool) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "move_record_arm")?;
        let rows = s.lanes.get(&seq).cloned().unwrap_or_default();
        let n = rows.len();
        let end = |forward: bool| VizError::Model {
            message: if forward {
                "there is no track after the armed one"
            } else {
                "there is no track before the armed one"
            }
            .into(),
        };
        let arm = if forward {
            match rows.iter().rposition(|l| l.arm) {
                Some(l) if l + 1 < n => l + 1,
                None if n > 0 => 0,
                _ => return Err(end(true)),
            }
        } else {
            match rows.iter().position(|l| l.arm) {
                Some(f) if f > 0 => f - 1,
                None if n > 0 => n - 1,
                _ => return Err(end(false)),
            }
        };
        // As the core's: the ends first, then the arm edit waits for Stop.
        if s.rec.pass.is_some() {
            return Err(VizError::Busy {
                message: vizdaw_ffi::session::RECORDING_LANES.into(),
            });
        }
        s.calls.push(format!("move_record_arm({seq},{forward})"));
        if let Some(rows) = s.lanes.get_mut(&seq) {
            for (i, l) in rows.iter_mut().enumerate() {
                l.arm = i == arm;
            }
        }
        Self::command_result(&mut s);
        s.snap.undo_label = Some("Move Record Arm".into());
        Ok(s.snap.clone())
    }
    fn click(&self) -> Result<ClickRow, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "click")?;
        Ok(s.rec.click.unwrap_or_else(core_click))
    }
    fn run_click(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "run_click")?;
        let bad = |m: String| VizError::Model { message: m };
        let text = |name: &str| {
            args.iter()
                .find(|a| a.name == name)
                .and_then(|a| match &a.value {
                    ControlValue::Text { value } => Some(value.clone()),
                    _ => None,
                })
        };
        let mut click = s.rec.click.unwrap_or_else(core_click);
        match id.as_str() {
            "transport.click" => {
                click.on = match args.iter().find(|a| a.name == "on").map(|a| &a.value) {
                    Some(ControlValue::Flag { value }) => *value,
                    _ => !click.on,
                };
            }
            "transport.set_click_level" => {
                click.level_db = text("level_db")
                    .and_then(|t| t.parse::<f64>().ok())
                    .filter(|v| (-60.0..=0.0).contains(v))
                    .ok_or_else(|| bad("`level_db` must be a decimal from -60 to 0".into()))?;
            }
            "transport.set_click_mode" => {
                click.mode = match text("mode").as_deref() {
                    Some("play_and_record") => ClickModeRow::PlayAndRecord,
                    Some("record_only") => ClickModeRow::RecordOnly,
                    _ => return Err(bad("`mode` is play_and_record or record_only".into())),
                };
            }
            _ => {
                let shown: String = id.chars().take(64).collect();
                return Err(bad(format!("{shown:?} is not a click command.")));
            }
        }
        s.calls.push(format!("run_click({id})"));
        s.rec.clicks_run.push((id, args));
        s.rec.click = Some(click);
        // As the core's: the transport read carries the click.
        s.transport.click = Some(click);
        Ok(Self::command_result(&mut s))
    }
    fn step_entry(
        &self,
        seq: u64,
        lane: u64,
        state: StepStateRow,
        input: StepInputRow,
    ) -> Result<StepResultRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "step_entry")?;
        if s.open_edit.is_some() {
            return Err(VizError::Busy {
                message: "Finish the open edit first.".into(),
            });
        }
        s.calls.push(format!("step_entry({seq},{lane})"));
        s.rec.step_inputs.push((seq, lane, input.clone()));
        if let Some(r) = s.rec.steps.pop_front() {
            return Ok(r);
        }
        let mut next = state;
        let mut snapshot = None;
        let mut moved = false;
        let len = Self::step_len(&next);
        match input {
            StepInputRow::Value { value } => next.value = value,
            StepInputRow::Dot => next.dotted = !next.dotted,
            StepInputRow::Triplet => next.triplet = !next.triplet,
            StepInputRow::Rest | StepInputRow::Notes { .. } => {
                let notes = matches!(input, StepInputRow::Notes { .. });
                next.history.push(StepRecordRow {
                    tick: next.tick,
                    length: len,
                    kind: if notes {
                        StepKindRow::Notes { events: vec![] }
                    } else {
                        StepKindRow::Rest
                    },
                });
                next.tick += len;
                moved = true;
                if notes {
                    Self::command_result(&mut s);
                    s.snap.undo_label = Some("Step Entry".into());
                    snapshot = Some(s.snap.clone());
                }
            }
            StepInputRow::DeleteLast => {
                if let Some(last) = next.history.pop() {
                    next.tick = last.tick;
                    moved = true;
                    if !matches!(last.kind, StepKindRow::Rest) {
                        Self::command_result(&mut s);
                        s.snap.undo_label = Some("Delete Last Step".into());
                        snapshot = Some(s.snap.clone());
                    }
                }
            }
            // As the core's: keys down make a chord, entered when the
            // last one is let go.
            StepInputRow::NoteOn { note } => {
                if !next.held.contains(&note.pitch) {
                    next.held.push(note.pitch);
                }
                if !next.chord.iter().any(|n| n.pitch == note.pitch) {
                    next.chord.push(note);
                }
            }
            StepInputRow::NoteOff { pitch } => {
                let was_held = next.held.contains(&pitch);
                next.held.retain(|p| *p != pitch);
                if was_held && next.held.is_empty() && !next.chord.is_empty() {
                    next.chord.clear();
                    next.history.push(StepRecordRow {
                        tick: next.tick,
                        length: len,
                        kind: StepKindRow::Notes { events: vec![] },
                    });
                    next.tick += len;
                    moved = true;
                    Self::command_result(&mut s);
                    s.snap.undo_label = Some("Step Entry".into());
                    snapshot = Some(s.snap.clone());
                }
            }
            _ => {}
        }
        Ok(StepResultRow {
            state: next,
            snapshot,
            moved,
        })
    }
    fn run_chore(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "run_chore")?;
        s.calls.push(format!("run_chore({id})"));
        // As the core's: a tempo or meter insert or edit waits for Stop
        // (slice s88 final review I1; gap slice Task 11).
        if s.rec.pass.is_some() && vizdaw_ffi::chores::MAP_CHORES.contains(&id.as_str()) {
            return Err(VizError::Busy {
                message: vizdaw_ffi::session::RECORDING_TEMPO.into(),
            });
        }
        // The core names a marker chore's and an insert's undo step
        // (`FFI/session.rs`).
        let label = match id.as_str() {
            "marker.add" => Some("Add Marker"),
            "marker.rename" => Some("Rename Marker"),
            "marker.remove" => Some("Remove Marker"),
            "transport.insert_tempo" => Some("Insert Tempo Change"),
            "transport.insert_meter" => Some("Insert Meter Change"),
            "modify.move_notes" => Some("Move"),
            "modify.humanize_notes" => Some("Humanize"),
            "modify.thin_notes" => Some("Thin Notes"),
            "transport.set_tempo" => Some("Change Tempo"),
            "transport.set_meter" => Some("Change Meter"),
            "transport.remove_tempo" => Some("Remove Tempo Change"),
            "transport.remove_meter" => Some("Remove Meter Change"),
            "marker.move" => Some("Move Marker"),
            _ => None,
        };
        match id.as_str() {
            "marker.add" => Self::add_marker(&mut s, &args),
            "transport.insert_tempo" | "transport.insert_meter" => {
                Self::insert_map_change(&mut s, &id, &args);
            }
            _ => {}
        }
        s.rec.chores.push((id, args));
        Self::command_result(&mut s);
        if let Some(label) = label {
            s.snap.undo_label = Some(label.into());
        }
        Ok(s.snap.clone())
    }
    fn run_translated(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "run_translated")?;
        // A model edit, as `edit` is: the scripted edit refusal is its,
        // and a refused one is not logged.
        if let Some(e) = s.edit_error.clone() {
            return Err(e);
        }
        s.calls.push(format!("run_translated({id})"));
        s.rec.translated.push((id, args));
        Ok(Self::command_result(&mut s))
    }
    fn input_info(&self) -> Result<InputInfoRow, VizError> {
        let (answer, hold) = {
            let mut s = self.st();
            Self::read(&mut s, "input_info")?;
            let hold = s.files.input_holds.pop_front();
            (s.rec.input.clone().unwrap_or_else(no_input), hold)
        };
        if let Some(h) = hold {
            h.hold();
        }
        Ok(answer)
    }
    fn input_levels(&self) -> Result<Vec<f32>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "input_levels")?;
        let silent = vec![0.0; s.rec.levels.len()];
        Ok(std::mem::replace(&mut s.rec.levels, silent))
    }
    fn inject_midi(&self, port: String, bytes: Vec<u8>) -> Result<bool, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "inject_midi")?;
        s.calls.push(format!("inject_midi({port})"));
        s.rec.injected.push((port, bytes));
        Ok(s.rec.inject_taken)
    }
    fn saves_after_pass(&self) -> Result<bool, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "saves_after_pass")?;
        Ok(s.rec.save_after_pass)
    }
    fn save_loops(&self) -> Result<(), VizError> {
        let mut s = self.st();
        s.calls.push("save_loops".into());
        s.loops_error.clone().map_or(Ok(()), Err)
    }
    fn cancel_save_after_pass(&self) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "cancel_save_after_pass")?;
        s.calls.push("cancel_save_after_pass".into());
        s.rec.save_after_pass = false;
        Ok(())
    }
    fn save_as_refusal(&self) -> Result<Option<String>, VizError> {
        let mut s = self.st();
        Self::read(&mut s, "save_as_refusal")?;
        Ok(s.rec.save_as_refusal.clone())
    }
    fn rename_media(&self, media: u64, name: String) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::pool_edit(&mut s, format!("rename_media({media},{name})"))?;
        match s.files.media.iter_mut().find(|r| r.id == media) {
            Some(row) => row.name = name,
            None => return Err(no_media(media)),
        }
        Ok(Self::pool_done(&mut s, "Rename Media"))
    }
    fn remove_media(&self, media: u64) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::pool_edit(&mut s, format!("remove_media({media})"))?;
        if !s.files.media.iter().any(|r| r.id == media) {
            return Err(no_media(media));
        }
        s.files.media.retain(|r| r.id != media);
        s.files.media_users.remove(&media);
        Ok(Self::pool_done(&mut s, "Remove Media"))
    }
    fn compact_media(&self) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        Self::pool_edit(&mut s, "compact_media".into())?;
        s.files.media.retain(|r| r.uses > 0);
        Ok(Self::pool_done(&mut s, "Compact Media"))
    }
    fn media_users(&self, media: u64) -> Result<Vec<vizdaw_ffi::MediaUseRow>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "media_users")?;
        s.calls.push(format!("media_users({media})"));
        Ok(s.files.media_users.get(&media).cloned().unwrap_or_default())
    }
    fn media_file(&self, media: u64) -> Result<String, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "media_file")?;
        s.calls.push(format!("media_file({media})"));
        s.files
            .media
            .iter()
            .find(|r| r.id == media)
            .map(|r| format!("/project.vizdaw/{}", r.path))
            .ok_or_else(|| no_media(media))
    }
    fn co_producer_copies(&self) -> Result<Vec<vizdaw_ffi::session::CopyRow>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "co_producer_copies")?;
        s.calls.push("co_producer_copies".into());
        Ok(s.files.copies_list.clone())
    }
    fn remove_co_producer_copies(
        &self,
        names: Vec<String>,
    ) -> Result<vizdaw_ffi::session::RemovedCopiesRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "remove_co_producer_copies")?;
        s.calls
            .push(format!("remove_co_producer_copies([{}])", names.join(",")));
        s.files.copies_list.retain(|c| !names.contains(&c.name));
        Ok(vizdaw_ffi::session::RemovedCopiesRow {
            removed: names.len() as u64,
            problems: s.files.remove_problems.clone(),
        })
    }
    fn notes_path(&self) -> Result<String, VizError> {
        let mut s = self.st();
        s.calls.push("notes_path".into());
        s.files
            .notes_path
            .clone()
            .unwrap_or_else(|| Ok(DEFAULT_NOTES_PATH.into()))
    }
    fn co_producer_begin(&self, name: String) -> Result<CoProducerRequestRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "co_producer_begin")?;
        s.calls.push(format!("co_producer_begin({name})"));
        let name = name.trim().to_owned();
        let row = CoProducerRequestRow {
            label: format!("Co-Producer: {name}"),
            name,
            group_open: false,
            continued: false,
        };
        s.co.request = Some(row.clone());
        Ok(row)
    }
    fn co_producer_set_stamp(&self, stamp: String) -> Result<(), VizError> {
        self.co_call(
            "co_producer_set_stamp",
            format!("co_producer_set_stamp({stamp})"),
        )
    }
    fn co_producer_set_asked(&self, asked: String) -> Result<(), VizError> {
        self.co_call(
            "co_producer_set_asked",
            format!("co_producer_set_asked({asked})"),
        )
    }
    fn co_producer_end(&self) -> Result<Option<String>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "co_producer_end")?;
        s.calls.push("co_producer_end".into());
        Ok(s.co.request.take().map(|r| r.label))
    }
    fn co_producer_request(&self) -> Option<CoProducerRequestRow> {
        self.st().co.request.clone()
    }
    fn co_producer_enter(&self, stamp: String) -> Result<Option<String>, VizError> {
        self.co_call("co_producer_enter", format!("co_producer_enter({stamp})"))?;
        self.st().co_acting = true;
        Ok(None)
    }
    fn co_producer_leave(&self) {
        let mut s = self.st();
        s.calls.push("co_producer_leave".into());
        s.co_acting = false;
    }
    fn co_producer_acting(&self) -> bool {
        self.st().co_acting
    }
    fn co_producer_idle(&self, idle_ms: u64) -> Option<String> {
        let mut s = self.st();
        s.calls.push(format!("co_producer_idle({idle_ms})"));
        let ended = s.co.idle.clone();
        if ended.is_some() {
            s.co.request = None;
        }
        ended
    }
    fn co_producer_preview(&self, plan: Vec<PlannedRow>) -> Result<PreviewRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "co_producer_preview")?;
        s.calls
            .push(format!("co_producer_preview({} commands)", plan.len()));
        Self::scripted_preview(&s)
    }
    fn co_producer_preview_shown(
        &self,
        plan: Vec<PlannedRow>,
        shown: Option<u64>,
    ) -> Result<PreviewRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "co_producer_preview")?;
        s.calls.push(format!(
            "co_producer_preview({} commands, shown {shown:?})",
            plan.len()
        ));
        Self::scripted_preview(&s)
    }
    fn co_producer_pending(
        &self,
        _token: String,
        _plan: Vec<PlannedRow>,
    ) -> Result<PreviewRow, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "co_producer_pending")?;
        Self::scripted_preview(&s)
    }
    fn co_producer_take(
        &self,
        token: String,
        plan: Vec<PlannedRow>,
        approval: CoProducerApproval,
    ) -> Result<(), VizError> {
        self.co_call(
            "co_producer_take",
            format!(
                "co_producer_take({token},{} commands,{approval:?})",
                plan.len()
            ),
        )
    }
    fn co_producer_forget(&self, token: String) {
        self.st().calls.push(format!("co_producer_forget({token})"));
    }
    fn co_producer_notes(&self) -> Result<vizdaw_ffi::session::NotesRow, VizError> {
        self.co_call("co_producer_notes", "co_producer_notes".into())?;
        Ok(vizdaw_ffi::session::NotesRow {
            text: String::new(),
            truncated: false,
            path: DEFAULT_NOTES_PATH.into(),
        })
    }
    fn co_producer_note(&self, text: String) -> Result<(), VizError> {
        self.co_call("co_producer_note", format!("co_producer_note({text})"))
    }
    fn co_producer_file(&self, path: String) -> Result<(), VizError> {
        self.co_call("co_producer_file", format!("co_producer_file({path})"))
    }
    fn co_producer_export_folder(
        &self,
        what: ExportWhatRow,
        date: String,
        parent: Option<String>,
    ) -> Result<String, VizError> {
        self.co_call(
            "co_producer_export_folder",
            format!("co_producer_export_folder({what:?},{date})"),
        )?;
        Ok(format!(
            "{}/{what:?} {date}",
            parent.as_deref().unwrap_or("/tmp/exports")
        ))
    }
    fn co_producer_export_plan(
        &self,
        what: ExportWhatRow,
        date: String,
        parent: Option<String>,
        _strips: Option<Vec<u64>>,
    ) -> Result<vizdaw_ffi::chores::ExportPlanRow, VizError> {
        self.co_call(
            "co_producer_export_plan",
            format!("co_producer_export_plan({what:?},{date})"),
        )?;
        if let Some(plan) = self.st().co.export_plan.clone() {
            return Ok(plan);
        }
        let folder = format!(
            "{}/{what:?} {date}",
            parent.as_deref().unwrap_or("/tmp/exports")
        );
        Ok(vizdaw_ffi::chores::ExportPlanRow {
            folder: folder.clone(),
            id: "file.bounce".into(),
            args: vec![ControlArg {
                name: "path".into(),
                value: ControlValue::Text { value: folder },
            }],
        })
    }
    fn co_producer_drop_export(&self, folder: String) -> Result<bool, VizError> {
        self.co_call(
            "co_producer_drop_export",
            format!("co_producer_drop_export({folder})"),
        )?;
        Ok(true)
    }
    fn co_producer_params(
        &self,
        slot: u64,
    ) -> Result<vizdaw_ffi::session::co_producer_mixer::CoProducerParamsRow, VizError> {
        self.co_call("co_producer_params", format!("co_producer_params({slot})"))?;
        Ok(
            vizdaw_ffi::session::co_producer_mixer::CoProducerParamsRow {
                slot,
                plugin: "multi-q".into(),
                running: true,
                params: vec![],
                presets: vec![],
                your_presets: vec![],
            },
        )
    }
    fn co_producer_starter(
        &self,
        spec: String,
    ) -> Result<vizdaw_ffi::starter::CoProducerStarterRow, VizError> {
        self.co_call("co_producer_starter", "co_producer_starter".into())?;
        let title = serde_json::from_str::<serde_json::Value>(&spec)
            .ok()
            .and_then(|v| v.get("title")?.as_str().map(|t| t.trim().to_owned()))
            .unwrap_or_default();
        Ok(vizdaw_ffi::starter::CoProducerStarterRow {
            undo_label: format!("Co-Producer: Start {title}"),
            title,
            tracks: vec![],
            buses: vec![],
            lines: vec![],
        })
    }
    fn co_producer_midi_notes(
        &self,
        seq: u64,
        lane: u64,
        _start: Option<u64>,
        _end: Option<u64>,
        _kinds: Vec<String>,
    ) -> Result<vizdaw_ffi::creative::CoProducerNotesRow, VizError> {
        self.co_call(
            "co_producer_midi_notes",
            format!("co_producer_midi_notes({seq},{lane})"),
        )?;
        Ok(vizdaw_ffi::creative::CoProducerNotesRow {
            seq,
            lane,
            name: String::new(),
            notes: vec![],
            controllers: vec![],
            patterns: vec![],
            truncated: false,
        })
    }
    fn co_producer_automation(
        &self,
        seq: u64,
        target: String,
        start: u64,
        end: u64,
    ) -> Result<vizdaw_ffi::creative::CoProducerCurveRow, VizError> {
        self.co_call(
            "co_producer_automation",
            format!("co_producer_automation({seq},{target})"),
        )?;
        let _ = (start, end);
        Ok(vizdaw_ffi::creative::CoProducerCurveRow {
            target_name: target.clone(),
            target,
            unit: "dB".into(),
            min: -144.0,
            max: 6.0,
            start_bar: 1,
            end_bar: 1,
            points: vec![],
            truncated: false,
        })
    }
    fn run_creative(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        let mut s = self.st();
        s.co.creatives.push((id.clone(), args));
        Self::scripted(&mut s, "run_creative")?;
        s.calls.push(format!("run_creative({id})"));
        Ok(Self::command_result(&mut s))
    }
}

/// The scripts and logs of Co-Producer's calls (slice 10l Task 3).
impl FakeSession {
    /// The open request `co_producer_request` reads (`None`: none).
    pub fn set_co_producer_request(&self, row: Option<CoProducerRequestRow>) {
        self.st().co.request = row;
    }

    /// What `co_producer_preview` and `co_producer_pending` answer
    /// (default: a token with no yes needed and no items).
    pub fn set_pending(&self, row: Result<PreviewRow, VizError>) {
        self.st().co.pending = Some(row);
    }

    /// Makes Co-Producer call `method` (`co_producer_note`, `run_creative`
    /// and so on) answer `e` every time.
    pub fn set_co_producer_error(&self, method: &str, e: VizError) {
        self.set_call_error(method, Some(e));
    }

    /// What `co_producer_idle` answers: the name of the request it ended.
    pub fn set_co_producer_idle(&self, ended: Option<String>) {
        self.st().co.idle = ended;
    }

    /// Every `run_creative(id, args)`, in order, refused or not.
    pub fn creatives_run(&self) -> Vec<(String, Vec<ControlArg>)> {
        self.st().co.creatives.clone()
    }

    /// What `co_producer_export_plan` answers (`None`: a bounce into the
    /// dated folder).
    pub fn set_export_plan(&self, plan: Option<vizdaw_ffi::chores::ExportPlanRow>) {
        self.st().co.export_plan = plan;
    }

    /// A fallible Co-Producer call: refused as scripted (not logged), else
    /// logged as `entry`.
    fn co_call(&self, call: &str, entry: String) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, call)?;
        s.calls.push(entry);
        Ok(())
    }

    fn scripted_preview(s: &State) -> Result<PreviewRow, VizError> {
        s.co.pending.clone().unwrap_or_else(|| {
            Ok(PreviewRow {
                token: "0".repeat(32),
                needs_yes: false,
                always_asks: false,
                items: vec![],
            })
        })
    }
}

/// What the fake's `notes_path` answers unless scripted.
pub const DEFAULT_NOTES_PATH: &str = "/tmp/Song.vizdaw/Notes.md";

/// "There is no media item <id>." (the fake's refusal of an unknown item).
fn no_media(media: u64) -> VizError {
    VizError::Model {
        message: format!("There is no media item {media}."),
    }
}

/// The Media Pool's scripts and reads (slice 10j Task 1).
impl FakeSession {
    /// The regions using media item `media` (`media_users` answers them).
    pub fn set_media_users(&self, media: u64, rows: Vec<vizdaw_ffi::MediaUseRow>) {
        self.st().files.media_users.insert(media, rows);
    }

    /// Makes `rename_media`, `remove_media` and `compact_media` answer
    /// `e` (`None`: normally again).
    pub fn set_pool_error(&self, e: Option<VizError>) {
        self.st().files.pool_error = e;
    }

    /// The Co-Producer copies `co_producer_copies` lists.
    pub fn set_copies(&self, rows: Vec<vizdaw_ffi::session::CopyRow>) {
        self.st().files.copies_list = rows;
    }

    /// What `notes_path` answers (Song Notes; default
    /// [`DEFAULT_NOTES_PATH`]).
    pub fn set_notes_path(&self, r: Result<String, VizError>) {
        self.st().files.notes_path = Some(r);
    }

    /// The problem lines `remove_co_producer_copies` answers.
    pub fn set_remove_problems(&self, lines: Vec<String>) {
        self.st().files.remove_problems = lines;
    }

    /// How often the session's `media` was read (successfully).
    pub fn media_reads(&self) -> usize {
        self.reads("media")
    }

    /// The refusal of a pool edit, else its log entry.
    fn pool_edit(s: &mut State, call: String) -> Result<(), VizError> {
        if let Some(e) = s.files.pool_error.clone() {
            return Err(e);
        }
        s.calls.push(call);
        Ok(())
    }

    /// A pool edit's snapshot: one undo step named `label`.
    fn pool_done(s: &mut State, label: &str) -> DocSnapshot {
        Self::command_result(s);
        s.snap.undo_label = Some(label.into());
        s.snap.clone()
    }
}

/// Every slot of every strip: instrument, EQ, inserts.
fn slots_mut(m: &mut MixerSnapshot) -> impl Iterator<Item = &mut SlotRow> {
    m.strips.iter_mut().flat_map(|s| {
        s.instrument
            .iter_mut()
            .chain(s.eq.iter_mut())
            .chain(s.inserts.iter_mut())
    })
}

/// Slot `id` holding the built-in `unit` ("compressor"), and that unit's
/// own parameters at their defaults.
pub fn builtin_slot(id: u64, unit: &str) -> (SlotRow, Vec<ParamRow>) {
    use core_dsp::{Taper, Unit};
    use vizdaw_ffi::snapshot::{ParamTaperTag, ParamUnitTag};
    let desc = core_dsp::descriptor(unit).expect("a built-in unit");
    let mut row = slot_row(id, desc.name);
    row.plugin.format = PluginFormatTag::Builtin;
    row.plugin.id = unit.into();
    let params = desc
        .params
        .iter()
        .map(|p| ParamRow {
            id: p.id.into(),
            name: p.name.into(),
            module: String::new(),
            min: p.min,
            max: p.max,
            default: p.default,
            value: p.default,
            stepped: !p.choices.is_empty(),
            automatable: !p.read_only,
            hidden: false,
            read_only: p.read_only,
            taper: match p.taper {
                Taper::Linear => ParamTaperTag::Linear,
                Taper::Log => ParamTaperTag::Log,
            },
            unit: match p.unit {
                Unit::None => ParamUnitTag::None,
                Unit::Db => ParamUnitTag::Db,
                Unit::Hz => ParamUnitTag::Hz,
                Unit::Ms => ParamUnitTag::Ms,
                Unit::Seconds => ParamUnitTag::Seconds,
                Unit::Percent => ParamUnitTag::Percent,
                Unit::Ratio => ParamUnitTag::Ratio,
            },
            choices: p.choices.iter().map(|c| (*c).to_owned()).collect(),
            text: String::new(),
        })
        .collect();
    (row, params)
}

/// A live, not bypassed CLAP slot named `name` ("V" its vendor), with
/// everything else defaulted.
pub fn slot_row(id: u64, name: &str) -> SlotRow {
    SlotRow {
        id,
        plugin: PluginRefRow {
            format: PluginFormatTag::Clap,
            id: format!("x.{name}"),
            name: name.into(),
            vendor: "V".into(),
            version: "1".into(),
        },
        instrument: false,
        bypass: false,
        sidechain: None,
        status: SlotStatus::Live,
        latency: 0,
        has_sidechain_input: false,
        outputs: 2,
        has_editor: true,
    }
}

/// An external MIDI destination with `mix`, everything else defaulted.
pub fn ext_dest(id: u64, name: &str, mix: MidiMixRow) -> DestRow {
    DestRow {
        external: true,
        midi_mix: mix,
        ..dest_row(id, name)
    }
}

/// The scripted blocks `scripted` as the core gives them for a track
/// holding `rows` (slice midi-regions Task 8): each MIDI and audio region
/// is its own block, events a MIDI region of the track owns are in no
/// block, and only the rest stay in the scripted events blocks. A region
/// no scripted block names gets its block too. Scripts with no region
/// rows come back unchanged.
fn as_core_blocks(scripted: Vec<BlockRow>, rows: &[EventRow]) -> Vec<BlockRow> {
    let region_kind = |r: &EventRow| match r.kind {
        EventKindRow::MidiRegion => Some(BlockKind::MidiRegion),
        EventKindRow::AudioRegion => Some(BlockKind::AudioRegion),
        _ => None,
    };
    let regions: HashMap<u64, &EventRow> = rows
        .iter()
        .filter(|r| region_kind(r).is_some())
        .map(|r| (r.id, r))
        .collect();
    if regions.is_empty() {
        return scripted;
    }
    let owned = |id: u64| {
        rows.iter().any(|r| {
            r.id == id
                && r.region.is_some_and(|o| {
                    regions
                        .get(&o)
                        .is_some_and(|g| g.kind == EventKindRow::MidiRegion)
                })
        })
    };
    let region_block = |r: &EventRow| {
        vizdaw_ffi::blocks::region_block(r, region_kind(r).unwrap_or(BlockKind::AudioRegion))
    };
    let mut done = std::collections::HashSet::new();
    let mut out = vec![];
    for b in scripted {
        if b.kind != BlockKind::Events {
            out.push(b);
            continue;
        }
        let mut loose = vec![];
        for id in &b.events {
            if let Some(r) = regions.get(id) {
                if done.insert(*id) {
                    out.push(region_block(r));
                }
            } else if !owned(*id) {
                loose.push(*id);
            }
        }
        if !loose.is_empty() {
            out.push(BlockRow { events: loose, ..b });
        }
    }
    for r in rows {
        if regions.contains_key(&r.id) && done.insert(r.id) {
            out.push(region_block(r));
        }
    }
    out.sort_by_key(|b| (b.start, b.end));
    out
}

/// An events block with everything else defaulted.
pub fn block_row(start: i64, end: i64, events: &[u64]) -> BlockRow {
    BlockRow {
        start,
        end,
        kind: BlockKind::Events,
        events: events.to_vec(),
        label: None,
        ref_seq: None,
        muted: false,
        region: None,
        loops: 1,
        name: None,
        pattern: false,
    }
}

/// [`demo_fake`] with Song's tracks filled (Swift `editorFake`): Chords
/// (31) holds note 1 at bar 1 in one block; Groove (30) holds a
/// reference block to Groove.
pub fn editor_fake() -> FakeSession {
    let f = demo_fake();
    f.set_events(3, 31, vec![EventRow::blank(1, 0, EventKindRow::Note)]);
    f.set_events(3, 30, vec![]);
    f.set_blocks(
        3,
        30,
        vec![BlockRow {
            kind: BlockKind::Reference,
            label: Some("Groove".into()),
            ref_seq: Some(2),
            ..block_row(0, 4 * BAR, &[7])
        }],
    );
    f.set_blocks(3, 31, vec![block_row(0, BAR, &[1])]);
    f
}

/// [`editor_fake`] with the Media Pool's three items (slice 10j): 3 "kick"
/// (stereo, 96 000 frames at 48 kHz, Imported, used by two regions, 74.6 %
/// played), 4 "spare" (mono, 4 800 frames, Recorded, unused) and 5 "pad"
/// (stereo, Bounced, unused, offline: Changed). Kick's users are events 9
/// and 10 on Song (3), track Chords (31), at bars 1 and 2.
pub fn media_fake() -> FakeSession {
    let f = editor_fake();
    let item = |id: u64, name: &str, channels: u16, frames: u64, origin: MediaOriginRow| MediaRow {
        id,
        name: name.into(),
        path: format!("Media/{name}.caf"),
        channels,
        frames,
        sample_rate: 48_000,
        origin,
        original_name: None,
        offline: None,
        uses: 0,
        used_percent: 0.0,
        peak: None,
    };
    f.set_media(vec![
        MediaRow {
            uses: 2,
            used_percent: 74.6,
            ..item(3, "kick", 2, 96_000, MediaOriginRow::Imported)
        },
        item(4, "spare", 1, 4_800, MediaOriginRow::Recorded),
        MediaRow {
            offline: Some(vizdaw_ffi::OfflineReasonRow::Changed),
            ..item(5, "pad", 2, 96_000, MediaOriginRow::Bounced)
        },
    ]);
    let user = |event: u64, tick: i64| vizdaw_ffi::MediaUseRow {
        seq: 3,
        lane: 31,
        event,
        tick,
        sequence: "Song".into(),
        lane_name: "Chords".into(),
    };
    f.set_media_users(3, vec![user(9, 0), user(10, BAR)]);
    f
}

/// [`editor_fake`] with takes (Swift `takesDemo()`,
/// `T/TakeCommandsTests.swift:10-24`): Song (3)'s Groove (30) holds Take 1
/// (300) and Take 2 (301, playing); Chords (31) its one take, Take 1
/// (310).
pub fn takes_fake() -> FakeSession {
    let f = editor_fake();
    let take = |id: u64, name: &str| TakeRow {
        id,
        name: name.into(),
        midi_event_count: 0,
        region_count: 0,
    };
    let mut lanes = f.lanes_of(3);
    lanes[0].takes = vec![take(300, "Take 1"), take(301, "Take 2")];
    lanes[0].active_take_id = 301;
    lanes[0].take_count = 2;
    lanes[0].active_take = "Take 2".into();
    lanes[1].takes = vec![take(310, "Take 1")];
    lanes[1].active_take_id = 310;
    f.set_lanes(3, lanes);
    f
}

/// [`editor_fake`] with routing (Swift `T/TrackCommandsTests.swift:174-177`):
/// Chords (31) is an audio track on output 5; the output paths are 5
/// "Audio 1" and 6 "Audio 2". Groove (30) plays destination Piano (5) of
/// Piano (5) and Bass Synth (6).
pub fn routing_fake() -> FakeSession {
    let f = editor_fake();
    let mut lanes = f.lanes_of(3);
    lanes[0].midi_dest = Some(5);
    lanes[0].destination = Some("Piano".into());
    lanes[1].kind = TrackKindRow::Audio;
    lanes[1].audio_out = Some(5);
    lanes[1].audio_out_name = Some("Audio 1".into());
    f.set_lanes(3, lanes);
    f.set_output_paths(vec![
        OutputPathRow {
            id: 5,
            name: "Audio 1".into(),
        },
        OutputPathRow {
            id: 6,
            name: "Audio 2".into(),
        },
    ]);
    f.set_destinations(vec![dest_row(5, "Piano"), dest_row(6, "Bass Synth")]);
    f
}

/// Media 5, "tone": 48 kHz, 96 000 frames, stereo, online (Swift
/// `mediaRow(5, "tone")`).
pub fn audio_media_row() -> MediaRow {
    MediaRow {
        id: 5,
        name: "tone".into(),
        path: "Media/tone.caf".into(),
        channels: 2,
        frames: 96_000,
        sample_rate: 48_000,
        origin: vizdaw_ffi::MediaOriginRow::Imported,
        original_name: Some("tone.wav".into()),
        offline: None,
        uses: 0,
        used_percent: 0.0,
        peak: None,
    }
}

/// [`audio_fake_with`]'s arguments (Swift `audioEditorDocument`'s).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioFakeOptions {
    /// Region 71's gain.
    pub gain_db: f32,
    /// Region 71's fade in, in frames (linear).
    pub fade_in: i64,
    /// Region 71's fade out, in frames (linear).
    pub fade_out: i64,
    /// Whether the media pool lists media 5 (false: no media rows).
    pub media: bool,
    /// Region 71's fade in is a crossfade with region 72, over this many
    /// frames of overlap.
    pub overlap: Option<u64>,
}

impl Default for AudioFakeOptions {
    fn default() -> Self {
        AudioFakeOptions {
            gain_db: 0.0,
            fade_in: 0,
            fade_out: 0,
            media: true,
            overlap: None,
        }
    }
}

/// [`audio_fake_with`] with the defaults.
pub fn audio_fake() -> FakeSession {
    audio_fake_with(AudioFakeOptions::default())
}

/// [`editor_fake`] with three audio regions on Groove (3, 30), all of
/// media 5 ([`audio_media_row`]; Swift `audioEditorDocument`,
/// `T/AudioEditorModelTests.swift:9-35`):
/// - 71: tick 48 000 (1.5625 s, so 75 000 frames of room before tick 0),
///   61 440 ticks, offset 24 000, 48 000 frames, with `o`'s gain and fades;
/// - 72: tick 0, 30 720 ticks, offset 0, 24 000 frames;
/// - 73: tick 0, 30 720 ticks, offset 24 000, 24 000 frames.
pub fn audio_fake_with(o: AudioFakeOptions) -> FakeSession {
    let region = |id: u64, tick: i64, duration: i64, offset: u64, frames: u64| {
        let mut r = EventRow::blank(id, tick, EventKindRow::AudioRegion);
        r.duration = duration;
        r.media = Some(5);
        r.source_offset = offset;
        r.frames = frames;
        r
    };
    let f = editor_fake();
    let mut r71 = region(71, 48_000, 61_440, 24_000, 48_000);
    r71.gain_db = o.gain_db;
    r71.fade_in.length = o.fade_in;
    r71.fade_out.length = o.fade_out;
    if let Some(overlap) = o.overlap {
        // Its fade in is a crossfade with region 72 (plan 6c).
        r71.crossfade = true;
        r71.overlap_with = Some(72);
        r71.overlap_frames = overlap;
    }
    let r72 = region(72, 0, 30_720, 0, 24_000);
    let r73 = region(73, 0, 30_720, 24_000, 24_000);
    f.set_events(3, 30, vec![r71, r72, r73]);
    f.set_media(if o.media {
        vec![audio_media_row()]
    } else {
        vec![]
    });
    f
}

/// The Region menu's document (Swift `RegionCommandsTests.model()`,
/// `T/RegionCommandsTests.swift:10-14`): [`audio_fake`], so its regions
/// 71–73 on Groove (3, 30) take Swift's events 5 and 6's place.
pub fn region_fake() -> FakeSession {
    audio_fake()
}

/// An audio region of media 5 ([`audio_media_row`], 48 kHz) with no
/// fades (Swift `regionRow`, which used media 7 and the project's rate).
fn xfade_region(id: u64, tick: i64, duration: i64, frames: u64) -> EventRow {
    let mut r = EventRow::blank(id, tick, EventKindRow::AudioRegion);
    r.duration = duration;
    r.media = Some(5);
    r.frames = frames;
    r
}

/// The crossfade rows of 3/30 (`T/RegionCommandsTests.swift:85-93`): A
/// (10, from tick 0) and B (11), which starts inside it, crossfaded over
/// 24 000 frames.
fn xfade_rows() -> Vec<EventRow> {
    let a = xfade_region(10, 0, 61_440, 96_000);
    let mut b = xfade_region(11, 30_720, 61_440, 96_000);
    b.overlap_with = Some(10);
    b.overlap_frames = 24_000;
    b.crossfade = true;
    vec![a, b]
}

/// Swift `crossfadeModel()` (`T/RegionCommandsTests.swift:85-100`) on
/// [`region_fake`]: Groove (3, 30) holds A (10) and B (11), crossfaded
/// over A; Chords (3, 31) holds the note (1) and a lone region C (12).
pub fn crossfade_fake() -> FakeSession {
    let f = region_fake();
    f.set_events(3, 30, xfade_rows());
    f.set_events(
        3,
        31,
        vec![note_row(1, 0, 60), xfade_region(12, 0, 100, 10)],
    );
    f
}

/// Swift `fadeShapeModel()` (`T/RegionCommandsTests.swift:362-377`):
/// [`crossfade_fake`] with D (13) on Groove, its fade in 96 frames and
/// its fade out 480 (10 ms), both linear.
pub fn fade_shape_fake() -> FakeSession {
    let f = crossfade_fake();
    let mut d = xfade_region(13, 200_000, 61_440, 96_000);
    d.fade_in.length = 96;
    d.fade_out.length = 480;
    let mut rows = xfade_rows();
    rows.push(d);
    f.set_events(3, 30, rows);
    f
}

/// A drum hit a sixteenth long, velocity `100 << 9` (Swift `drumHit`).
pub fn drum_hit(id: u64, tick: i64) -> DrumHitRow {
    DrumHitRow {
        id,
        tick,
        duration: 15_360 / 4,
        velocity: 100 << 9,
        mute: false,
        hidden: false,
    }
}

/// A drum row on the track's destination "Kit", velocity lane hidden
/// (Swift `drumRow`).
pub fn drum_row(id: u64, name: &str, note: u8, hits: Vec<DrumHitRow>) -> DrumRowRow {
    DrumRowRow {
        id,
        name: name.into(),
        note,
        dest: None,
        destination: Some("Kit".into()),
        show_velocity: false,
        hits,
    }
}

/// A drum track on destination "Kit", no quantize or nudge.
fn drum_lane(lane: u64, name: &str, rows: Vec<DrumRowRow>) -> DrumLaneRow {
    DrumLaneRow {
        lane,
        name: name.into(),
        destination: Some("Kit".into()),
        mute: false,
        solo: false,
        play_quantize: None,
        play_shift: 0,
        rows,
    }
}

/// Sequence 3 of [`editor_fake`] with drum tracks "Drums" (40: Kick 1
/// with hits 11 at 0 and 12 at a beat, Snare 2 with hit 13 at a beat) and
/// "Perc" (41: Clap 3), beside Groove (30, MIDI) and Vocals (42, audio)
/// (Swift `drumFake`, `T/DrumGridModelTests.swift:18-41`).
pub fn drum_fake() -> FakeSession {
    const Q: i64 = 15_360;
    let f = editor_fake();
    let drums = LaneRow {
        is_drum: true,
        ..lane_row(40, "Drums", false)
    };
    let perc = LaneRow {
        is_drum: true,
        ..lane_row(41, "Perc", false)
    };
    let vocals = LaneRow {
        kind: TrackKindRow::Audio,
        ..lane_row(42, "Vocals", false)
    };
    f.set_lanes(3, vec![lane_row(30, "Groove", false), drums, perc, vocals]);
    f.set_info(3, four_four(3));
    // The snapshot lists the new tracks' revisions (Swift adds them by
    // hand).
    FakeSession::sync_revs(&mut f.st());
    f.set_drum_lanes(
        3,
        vec![
            drum_lane(
                40,
                "Drums",
                vec![
                    drum_row(1, "Kick", 36, vec![drum_hit(11, 0), drum_hit(12, Q)]),
                    drum_row(2, "Snare", 38, vec![drum_hit(13, Q)]),
                ],
            ),
            drum_lane(41, "Perc", vec![drum_row(3, "Clap", 39, vec![])]),
        ],
    );
    f
}

/// [`roll_fake`] plus track Loop (33) routed to output path 7 ("Audio 1-2",
/// mixer strip 40) holding audio region 8 (Swift `audioFake`,
/// `T/RegionOutputTests.swift:6-23`).
pub fn region_out_fake() -> FakeSession {
    let f = roll_fake();
    let mut l = lane_row(33, "Loop", false);
    l.audio_out = Some(7);
    l.audio_out_name = Some("Audio 1-2".into());
    l.region_count = 1;
    l.kind = TrackKindRow::Audio;
    let mut rows = f.st().lanes.get(&3).cloned().unwrap_or_default();
    rows.push(l);
    f.set_lanes(3, rows);
    let mut r = EventRow::blank(8, 0, EventKindRow::AudioRegion);
    r.duration = 61_440;
    r.media = Some(5);
    r.frames = 96_000;
    f.set_events(3, 33, vec![r]);
    f.set_media(vec![audio_media_row()]);
    f.set_mixer(MixerSnapshot {
        version: 0,
        strips: vec![
            strip_row(40, "Audio 1-2", StripKindRow::AudioPath { path: 7 }),
            strip_row(0, "Master", StripKindRow::Master),
        ],
        buses: vec![],
        groups: vec![],
        vcas: vec![],
    });
    FakeSession::sync_revs(&mut f.st());
    f
}

/// A 4/4, 120 BPM sequence info, 4 bars long (Swift `fourFour`).
pub fn four_four(seq: u64) -> SequenceInfo {
    SequenceInfo {
        id: seq,
        name: "S".into(),
        comment: String::new(),
        keyboard_slot: None,
        start_offset: 0,
        length_ticks: 4 * BAR,
        tempo: vec![TempoPointRow {
            tick: 0,
            bpm: 120.,
            shape: vizdaw_ffi::events::SegmentShapeRow::Hold,
        }],
        meter: vec![MeterEntryRow {
            tick: 0,
            num: 4,
            den: 4,
            sharps: 0,
            minor: false,
        }],
        markers: vec![],
        loop_range: None,
        generated: false,
    }
}

/// A note row: velocity 0x8000, a quarter long (Swift `noteRow`).
pub fn note_row(id: u64, tick: i64, pitch: u8) -> EventRow {
    EventRow {
        pitch,
        velocity: 0x8000,
        duration: 15_360,
        ..EventRow::blank(id, tick, EventKindRow::Note)
    }
}

/// MIDI region `id` with a pattern, "Beat", `bars` bars long from `tick`:
/// a bar of Kick (36) on beats 1 and 3 and Snare (38) on 2 and 4, each hit
/// half a sixteenth, played over and over.
pub fn beat_row(id: u64, tick: i64, bars: i64) -> EventRow {
    use vizdaw_ffi::pattern::{StepCell, StepRowRow, StepSizeRow};
    let row = |id: u64, name: &str, note: u8, on: [usize; 2]| StepRowRow {
        id,
        name: name.into(),
        note,
        dest: None,
        mute: false,
        size: StepSizeRow::Sixteenth,
        hit_len: 50,
        steps: (0..16)
            .map(|i| StepCell {
                velocity: if on.contains(&i) { 100 << 9 } else { 0 },
                repeats: 1,
            })
            .collect(),
    };
    EventRow {
        duration: bars * BAR,
        ref_loops: 1,
        region_name: Some("Beat".into()),
        pattern: Some(PatternRow {
            phase: 0,
            swing: 50,
            rows: vec![row(1, "Kick", 36, [0, 8]), row(2, "Snare", 38, [4, 12])],
        }),
        ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
    }
}

/// The loop that `looper.set_output` names goes where it says.
fn set_loop_output(
    loopers: &mut HashMap<u64, (LooperRow, LooperLive)>,
    args: &[(String, ArgValue)],
) {
    let int = |name: &str| {
        args.iter().find_map(|(n, v)| match v {
            ArgValue::Int(i) if n == name => u64::try_from(*i).ok(),
            _ => None,
        })
    };
    let master = (args.iter()).any(|(n, v)| n == "to" && *v == ArgValue::Text("master".into()));
    let row = int("slot").and_then(|s| loopers.get_mut(&s));
    let loop_ = int("loop").map_or(0, |l| usize::from(l == 2));
    if let Some(l) = row.and_then(|(r, _)| r.loops.get_mut(loop_)) {
        l.output = match int("bus") {
            Some(b) => LoopOutputRow::Bus(b),
            None if master => LoopOutputRow::Master,
            None => LoopOutputRow::Channel,
        };
    }
}

/// A new bus strip named `name`, before master; its ID.
fn add_bus_strip(m: &mut MixerSnapshot, name: &str) -> u64 {
    let id = m.strips.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    let at = m
        .strips
        .iter()
        .position(|s| s.kind == StripKindRow::Master)
        .unwrap_or(m.strips.len());
    m.strips.insert(at, strip_row(id, name, StripKindRow::Bus));
    m.buses.push(BusRow {
        id,
        name: name.to_owned(),
    });
    id
}

/// The kind colour the core gives `kind` (a bus taken as fed by an
/// output).
pub fn kind_colour(kind: &StripKindRow) -> StripColourRow {
    match kind {
        StripKindRow::BuiltinSynth
        | StripKindRow::Instrument { .. }
        | StripKindRow::InstrumentOutput { .. } => StripColourRow::Instrument,
        StripKindRow::AudioPath { .. } => StripColourRow::Channel,
        StripKindRow::Bus => StripColourRow::Bus,
        StripKindRow::Master => StripColourRow::Master,
    }
}

/// A strip at 0 dB, centre, Read, with everything else defaulted.
pub fn strip_row(id: u64, name: &str, kind: StripKindRow) -> StripRow {
    StripRow {
        id,
        name: name.into(),
        kind_label: format!("{kind:?}"),
        kind_colour: kind_colour(&kind),
        kind,
        instrument: None,
        inserts: vec![],
        gain_db: 0.0,
        pan: 0.0,
        mute: false,
        solo: false,
        solo_muted: false,
        sends: vec![],
        output: None,
        free_outputs: vec![],
        automation: AutomationModeRow::Read,
        eq: None,
        colour: None,
        co_producer: false,
        group: None,
        vcas: vec![],
        vca_offset_db: 0.0,
        vca_mark: false,
    }
}

/// [`demo_fake`] with a mixer (Swift `mixerFake`): Synth (1, the built-in
/// synth) and Bus 1 (2), then Master (0); bus 2.
pub fn mixer_fake() -> FakeSession {
    let f = demo_fake();
    f.set_mixer(MixerSnapshot {
        version: 0,
        strips: vec![
            strip_row(1, "Synth", StripKindRow::BuiltinSynth),
            strip_row(2, "Bus 1", StripKindRow::Bus),
            strip_row(0, "Master", StripKindRow::Master),
        ],
        buses: vec![BusRow {
            id: 2,
            name: "Bus 1".into(),
        }],
        groups: vec![],
        vcas: vec![],
    });
    f
}

/// A VCA row (blue, in Read) at `db`.
pub fn vca_row(id: u64, name: &str, members: &[u64], db: f64) -> VcaRow {
    VcaRow {
        id,
        name: name.into(),
        colour: SwatchRow::Blue,
        members: members.to_vec(),
        gain_db: db,
        mute: false,
        solo: false,
        automation: AutomationModeRow::Read,
        co_producer: false,
    }
}

/// A red fader group with both links on.
pub fn group_row(id: u64, name: &str, members: &[u64]) -> GroupRow {
    GroupRow {
        id,
        name: name.into(),
        colour: SwatchRow::Red,
        members: members.to_vec(),
        link_mute: true,
        link_solo: true,
    }
}

/// [`demo_fake`] with the groups' mixer (Swift `MixerGroupsTests.groupsFake`):
/// Kick (2), Snare (3) and Bass (4), audio paths 1 to 3, Bus 1 (5) and
/// Master (0); each strip's `group` and `vcas` follow `groups` and `vcas`.
pub fn groups_fake(vcas: Vec<VcaRow>, groups: Vec<GroupRow>) -> FakeSession {
    let f = demo_fake();
    let mut strips = vec![
        strip_row(2, "Kick", StripKindRow::AudioPath { path: 1 }),
        strip_row(3, "Snare", StripKindRow::AudioPath { path: 2 }),
        strip_row(4, "Bass", StripKindRow::AudioPath { path: 3 }),
        strip_row(5, "Bus 1", StripKindRow::Bus),
        strip_row(0, "Master", StripKindRow::Master),
    ];
    for s in &mut strips {
        s.vcas = vcas
            .iter()
            .filter(|v| v.members.contains(&s.id))
            .map(|v| v.id)
            .collect();
        s.group = groups
            .iter()
            .find(|g| g.members.contains(&s.id))
            .map(|g| g.id);
    }
    f.set_mixer(MixerSnapshot {
        version: 0,
        strips,
        buses: vec![BusRow {
            id: 5,
            name: "Bus 1".into(),
        }],
        groups,
        vcas,
    });
    f
}

/// Every strip's mode, for an [`AutomationStateRow`].
pub fn modes_of(m: &MixerSnapshot) -> Vec<StripModeRow> {
    m.strips
        .iter()
        .map(|s| StripModeRow {
            strip: s.id,
            mode: s.automation,
        })
        .collect()
}

/// A destination row with everything else defaulted.
pub fn dest_row(id: u64, name: &str) -> DestRow {
    DestRow {
        id,
        name: name.into(),
        plugin: None,
        external: false,
        return_latency_ms: 0.,
        midi_mix: Default::default(),
        channel: None,
        mpe: None,
        builtin_sound: None,
        port: None,
    }
}

/// [`editor_fake`] for the detail editors (Swift `rollFake`): Song (3)
/// has Groove (30), Chords (31, destination 5: notes 1 at 0 and 2 at a
/// quarter) and Bass (32, destination 6: note 3 at 0); a 4/4, 120 BPM
/// map; destinations Piano (5) and Bass Synth (6).
pub fn roll_fake() -> FakeSession {
    let f = editor_fake();
    let mut chords = lane_row(31, "Chords", false);
    chords.midi_dest = Some(5);
    chords.midi_event_count = 2;
    let mut bass = lane_row(32, "Bass", false);
    bass.midi_dest = Some(6);
    bass.midi_event_count = 1;
    f.set_lanes(3, vec![lane_row(30, "Groove", false), chords, bass]);
    f.set_events(3, 31, vec![note_row(1, 0, 60), note_row(2, 15_360, 64)]);
    f.set_events(3, 32, vec![note_row(3, 0, 40)]);
    f.set_info(3, four_four(3));
    f.set_destinations(vec![dest_row(5, "Piano"), dest_row(6, "Bass Synth")]);
    f
}

pub fn seq(id: u64, name: &str, top_level: bool, uses: u32) -> SeqRow {
    SeqRow {
        id,
        name: name.into(),
        use_count: uses,
        top_level,
        length_ticks: 0,
        lane_count: 0,
        comment: String::new(),
        keyboard_slot: None,
    }
}

/// A lane row with everything else defaulted.
pub fn lane_row(id: u64, name: &str, mute: bool) -> LaneRow {
    LaneRow {
        id,
        name: name.into(),
        destination: None,
        midi_event_count: 0,
        midi_region_count: 0,
        region_count: 0,
        reference_count: 0,
        mute,
        solo: false,
        looped: false,
        take_count: 1,
        active_take: "Take 1".into(),
        is_drum: false,
        arm: false,
        midi_dest: None,
        audio_out: None,
        input: None,
        monitor: MonitorModeRow::Auto,
        fx_acts_on: vizdaw_ffi::FxActsOnRow::Input,
        kind: TrackKindRow::Midi,
        audio_out_name: None,
        input_fx: vec![],
        mpe: None,
        takes: vec![],
        active_take_id: 0,
        co_producer: false,
        hidden: false,
        locked: false,
    }
}

/// Three sequences: Beat and Groove (referenced), Song (top level).
pub fn demo_fake() -> FakeSession {
    let f = FakeSession::new(vec![
        seq(1, "Beat", false, 1),
        seq(2, "Groove", false, 2),
        seq(3, "Song", true, 0),
    ]);
    f.set_lanes(1, vec![lane_row(10, "Kick", false)]);
    f.set_lanes(2, vec![lane_row(20, "Bass", false)]);
    f.set_lanes(
        3,
        vec![lane_row(30, "Groove", false), lane_row(31, "Chords", false)],
    );
    f
}

/// [`demo_fake`] with the destinations of Swift's `synthFake`: the
/// Built-in Synth (5) and the external Fake Synth (7, port "Fake Synth",
/// channel 1).
pub fn synth_fake() -> FakeSession {
    let f = demo_fake();
    f.set_destinations(vec![
        dest_row(5, "Built-in Synth"),
        DestRow {
            channel: Some(0),
            port: Some("Fake Synth".into()),
            ..ext_dest(7, "Fake Synth", Default::default())
        },
    ]);
    f
}

#[derive(Default)]
struct CoreState {
    calls: Vec<String>,
    call_errors: HashMap<String, VizError>,
    next_errors: HashMap<String, VecDeque<VizError>>,
    /// Sessions to hand out, by constructor name.
    sessions: HashMap<String, VecDeque<Arc<FakeSession>>>,
    made: Vec<(String, Arc<FakeSession>)>,
    dawproject: HashMap<String, DawprojectInfoRow>,
    aaf: HashMap<String, AafInfoRow>,
    stems: HashMap<String, StemsInfoRow>,
    recovery: HashMap<String, RecoveryInfo>,
    /// What `recover_untitled_recordings` answers (default: nothing).
    rescued: Option<RescuedRecordingsRow>,
    /// The plug-ins `disable_plugins` turned off, in order.
    disabled: Vec<(vizdaw_ffi::snapshot::PluginFormatTag, String)>,
    /// What `audio_input_channels` answers (default `None`, as off macOS).
    input_channels: Option<InputChannelsRow>,
    /// What `midi_source_ports` answers (default none, as off macOS).
    midi_sources: Vec<String>,
    /// What `midi_destination_ports` answers.
    midi_destinations: Vec<String>,
    /// What `midi_source_short_names` and the destinations' answer.
    midi_short_names: HashMap<String, String>,
    /// What `audio_settings` answers (`None`: the core's).
    audio_settings: Option<AudioSettingsRow>,
    /// What `audio_input_device_list` answers (default none, as off macOS).
    input_devices: Vec<vizdaw_ffi::host::InputDeviceRow>,
    /// What `audio_unavailable` answers (default `None`: there is audio).
    audio_unavailable: Option<String>,
    /// What `midi_unavailable` answers (default `None`: there is MIDI).
    midi_unavailable: Option<String>,
    /// What `default_eq_note` answers.
    eq_note: Option<String>,
    /// What `eq_choices` answers.
    eq_choices: Vec<CatalogRowFfi>,
    /// The build has no bundled EQ / no bundled AU.
    no_bundled_eq: bool,
    no_bundled_au: bool,
    /// Holds for the next reads of a source call, by call name (queued).
    holds: HashMap<String, VecDeque<Arc<ReadHold>>>,
    /// The thread each source read ran on, by call name, in order.
    read_threads: HashMap<String, Vec<std::thread::ThreadId>>,
    /// The process-wide surfaces (slice 9d).
    surfaces: CoreSurfaces,
    /// The played notes (Swift's `FakeNoteInput`): no port.
    notes: CoreNotes,
}

/// The fake core's note input, as Swift's `FakeNoteInput`: notes a test
/// plays wait until taken, started or not.
struct CoreNotes {
    queued: Vec<NoteInRow>,
    /// What `note_input_start` answers (default 1).
    sources: u32,
    listening: bool,
}

impl Default for CoreNotes {
    fn default() -> Self {
        CoreNotes {
            queued: vec![],
            sources: 1,
            listening: false,
        }
    }
}

/// The fake core's surfaces, as Swift's `FakeSurfaceCore`: no CoreMIDI
/// client, no `surfaces.json`.
struct CoreSurfaces {
    rows: Vec<SurfaceRow>,
    /// What `surface_ports` answers (default `In A` / `Out A`).
    ports: SurfacePortsRow,
    /// What `kontrol_ports` answers (default none).
    kontrol: SurfacePortsRow,
    state: SurfaceStateRow,
    maps: Vec<CommandMapRow>,
    learn: LearnStateRow,
    /// Every `surface_add` the core took: kind, input, output, position.
    added: Vec<(SurfaceKindRow, String, String, Option<u8>)>,
    removed: Vec<u32>,
    port_reads: usize,
    learned: Vec<String>,
    cancels: usize,
    removed_maps: Vec<String>,
}

impl Default for CoreSurfaces {
    fn default() -> Self {
        CoreSurfaces {
            rows: vec![],
            ports: SurfacePortsRow {
                sources: vec!["In A".into()],
                destinations: vec!["Out A".into()],
            },
            kontrol: SurfacePortsRow::default(),
            state: SurfaceStateRow::default(),
            maps: vec![],
            learn: LearnStateRow::default(),
            added: vec![],
            removed: vec![],
            port_reads: 0,
            learned: vec![],
            cancels: 0,
            removed_maps: vec![],
        }
    }
}

/// A hold on one source read of the fake core ([`FakeCore::hold`]): the
/// read takes its answer when it starts, then waits until [`release`]d,
/// so a test can show the read runs off the UI thread and that a later
/// read may finish first. A read waits at most [`ReadHold::CAP`], so a
/// failing test cannot hang its background thread for ever.
///
/// [`release`]: ReadHold::release
#[derive(Default)]
pub struct ReadHold {
    st: Mutex<(bool, bool)>,
    cv: std::sync::Condvar,
}

impl ReadHold {
    /// The longest a held read waits for its release.
    pub const CAP: std::time::Duration = std::time::Duration::from_secs(10);

    /// Lets the held read answer.
    pub fn release(&self) {
        self.st.lock().unwrap().1 = true;
        self.cv.notify_all();
    }

    /// True once the held read has started (and taken its answer).
    pub fn started(&self) -> bool {
        self.st.lock().unwrap().0
    }

    /// Waits up to `timeout` for the held read to start; true if it has.
    pub fn wait_started(&self, timeout: std::time::Duration) -> bool {
        let g = self.st.lock().unwrap();
        let (g, _) = self.cv.wait_timeout_while(g, timeout, |s| !s.0).unwrap();
        g.0
    }

    fn hold(&self) {
        let mut g = self.st.lock().unwrap();
        g.0 = true;
        self.cv.notify_all();
        let _ = self.cv.wait_timeout_while(g, Self::CAP, |s| !s.1).unwrap();
    }
}

/// A scripted `CoreCalls` (constructors and free functions): a call log,
/// scripted errors, the sessions it hands out and the file reads.
#[derive(Default)]
pub struct FakeCore(Mutex<CoreState>);

impl FakeCore {
    pub fn new() -> Self {
        FakeCore::default()
    }

    fn st(&self) -> std::sync::MutexGuard<'_, CoreState> {
        self.0.lock().unwrap()
    }

    /// Every call, in order, as `name` or `name(arg)`.
    pub fn calls(&self) -> Vec<String> {
        self.st().calls.clone()
    }

    /// Makes `call` answer `e` every time (`None`: normally again).
    pub fn set_call_error(&self, call: &str, e: Option<VizError>) {
        let mut s = self.st();
        match e {
            Some(e) => s.call_errors.insert(call.to_owned(), e),
            None => s.call_errors.remove(call),
        };
    }

    /// Makes the next `call` (a core setter such as `set_io_buffer_frames`)
    /// refuse with `e` (queued): same as [`FakeCore::fail_next`].
    pub fn refuse_next(&self, call: &str, e: VizError) {
        self.fail_next(call, e);
    }

    /// What `default_eq_note` answers from now on.
    pub fn set_eq_note(&self, note: Option<&str>) {
        self.st().eq_note = note.map(str::to_owned);
    }

    /// What `eq_choices` answers from now on: `rows`, all by Acme.
    pub fn set_eq_choices(&self, rows: Vec<vizdaw_ffi::bundled::DefaultEqRow>) {
        let row = |r: vizdaw_ffi::bundled::DefaultEqRow| {
            let mut c = catalog_row(
                &r.name,
                "Acme",
                r.format,
                PluginKindTag::Effect,
                PluginStatusRow::Ok,
            );
            c.plugin.id = r.id;
            c
        };
        self.st().eq_choices = rows.into_iter().map(row).collect();
    }

    /// The bundled EQ's name (`None`: the build has none) and whether the
    /// build has the AU. A fresh fake has both.
    pub fn set_bundled(&self, name: Option<&str>, au: bool) {
        let mut s = self.st();
        s.no_bundled_eq = name.is_none();
        s.no_bundled_au = !au;
    }

    /// What `audio_input_device_list` answers from now on.
    pub fn set_input_devices(&self, devices: Vec<vizdaw_ffi::host::InputDeviceRow>) {
        self.st().input_devices = devices;
    }

    /// What `audio_unavailable` answers from now on.
    pub fn set_audio_unavailable(&self, why: Option<String>) {
        self.st().audio_unavailable = why;
    }

    /// Makes the next `call` answer `e` (queued).
    pub fn fail_next(&self, call: &str, e: VizError) {
        self.st()
            .next_errors
            .entry(call.to_owned())
            .or_default()
            .push_back(e);
    }

    /// The next constructor `call` (`new_empty`, `new_demo`,
    /// `new_demo_audio`, `new_project`, `open`, `open_with`, `open_copy`)
    /// hands out `session` (queued). Unscripted, `new_demo` and
    /// `new_demo_audio` make a `demo_fake`, the others an empty fake; an
    /// opened one has its path.
    pub fn hand_out(&self, call: &str, session: Arc<FakeSession>) {
        self.st()
            .sessions
            .entry(call.to_owned())
            .or_default()
            .push_back(session);
    }

    /// Every session made, with the constructor that made it.
    pub fn made(&self) -> Vec<(String, Arc<FakeSession>)> {
        self.st().made.clone()
    }

    /// The last session made.
    pub fn last_made(&self) -> Option<Arc<FakeSession>> {
        self.st().made.last().map(|(_, s)| s.clone())
    }

    pub fn set_dawproject_info(&self, path: &str, row: DawprojectInfoRow) {
        self.st().dawproject.insert(path.to_owned(), row);
    }

    pub fn set_aaf_info(&self, path: &str, row: AafInfoRow) {
        self.st().aaf.insert(path.to_owned(), row);
    }

    pub fn set_stems_info(&self, path: &str, row: StemsInfoRow) {
        self.st().stems.insert(path.to_owned(), row);
    }

    /// The plug-ins `disable_plugins` turned off, by format and ID.
    pub fn disabled_plugins(&self) -> Vec<(vizdaw_ffi::snapshot::PluginFormatTag, String)> {
        self.st().disabled.clone()
    }

    /// What `audio_input_channels` answers from now on.
    pub fn set_input_channels(&self, row: Option<InputChannelsRow>) {
        self.st().input_channels = row;
    }

    /// What `midi_source_ports` answers from now on.
    pub fn set_midi_sources(&self, ports: Vec<String>) {
        self.st().midi_sources = ports;
    }

    /// What `midi_unavailable` answers from now on.
    pub fn set_midi_unavailable(&self, why: Option<String>) {
        self.st().midi_unavailable = why;
    }

    /// What `midi_destination_ports` answers from now on.
    pub fn set_midi_destinations(&self, ports: Vec<String>) {
        self.st().midi_destinations = ports;
    }

    /// The short names that mean a port, with its full name, from now on
    /// (sources and destinations alike).
    pub fn set_midi_short_names(&self, names: &[(&str, &str)]) {
        self.st().midi_short_names = names
            .iter()
            .map(|(short, full)| (short.to_string(), full.to_string()))
            .collect();
    }

    /// `midi_destination_ports` calls.
    pub fn destination_port_reads(&self) -> usize {
        self.st()
            .calls
            .iter()
            .filter(|c| *c == "midi_destination_ports")
            .count()
    }

    /// What `audio_settings` answers from now on (`None`: the core's).
    pub fn set_audio_settings(&self, row: Option<AudioSettingsRow>) {
        self.st().audio_settings = row;
    }

    /// Scripts `audio_settings` as the core's with Software Monitoring
    /// `on`.
    pub fn set_software_monitoring(&self, on: bool) {
        let row = AudioSettingsRow {
            software_monitoring: on,
            ..vizdaw_ffi::audio::audio_settings()
        };
        self.set_audio_settings(Some(row));
    }

    /// Holds the next read of `call` (`audio_input_channels`,
    /// `midi_source_ports`, `audio_settings`; queued, one read per hold)
    /// until the returned hold is released.
    pub fn hold(&self, call: &str) -> Arc<ReadHold> {
        let h = Arc::new(ReadHold::default());
        self.st()
            .holds
            .entry(call.to_owned())
            .or_default()
            .push_back(h.clone());
        h
    }

    /// How many times `call` was made (as logged in [`calls`]).
    ///
    /// [`calls`]: FakeCore::calls
    pub fn call_count(&self, call: &str) -> usize {
        self.st().calls.iter().filter(|c| *c == call).count()
    }

    /// The thread each read of `call` ran on, in order.
    pub fn read_threads(&self, call: &str) -> Vec<std::thread::ThreadId> {
        self.st()
            .read_threads
            .get(call)
            .cloned()
            .unwrap_or_default()
    }

    /// One source read: logs `call` and its thread, takes the answer, then
    /// waits on the call's next hold, if any, outside the lock.
    fn source<T>(&self, call: &str, pick: impl FnOnce(&CoreState) -> T) -> T {
        let (answer, hold) = {
            let mut s = self.st();
            s.calls.push(call.to_owned());
            s.read_threads
                .entry(call.to_owned())
                .or_default()
                .push(std::thread::current().id());
            let hold = s.holds.get_mut(call).and_then(VecDeque::pop_front);
            (pick(&s), hold)
        };
        if let Some(h) = hold {
            h.hold();
        }
        answer
    }

    /// What `recovery_check(path)` answers (default: nothing to ask).
    pub fn set_recovery(&self, path: &str, row: RecoveryInfo) {
        self.st().recovery.insert(path.to_owned(), row);
    }

    /// What `recover_untitled_recordings` answers from now on.
    pub fn set_rescued(&self, row: Option<RescuedRecordingsRow>) {
        self.st().rescued = row;
    }

    fn scripted(s: &mut CoreState, call: &str) -> Result<(), VizError> {
        if let Some(e) = s.next_errors.get_mut(call).and_then(VecDeque::pop_front) {
            return Err(e);
        }
        match s.call_errors.get(call) {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    /// A fallible core setter: refused as scripted (a refusal is not
    /// logged), else logged as `call(arg)`.
    fn setter(&self, call: &str, arg: String) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, call)?;
        s.calls.push(format!("{call}({arg})"));
        Ok(())
    }

    fn make(
        &self,
        call: &str,
        logged: String,
        path: Option<&str>,
    ) -> Result<Arc<FakeSession>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, call)?;
        s.calls.push(logged);
        let session = match s.sessions.get_mut(call).and_then(VecDeque::pop_front) {
            Some(f) => f,
            None => {
                let f = match call {
                    "new_demo" | "new_demo_audio" => demo_fake(),
                    _ => FakeSession::new(vec![]),
                };
                f.set_path(path);
                Arc::new(f)
            }
        };
        s.made.push((call.to_owned(), session.clone()));
        Ok(session)
    }

    fn info<T: Clone>(
        &self,
        call: &str,
        path: &str,
        pick: impl FnOnce(&CoreState) -> Option<T>,
    ) -> Result<Option<T>, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, call)?;
        s.calls.push(format!("{call}({path})"));
        Ok(pick(&s))
    }
}

/// The process-wide surfaces and the command learn (slice 9d).
impl FakeCore {
    /// What `surface_list` answers from now on.
    pub fn set_surface_rows(&self, rows: Vec<SurfaceRow>) {
        self.st().surfaces.rows = rows;
    }

    /// What `surface_ports` answers from now on.
    pub fn set_surface_ports(&self, ports: SurfacePortsRow) {
        self.st().surfaces.ports = ports;
    }

    /// What `kontrol_ports` answers from now on.
    pub fn set_kontrol_ports(&self, ports: SurfacePortsRow) {
        self.st().surfaces.kontrol = ports;
    }

    /// What `surfaces_state` answers from now on.
    pub fn set_surfaces_state(&self, row: SurfaceStateRow) {
        self.st().surfaces.state = row;
    }

    /// What `command_maps` answers from now on.
    pub fn set_command_maps(&self, maps: Vec<CommandMapRow>) {
        self.st().surfaces.maps = maps;
    }

    /// What `learn_state` answers from now on.
    pub fn set_learn_state(&self, row: LearnStateRow) {
        self.st().surfaces.learn = row;
    }

    /// The next `surface_add` is refused with `e` (queued).
    pub fn fail_surface_add(&self, e: VizError) {
        self.fail_next("surface_add", e);
    }

    /// The next `remove_command_map` is refused with `e` (queued).
    pub fn fail_remove_command_map(&self, e: VizError) {
        self.fail_next("remove_command_map", e);
    }

    /// The next `learn_command` is refused with `e` (queued).
    pub fn fail_learn_command(&self, e: VizError) {
        self.fail_next("learn_command", e);
    }

    /// Holds the next `surface_list` read, the first of a
    /// [`SurfaceRead`](crate::surface_settings::SurfaceRead), until `hold`
    /// is released (queued, one read per hold).
    pub fn hold_surface_reads(&self, hold: Arc<ReadHold>) {
        self.st()
            .holds
            .entry("surface_list".to_owned())
            .or_default()
            .push_back(hold);
    }

    /// Every `surface_add` the core took: kind, input, output, position.
    pub fn surfaces_added(&self) -> Vec<(SurfaceKindRow, String, String, Option<u8>)> {
        self.st().surfaces.added.clone()
    }

    /// Every `surface_remove` the core took.
    pub fn surfaces_removed(&self) -> Vec<u32> {
        self.st().surfaces.removed.clone()
    }

    /// How many times `surface_ports` was read.
    pub fn port_reads(&self) -> usize {
        self.st().surfaces.port_reads
    }

    /// Every `learn_command` the core took.
    pub fn learned_commands(&self) -> Vec<String> {
        self.st().surfaces.learned.clone()
    }

    /// How many times `cancel_learn` was called.
    pub fn learn_cancels(&self) -> usize {
        self.st().surfaces.cancels
    }

    /// Every `remove_command_map` the core took.
    pub fn removed_command_maps(&self) -> Vec<String> {
        self.st().surfaces.removed_maps.clone()
    }
}

impl FakeCore {
    /// Notes played on a source, waiting until taken.
    pub fn play_notes(&self, notes: &[NoteInRow]) {
        self.st().notes.queued.extend_from_slice(notes);
    }

    /// How many played notes wait to be taken.
    pub fn queued_notes(&self) -> usize {
        self.st().notes.queued.len()
    }

    /// How many sources `note_input_start` finds from now on.
    pub fn set_note_sources(&self, n: u32) {
        self.st().notes.sources = n;
    }

    /// Started and not stopped since.
    pub fn note_input_listening(&self) -> bool {
        self.st().notes.listening
    }
}

fn as_doc(f: Arc<FakeSession>) -> Arc<dyn DocSession> {
    f
}

fn unreadable(path: &str) -> VizError {
    VizError::Io {
        message: format!("{path} could not be read"),
    }
}

impl CoreCalls for FakeCore {
    fn new_empty(&self) -> Result<Arc<dyn DocSession>, VizError> {
        self.make("new_empty", "new_empty".into(), None).map(as_doc)
    }
    fn new_demo(&self) -> Result<Arc<dyn DocSession>, VizError> {
        self.make("new_demo", "new_demo".into(), None).map(as_doc)
    }
    fn new_demo_audio(&self) -> Result<Arc<dyn DocSession>, VizError> {
        self.make("new_demo_audio", "new_demo_audio".into(), None)
            .map(as_doc)
    }
    fn new_project(&self, format: ProjectFormatRow) -> Result<Arc<dyn DocSession>, VizError> {
        let made = self.make(
            "new_project",
            format!("new_project({},{:?})", format.sample_rate, format.depth),
            None,
        )?;
        made.set_project_info(ProjectInfoRow {
            format,
            ..default_project_info()
        });
        Ok(made)
    }
    fn open(&self, path: &str) -> Result<Arc<dyn DocSession>, VizError> {
        self.make("open", format!("open({path})"), Some(path))
            .map(as_doc)
    }
    fn open_with(&self, path: &str, options: OpenOptions) -> Result<Arc<dyn DocSession>, VizError> {
        self.make(
            "open_with",
            format!(
                "open_with({path},plugins_off={},autosave={:?})",
                options.plugins_off, options.autosave
            ),
            Some(path),
        )
        .map(as_doc)
    }
    fn open_copy(&self, path: &str) -> Result<Arc<dyn DocSession>, VizError> {
        self.make("open_copy", format!("open_copy({path})"), Some(path))
            .map(as_doc)
    }
    fn dawproject_info(&self, path: &str) -> Result<DawprojectInfoRow, VizError> {
        self.info("dawproject_info", path, |s| s.dawproject.get(path).cloned())?
            .ok_or_else(|| unreadable(path))
    }
    fn aaf_info(&self, path: &str) -> Result<AafInfoRow, VizError> {
        self.info("aaf_info", path, |s| s.aaf.get(path).cloned())?
            .ok_or_else(|| unreadable(path))
    }
    fn stems_info(&self, path: &str) -> Result<StemsInfoRow, VizError> {
        self.info("stems_info", path, |s| s.stems.get(path).cloned())?
            .ok_or_else(|| unreadable(path))
    }
    fn recovery_check(&self, path: &str) -> Result<RecoveryInfo, VizError> {
        Ok(self
            .info("recovery_check", path, |s| s.recovery.get(path).cloned())?
            .unwrap_or(RecoveryInfo {
                crashed: false,
                loading: vec![],
                autosave: None,
            }))
    }
    /// Logged even when refused, so a test sees it was asked.
    fn recover_untitled_recordings(&self) -> Result<Option<RescuedRecordingsRow>, VizError> {
        let mut s = self.st();
        s.calls.push("recover_untitled_recordings".into());
        Self::scripted(&mut s, "recover_untitled_recordings")?;
        Ok(s.rescued.clone())
    }
    /// Logged with its thread even when refused (`fail_next`), and held
    /// by `hold`, as a source read.
    fn note_input_start(&self) -> Result<u32, VizError> {
        let (answer, hold) = {
            let mut s = self.st();
            s.calls.push("note_input_start".into());
            s.read_threads
                .entry("note_input_start".to_owned())
                .or_default()
                .push(std::thread::current().id());
            let hold = s
                .holds
                .get_mut("note_input_start")
                .and_then(VecDeque::pop_front);
            let answer = Self::scripted(&mut s, "note_input_start").map(|()| s.notes.sources);
            s.notes.listening = answer.is_ok();
            (answer, hold)
        };
        if let Some(h) = hold {
            h.hold();
        }
        answer
    }
    fn note_input_stop(&self) -> Result<(), VizError> {
        let mut s = self.st();
        s.calls.push("note_input_stop".into());
        s.notes.listening = false;
        Ok(())
    }
    /// Not logged: the poll takes 60 times a second.
    fn note_input_take(&self) -> Result<Vec<NoteInRow>, VizError> {
        Ok(std::mem::take(&mut self.st().notes.queued))
    }
    fn project_rates(&self) -> Vec<u32> {
        vizdaw_ffi::project_rates()
    }
    fn format_label(&self, format: ProjectFormatRow) -> String {
        vizdaw_ffi::format_label(format)
    }
    fn bounce_settings(&self) -> BounceSettingsRow {
        vizdaw_ffi::bounce_settings()
    }
    fn audio_settings(&self) -> AudioSettingsRow {
        self.source("audio_settings", |s| s.audio_settings.clone())
            .unwrap_or_else(vizdaw_ffi::audio::audio_settings)
    }
    fn audio_input_channels(&self) -> Option<InputChannelsRow> {
        self.source("audio_input_channels", |s| s.input_channels.clone())
    }
    fn midi_source_ports(&self) -> Vec<String> {
        self.source("midi_source_ports", |s| s.midi_sources.clone())
    }
    fn midi_source_short_names(&self) -> HashMap<String, String> {
        self.st().midi_short_names.clone()
    }
    fn midi_destination_ports(&self) -> Vec<String> {
        self.source("midi_destination_ports", |s| s.midi_destinations.clone())
    }
    fn midi_destination_short_names(&self) -> HashMap<String, String> {
        self.st().midi_short_names.clone()
    }
    // Not a recorded source read: a platform fact, read with the sources.
    fn midi_unavailable(&self) -> Option<String> {
        self.st().midi_unavailable.clone()
    }
    fn set_software_monitoring(&self, on: bool) {
        self.st()
            .calls
            .push(format!("set_software_monitoring({on})"));
    }
    fn set_io_buffer_frames(&self, frames: u32) -> Result<(), VizError> {
        self.setter("set_io_buffer_frames", format!("{frames}"))
    }
    fn set_stream_settings(&self, cache_mb: u32, read_ahead_seconds: u32) -> Result<(), VizError> {
        self.setter(
            "set_stream_settings",
            format!("{cache_mb},{read_ahead_seconds}"),
        )
    }
    fn set_default_monitor_mode(&self, mode: MonitorModeRow) {
        self.st()
            .calls
            .push(format!("set_default_monitor_mode({mode:?})"));
    }
    fn set_audio_input_device(&self, name: Option<String>) {
        self.st()
            .calls
            .push(format!("set_audio_input_device({name:?})"));
    }
    fn set_record_latency_trim(&self, frames: i32) {
        self.st()
            .calls
            .push(format!("set_record_latency_trim({frames})"));
    }
    fn set_bounce_settings(&self, row: BounceSettingsRow) {
        self.st()
            .calls
            .push(format!("set_bounce_settings({})", row.tail_cap_ms));
    }
    fn audio_input_device_list(&self) -> Vec<vizdaw_ffi::host::InputDeviceRow> {
        self.source("audio_input_device_list", |s| s.input_devices.clone())
    }
    fn audio_unavailable(&self) -> Option<String> {
        self.source("audio_unavailable", |s| s.audio_unavailable.clone())
    }
    fn set_automation_settings(
        &self,
        row: vizdaw_ffi::automation::AutomationSettingsRow,
    ) -> Result<(), VizError> {
        self.setter(
            "set_automation_settings",
            format!("{:?},{},{:?}", row.after_write, row.return_ms, row.thinning),
        )
    }
    fn set_new_channel_eq(&self, on: bool) {
        self.st().calls.push(format!("set_new_channel_eq({on})"));
    }
    fn set_plugin_formats_off(&self, formats: Vec<PluginFormatTag>) {
        let names: Vec<&str> = formats
            .iter()
            .map(|f| crate::plugin_prefs::format_name(*f))
            .collect();
        let call = format!("set_plugin_formats_off({})", names.join(","));
        self.st().calls.push(call);
    }
    fn set_default_eq(&self, choice: Option<vizdaw_ffi::bundled::DefaultEqRow>) {
        let what = match choice {
            // Plugin-suite Task 9: no choice is Channel EQ.
            None => "channel-eq".to_owned(),
            Some(r) => {
                use vizdaw_ffi::snapshot::PluginFormatTag::{Au, Builtin, Clap, Vst3};
                let f = match r.format {
                    Au => "au",
                    Clap => "clap",
                    Vst3 => "vst3",
                    Builtin => "builtin",
                };
                format!("{f}:{}", r.id)
            }
        };
        self.st().calls.push(format!("set_default_eq({what})"));
    }
    fn default_eq_note(&self) -> Option<String> {
        self.source("default_eq_note", |s| s.eq_note.clone())
    }
    fn bundled_eq_name(&self) -> Option<String> {
        self.source("bundled_eq_name", |s| {
            (!s.no_bundled_eq).then(|| "Multi-Q".to_owned())
        })
    }
    fn bundled_au_present(&self) -> bool {
        self.source("bundled_au_present", |s| !s.no_bundled_au)
    }
    fn presets_folder(&self) -> Result<String, VizError> {
        Self::scripted(&mut self.st(), "presets_folder")?;
        Ok("/presets".into())
    }
    /// Logged even when refused, so a test sees what was asked.
    fn install_multiq(&self, dest: Option<String>, replace: bool) -> Result<String, VizError> {
        let mut s = self.st();
        s.calls.push(format!("install_multiq({dest:?},{replace})"));
        s.read_threads
            .entry("install_multiq".to_owned())
            .or_default()
            .push(std::thread::current().id());
        Self::scripted(&mut s, "install_multiq")?;
        Ok(format!(
            "{}/Multi-Q.component",
            dest.unwrap_or_else(|| "/Library/Audio/Plug-Ins/Components".into())
        ))
    }
    fn eq_choices(&self) -> Vec<CatalogRowFfi> {
        self.source("eq_choices", |s| s.eq_choices.clone())
    }
    fn surfaces_load(&self) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "surfaces_load")?;
        s.calls.push("surfaces_load".into());
        Ok(())
    }
    fn surface_list(&self) -> Vec<SurfaceRow> {
        self.source("surface_list", |s| s.surfaces.rows.clone())
    }
    fn surface_ports(&self) -> SurfacePortsRow {
        self.st().surfaces.port_reads += 1;
        self.source("surface_ports", |s| s.surfaces.ports.clone())
    }
    fn kontrol_ports(&self) -> SurfacePortsRow {
        self.source("kontrol_ports", |s| s.surfaces.kontrol.clone())
    }
    /// The lowest free ID; the row is connected, not answering, at
    /// position 0 when none is given.
    fn surface_add(
        &self,
        kind: SurfaceKindRow,
        input: &str,
        output: &str,
        position: Option<u8>,
    ) -> Result<u32, VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "surface_add")?;
        s.calls.push(format!(
            "surface_add({kind:?},{input},{output},{position:?})"
        ));
        let id = (0u32..)
            .find(|i| !s.surfaces.rows.iter().any(|r| r.id == *i))
            .unwrap_or_default();
        let row = SurfaceRow {
            id,
            kind,
            input: input.to_owned(),
            output: output.to_owned(),
            position: position.unwrap_or(0),
            connected: true,
            online: false,
            ignored: 0,
            driven: true,
        };
        let at = s.surfaces.rows.partition_point(|r| r.id < id);
        s.surfaces.rows.insert(at, row);
        s.surfaces
            .added
            .push((kind, input.to_owned(), output.to_owned(), position));
        Ok(id)
    }
    fn surface_remove(&self, id: u32) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "surface_remove")?;
        s.calls.push(format!("surface_remove({id})"));
        s.surfaces.rows.retain(|r| r.id != id);
        s.surfaces.removed.push(id);
        Ok(())
    }
    fn surfaces_state(&self) -> SurfaceStateRow {
        self.source("surfaces_state", |s| s.surfaces.state.clone())
    }
    fn command_maps(&self) -> Vec<CommandMapRow> {
        self.source("command_maps", |s| s.surfaces.maps.clone())
    }
    fn remove_command_map(&self, command: &str) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "remove_command_map")?;
        s.calls.push(format!("remove_command_map({command})"));
        s.surfaces.maps.retain(|m| m.command != command);
        s.surfaces.removed_maps.push(command.to_owned());
        Ok(())
    }
    fn learn_command(&self, id: &str) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "learn_command")?;
        s.calls.push(format!("learn_command({id})"));
        s.surfaces.learned.push(id.to_owned());
        Ok(())
    }
    fn cancel_learn(&self) {
        let mut s = self.st();
        s.calls.push("cancel_learn".into());
        s.surfaces.cancels += 1;
    }
    fn learn_state(&self) -> LearnStateRow {
        self.source("learn_state", |s| s.surfaces.learn.clone())
    }
    fn disable_plugins(&self, plugins: &[PluginRefRow]) -> Result<(), VizError> {
        let mut s = self.st();
        Self::scripted(&mut s, "disable_plugins")?;
        for p in plugins {
            s.calls.push(format!("disable_plugin({})", p.id));
            s.disabled.push((p.format, p.id.clone()));
        }
        Ok(())
    }
}

/// What a [`FakeCatalog`] answers and what it was asked (Swift
/// `FakeCatalog.swift`). Script it through [`FakeCatalog::state`].
#[derive(Debug, Default)]
pub struct FakeCatalogState {
    /// The catalog (`rows`; `browser` offers the usable ones of a kind).
    pub rows: Vec<CatalogRowFfi>,
    /// What `progress` answers: the front is taken while more follow,
    /// the last stays (empty: no scan running). `scan` does not change it.
    pub progress: VecDeque<ScanProgress>,
    /// What `take_problem` answers, each once.
    pub problems: VecDeque<String>,
    /// Every `scan(all)`.
    pub scans: Vec<bool>,
    /// Every `rescan(keys)`.
    pub rescans: Vec<Vec<PluginKey>>,
    /// Every `clear_blocklist(keys)`.
    pub cleared: Vec<Vec<PluginKey>>,
    /// Every `set_enabled(key, enabled)`.
    pub enabled_calls: Vec<(PluginKey, bool)>,
    /// Every `reveal_path(key)`.
    pub revealed: Vec<PluginKey>,
    /// How many times `rows` answered.
    pub rows_reads: usize,
    /// Refusals, every time while set; a refused call records nothing.
    pub fail_take_problem: Option<VizError>,
    pub fail_rows: Option<VizError>,
    pub fail_browser: Option<VizError>,
    pub fail_set_enabled: Option<VizError>,
    pub fail_clear_blocklist: Option<VizError>,
    pub fail_rescan: Option<VizError>,
    pub fail_scan: Option<VizError>,
    pub fail_progress: Option<VizError>,
    pub fail_reveal_path: Option<VizError>,
}

impl FakeCatalogState {
    fn current_progress(&self) -> ScanProgress {
        self.progress.front().cloned().unwrap_or(ScanProgress {
            running: false,
            done: 0,
            total: 0,
        })
    }
}

fn refuse(e: &Option<VizError>) -> Result<(), VizError> {
    e.clone().map_or(Ok(()), Err)
}

/// A scripted [`PluginCatalogCalls`](crate::plugins::PluginCatalogCalls)
/// that records every call. No disk, no scanner.
#[derive(Debug, Default)]
pub struct FakeCatalog(Mutex<FakeCatalogState>);

impl FakeCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    /// A catalog of `rows`.
    pub fn with_rows(rows: Vec<CatalogRowFfi>) -> Self {
        let c = Self::new();
        c.state().rows = rows;
        c
    }

    /// The script and the record.
    pub fn state(&self) -> std::sync::MutexGuard<'_, FakeCatalogState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl crate::plugins::PluginCatalogCalls for FakeCatalog {
    fn take_problem(&self) -> Result<Option<String>, VizError> {
        let mut s = self.state();
        refuse(&s.fail_take_problem)?;
        Ok(s.problems.pop_front())
    }
    fn rows(&self) -> Result<Vec<CatalogRowFfi>, VizError> {
        let mut s = self.state();
        refuse(&s.fail_rows)?;
        s.rows_reads += 1;
        Ok(s.rows.clone())
    }
    fn browser(&self, kind: PluginKindTag) -> Result<Vec<CatalogRowFfi>, VizError> {
        let s = self.state();
        refuse(&s.fail_browser)?;
        Ok(s.rows
            .iter()
            .filter(|r| r.kind == Some(kind) && r.status == PluginStatusRow::Ok && !r.format_off)
            .cloned()
            .collect())
    }
    fn set_enabled(&self, key: PluginKey, enabled: bool) -> Result<(), VizError> {
        let mut s = self.state();
        refuse(&s.fail_set_enabled)?;
        s.enabled_calls.push((key.clone(), enabled));
        // The preference is separate; a blocklisted or missing status
        // wins over it.
        for r in s.rows.iter_mut().filter(|r| same(&r.plugin, &key)) {
            r.enabled = enabled;
            if matches!(r.status, PluginStatusRow::Ok | PluginStatusRow::Disabled) {
                r.status = if enabled {
                    PluginStatusRow::Ok
                } else {
                    PluginStatusRow::Disabled
                };
            }
        }
        Ok(())
    }
    fn clear_blocklist(&self, keys: Vec<PluginKey>) -> Result<(), VizError> {
        let mut s = self.state();
        refuse(&s.fail_clear_blocklist)?;
        if s.current_progress().running {
            return Err(VizError::Engine {
                message: "a scan is already running".into(),
            });
        }
        // Like the real catalog: the entries go.
        for r in s
            .rows
            .iter_mut()
            .filter(|r| keys.iter().any(|k| same(&r.plugin, k)))
        {
            if matches!(r.status, PluginStatusRow::Blocklisted { .. }) {
                r.status = if r.enabled {
                    PluginStatusRow::Ok
                } else {
                    PluginStatusRow::Disabled
                };
            }
        }
        s.cleared.push(keys);
        Ok(())
    }
    fn rescan(&self, keys: Vec<PluginKey>) -> Result<(), VizError> {
        let mut s = self.state();
        refuse(&s.fail_rescan)?;
        s.rescans.push(keys);
        Ok(())
    }
    fn scan(&self, all: bool) -> Result<(), VizError> {
        let mut s = self.state();
        refuse(&s.fail_scan)?;
        s.scans.push(all);
        Ok(())
    }
    fn progress(&self) -> Result<ScanProgress, VizError> {
        let mut s = self.state();
        refuse(&s.fail_progress)?;
        let p = s.current_progress();
        if s.progress.len() > 1 {
            s.progress.pop_front();
        }
        Ok(p)
    }
    fn reveal_path(&self, key: PluginKey) -> Result<Option<String>, VizError> {
        let mut s = self.state();
        refuse(&s.fail_reveal_path)?;
        s.revealed.push(key.clone());
        if key.format == PluginFormatTag::Au {
            return Ok(None);
        }
        Ok(s.rows
            .iter()
            .find(|r| same(&r.plugin, &key))
            .map(|r| r.path.clone()))
    }
}

fn same(plugin: &PluginRefRow, key: &PluginKey) -> bool {
    plugin.format == key.format && plugin.id == key.id
}

/// A catalog row for `name` by `vendor` (Swift `catalogRow`,
/// `FakeCatalog.swift:66`): id `x.<name>` (the id [`slot_row`] gives a
/// slot of that name), version "1.0", path `/p/x.<name>`, on unless
/// `Disabled`.
pub fn catalog_row(
    name: &str,
    vendor: &str,
    format: PluginFormatTag,
    kind: PluginKindTag,
    status: PluginStatusRow,
) -> CatalogRowFfi {
    let id = format!("x.{name}");
    CatalogRowFfi {
        path: format!("/p/{id}"),
        plugin: PluginRefRow {
            format,
            id,
            name: name.into(),
            vendor: vendor.into(),
            version: "1.0".into(),
        },
        kind: Some(kind),
        enabled: status != PluginStatusRow::Disabled,
        status,
        format_off: false,
    }
}

// --- Co-Producer (slice 10l Task 1) -----------------------------------

/// Records what Settings › Co-Producer asked of the app (Swift
/// `FakeCoProducerSink`); never opens a socket or writes a file. Clones
/// share one record, so a test keeps a handle after boxing one.
///
/// Making one calls [`isolate_user_folders`]: on Windows, turning
/// Co-Producer on finds its socket folder under the local application-data
/// folder, which must not be the user's.
#[derive(Debug, Clone)]
pub struct FakeSink {
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    start_problem: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl Default for FakeSink {
    fn default() -> Self {
        isolate_user_folders();
        Self {
            calls: Default::default(),
            start_problem: Default::default(),
        }
    }
}

/// Windows: points the per-user folders' overrides
/// (`VIZDAW_LOCAL_APP_DATA`, `VIZDAW_ROAMING_APP_DATA` and `VIZDAW_MUSIC`,
/// read by `core_fsafe`) at this test process's own folders under the
/// temporary folder, once per process and always to the same values, so a
/// test never makes a socket folder, preferences or support folder in the
/// user's profile. Unix: nothing (the socket is in the support folder the
/// test gives).
pub fn isolate_user_folders() {
    #[cfg(windows)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let root = std::env::temp_dir().join(format!("vizdaw-test-{}", std::process::id()));
            for (var, sub) in [
                (core_fsafe::LOCAL_APP_DATA_VAR, "local"),
                (core_fsafe::ROAMING_APP_DATA_VAR, "roaming"),
                (core_fsafe::MUSIC_VAR, "music"),
            ] {
                // SAFETY: set once per process, before the first test
                // reads it, and never changed after; std serialises its
                // own environment access on Windows.
                unsafe { std::env::set_var(var, root.join(sub)) };
            }
        });
    }
}

impl FakeSink {
    /// A sink that listens.
    pub fn new() -> Self {
        Self::default()
    }

    /// What `start` answers: None listens.
    pub fn set_start_problem(&self, why: Option<&str>) {
        *self.start_problem.lock().unwrap() = why.map(str::to_owned);
    }

    /// "start <path>", "stop" and "markOff <bool>", in order.
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl crate::co_producer::CoProducerSink for FakeSink {
    fn start(&mut self, path: &std::path::Path) -> Option<String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("start {}", path.display()));
        self.start_problem.lock().unwrap().clone()
    }

    fn stop(&mut self) {
        self.calls.lock().unwrap().push("stop".into());
    }

    fn mark_off(&mut self, off: bool) {
        self.calls.lock().unwrap().push(format!("markOff {off}"));
    }
}

impl crate::co_producer::CodeFacts {
    /// A valid, signed, hardened process with the given facts (Swift
    /// `CodeFacts.fake`).
    pub fn fake(
        pid: i32,
        parent: i32,
        team: Option<&str>,
        identifier: Option<&str>,
        path: Option<&str>,
        launch: &[&str],
    ) -> Self {
        Self {
            pid,
            parent,
            started: 1_000 + pid as u64,
            valid: true,
            team: team.map(str::to_owned),
            identifier: identifier.map(str::to_owned),
            cdhash: Some(vec![0x01]),
            hardened: true,
            get_task_allow: false,
            path: path.map(str::to_owned),
            app_bundle: None,
            launch: launch.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    /// These facts with `change` made.
    pub fn with(mut self, change: impl FnOnce(&mut Self)) -> Self {
        change(&mut self);
        self
    }
}

/// The facts `ClientIdentity::decide` reads, made up per test (Swift
/// `FakeClientFacts`): no signature check, no real process. Every app name
/// here is invented.
pub struct FakeClientFacts {
    /// The peer, by the pid in its audit token's word 5.
    pub peers: std::collections::HashMap<i32, crate::co_producer::CodeFacts>,
    /// Every other process, by pid.
    pub processes: std::collections::HashMap<i32, crate::co_producer::CodeFacts>,
    /// A start time a pid reports from its second read on (pid reuse).
    pub later_start: std::collections::HashMap<i32, u64>,
    /// VizDAW's own `vizdaw-mcp` hash.
    pub mcp_hash: Option<Vec<u8>>,
    /// Bundle display names, by app path.
    pub names: std::collections::HashMap<std::path::PathBuf, String>,
    reads: std::sync::Mutex<std::collections::HashMap<i32, u32>>,
}

impl Default for FakeClientFacts {
    fn default() -> Self {
        Self {
            peers: Default::default(),
            processes: Default::default(),
            later_start: Default::default(),
            mcp_hash: Some(Self::OUR_HASH.to_vec()),
            names: Default::default(),
            reads: Default::default(),
        }
    }
}

impl FakeClientFacts {
    /// VizDAW's own `vizdaw-mcp` hash.
    pub const OUR_HASH: [u8; 3] = [0xAB, 0xCD, 0x01];
    /// Some other program's hash.
    pub const OTHER_HASH: [u8; 2] = [0x12, 0x34];
    /// The helper app's team.
    pub const TEAM: &'static str = "ABCDE12345";
    /// The helper app's executable.
    pub const APP_PATH: &'static str = "/Applications/Helper Chat.app/Contents/MacOS/Helper Chat";
    /// The helper app's bundle.
    pub const APP: &'static str = "/Applications/Helper Chat.app";
    /// The helper's helper process.
    pub const HELPER_PATH: &'static str = "/Applications/Helper Chat.app/Contents/Frameworks/Helper Chat Helper.app/Contents/MacOS/Helper Chat Helper";
    /// `vizdaw-mcp`'s pid.
    pub const MCP_PID: i32 = 500;
    /// The helper process's pid.
    pub const HELPER_PID: i32 = 400;
    /// The app's pid.
    pub const APP_PID: i32 = 300;
    /// A command-line client of the socket: not VizDAW's `vizdaw-mcp`.
    pub const CLI_PID: i32 = 600;
    /// The command-line client's path.
    pub const CLI_PATH: &'static str = "/usr/local/bin/helper-cli";

    /// The good chain: VizDAW's own `vizdaw-mcp`, under a helper of team
    /// ABCDE12345, under `/Applications/Helper Chat.app` (the same team,
    /// "com.example.chat", hardened), whose parent is 1.
    pub fn good_chain() -> Self {
        use crate::co_producer::CodeFacts;
        let mut f = Self::default();
        f.peers.insert(Self::MCP_PID, Self::mcp(Self::HELPER_PID));
        f.processes.insert(
            Self::HELPER_PID,
            CodeFacts::fake(
                Self::HELPER_PID,
                Self::APP_PID,
                Some(Self::TEAM),
                Some("com.example.chat.helper"),
                Some(Self::HELPER_PATH),
                &["Helper Chat Helper", "--type=utility"],
            ),
        );
        f.processes.insert(
            Self::APP_PID,
            CodeFacts::fake(
                Self::APP_PID,
                1,
                Some(Self::TEAM),
                Some("com.example.chat"),
                Some(Self::APP_PATH),
                &[Self::APP_PATH, "HOME=/Users/composer"],
            )
            .with(|c| c.app_bundle = Some(Self::APP.into())),
        );
        f.processes.insert(
            1,
            CodeFacts::fake(
                1,
                0,
                None,
                Some("com.example.launchd"),
                Some("/sbin/launchd"),
                &["/sbin/launchd"],
            ),
        );
        f.names.insert(Self::APP.into(), "Helper Chat".into());
        f.peers.insert(
            Self::CLI_PID,
            CodeFacts::fake(
                Self::CLI_PID,
                350,
                None,
                Some("helper-cli"),
                Some(Self::CLI_PATH),
                &["helper-cli"],
            )
            .with(|c| c.cdhash = Some(Self::OTHER_HASH.to_vec())),
        );
        f
    }

    /// VizDAW's own `vizdaw-mcp`, child of `parent`.
    pub fn mcp(parent: i32) -> crate::co_producer::CodeFacts {
        crate::co_producer::CodeFacts::fake(
            Self::MCP_PID,
            parent,
            None,
            Some("vizdaw-mcp"),
            Some("/Applications/VizDAW.app/Contents/MacOS/vizdaw-mcp"),
            &["vizdaw-mcp"],
        )
        .with(|c| c.cdhash = Some(Self::OUR_HASH.to_vec()))
    }

    /// The audit token of `pid`, as the socket reads it.
    pub fn token(pid: i32) -> Vec<u32> {
        vec![1, 2, 3, 4, 5, pid as u32, 7, 8]
    }

    /// The peer row of `pid` on connection `conn`.
    pub fn peer_row(pid: i32, conn: u64) -> vizdaw_ffi::control::PeerRow {
        vizdaw_ffi::control::PeerRow {
            conn,
            audit_token: Self::token(pid),
        }
    }

    /// These facts with `change` made.
    pub fn with(mut self, change: impl FnOnce(&mut Self)) -> Self {
        change(&mut self);
        self
    }

    fn read(
        &self,
        table: &std::collections::HashMap<i32, crate::co_producer::CodeFacts>,
        pid: i32,
    ) -> Option<crate::co_producer::CodeFacts> {
        let f = table.get(&pid)?.clone();
        let mut reads = self.reads.lock().unwrap();
        let n = reads.entry(pid).or_insert(0);
        *n += 1;
        match self.later_start.get(&pid) {
            Some(later) if *n > 1 => Some(f.with(|c| c.started = *later)),
            _ => Some(f),
        }
    }
}

impl crate::co_producer::ClientFacts for FakeClientFacts {
    fn peer(&self, audit_token: &[u32]) -> Option<crate::co_producer::CodeFacts> {
        if audit_token.len() != 8 {
            return None;
        }
        self.read(&self.peers, audit_token[5] as i32)
    }

    fn process(&self, pid: i32) -> Option<crate::co_producer::CodeFacts> {
        self.read(&self.processes, pid)
    }

    fn bundled_mcp_hash(&self) -> Option<Vec<u8>> {
        self.mcp_hash.clone()
    }

    fn bundle_name(&self, app: &std::path::Path) -> Option<String> {
        self.names.get(app).cloned()
    }
}

/// A [`MetricsRecording`](crate::co_producer::metrics::MetricsRecording)
/// that writes nothing and keeps every call in a log shared by its clones.
#[derive(Clone, Default)]
pub struct FakeRecorder {
    /// Every call, in order ("sample", "undo", "step <label>", "menu",
    /// "flush", "close", "clear", "clearAndDeleteAll").
    pub log: Arc<Mutex<Vec<String>>>,
    /// What `problem()` answers.
    pub problem_answer: Arc<Mutex<Option<String>>>,
    /// What `clear_and_delete_all` fails with.
    pub delete_error: Arc<Mutex<Option<VizError>>>,
    /// Each sample's category and song name.
    pub samples: Arc<Mutex<Vec<SampleSeen>>>,
    /// Each note_menu: its length and chosen item.
    pub menus: Arc<Mutex<Vec<MenuSeen>>>,
}

/// A menu session as the fake recorder saw it: its length and chosen item.
pub type MenuSeen = (u64, Option<String>);

/// A sample as the fake recorder saw it: the category and the song's name.
pub type SampleSeen = (
    Option<vizdaw_ffi::metrics::MetricsCategoryRow>,
    Option<String>,
);

impl FakeRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The log so far.
    pub fn calls(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// Forgets the log.
    pub fn clear_log(&self) {
        self.log.lock().unwrap().clear();
    }

    fn push(&self, s: impl Into<String>) {
        self.log.lock().unwrap().push(s.into());
    }
}

impl crate::co_producer::metrics::MetricsRecording for FakeRecorder {
    fn problem(&self) -> Option<String> {
        self.problem_answer.lock().unwrap().clone()
    }
    fn sample(
        &self,
        _clock: vizdaw_ffi::metrics::MetricsClockRow,
        category: Option<vizdaw_ffi::metrics::MetricsCategoryRow>,
        song: Option<vizdaw_ffi::metrics::MetricsSongRow>,
    ) {
        self.samples
            .lock()
            .unwrap()
            .push((category, song.map(|s| s.name)));
        self.push("sample");
    }
    fn note_undo(
        &self,
        _clock: vizdaw_ffi::metrics::MetricsClockRow,
        _song: Option<vizdaw_ffi::metrics::MetricsSongRow>,
    ) {
        self.push("undo");
    }
    fn note_step(
        &self,
        _clock: vizdaw_ffi::metrics::MetricsClockRow,
        _song: Option<vizdaw_ffi::metrics::MetricsSongRow>,
        label: String,
    ) {
        self.push(format!("step {label}"));
    }
    fn note_menu(
        &self,
        _clock: vizdaw_ffi::metrics::MetricsClockRow,
        duration_ms: u64,
        chosen: Option<String>,
    ) {
        self.menus.lock().unwrap().push((duration_ms, chosen));
        self.push("menu");
    }
    fn flush(&self) -> Result<(), VizError> {
        self.push("flush");
        Ok(())
    }
    fn close(&self) -> Result<(), VizError> {
        self.push("close");
        Ok(())
    }
    fn clear(&self) {
        self.push("clear");
    }
    fn clear_and_delete_all(&self) -> Result<(), VizError> {
        self.push("clearAndDeleteAll");
        match self.delete_error.lock().unwrap().clone() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}
