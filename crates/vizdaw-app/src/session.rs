//! The slice of the core session the document model uses.

use std::collections::HashMap;
use std::sync::Arc;

use crate::looper::LooperLive;
use core_control::registry::ArgValue;
use core_dsp::looper::Press;
use vizdaw_ffi::SequenceTemplate;
use vizdaw_ffi::VizError;
use vizdaw_ffi::automation::{
    AutomationModeRow, AutomationSettingsRow, AutomationStateRow, GestureHolderRow,
    GesturePhaseRow, PreviewPointRow,
};
use vizdaw_ffi::blocks::{BlockRow, BlockRule};
use vizdaw_ffi::bundled::DefaultEqRow;
use vizdaw_ffi::chores::ExportPlanRow;
use vizdaw_ffi::co_producer::{CoProducerApproval, CoProducerRequestRow, PlannedRow, PreviewRow};
use vizdaw_ffi::control::{ControlArg, ExportWhatRow};
use vizdaw_ffi::creative::{CoProducerCurveRow, CoProducerNotesRow};
use vizdaw_ffi::drum::DrumLaneRow;
use vizdaw_ffi::edit::{EditCommand, MonitorModeRow, ViewFilterRow};
use vizdaw_ffi::events::{AutomationTargetRow, LaneEvents, MarkerRow, SequenceInfo};
use vizdaw_ffi::host::InputDeviceRow;
use vizdaw_ffi::live::InputChannelsRow;
use vizdaw_ffi::looper::{LooperRow, ToTrackReport};
use vizdaw_ffi::mixer::{
    DestRow, LiveLoudnessRow, MidiMixRow, MixerLevels, MixerSnapshot, OutputPathRow, SendRow,
    SwatchRow,
};
use vizdaw_ffi::modify::{ModifyRow, ModifyTemplateRow};
use vizdaw_ffi::pattern::{PatternHitRow, PatternReadRow, PatternRow};
use vizdaw_ffi::record::{RecordSpecRow, RecordStateRow, RecoveredFileRow};
use vizdaw_ffi::rescue::RescuedRecordingsRow;
use vizdaw_ffi::selection::{SelectionRow, TickRange};
use vizdaw_ffi::session::CopiesSizeRow;
use vizdaw_ffi::session::NotesRow;
use vizdaw_ffi::session::Session;
use vizdaw_ffi::session::co_producer_mixer::CoProducerParamsRow;
use vizdaw_ffi::snapshot::ParamRow;
use vizdaw_ffi::snapshot::{DocSnapshot, LaneRow, PluginFormatTag, PluginRefRow, TransportState};
use vizdaw_ffi::starter::CoProducerStarterRow;
use vizdaw_ffi::step::{StepInputRow, StepResultRow, StepStateRow};
use vizdaw_ffi::surfaces::{
    CommandMapRow, LearnMapRow, LearnModeRow, LearnSourceRow, LearnStateRow, SurfaceEventRow,
    SurfaceKindRow, SurfacePortsRow, SurfaceRow, SurfaceStateRow,
};
use vizdaw_ffi::synth::MeasureRow;
use vizdaw_ffi::track_plays::TrackPlaysRow;
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_ffi::{
    AafExportRequestRow, AafImportRequestRow, AafInfoRow, AudioSettingsRow, BounceCheckRow,
    BounceRequestRow, BounceResultRow, BounceSettingsRow, ClipExportRequestRow, ClipNamesRow,
    DawprojectExportRequestRow, DawprojectImportRequestRow, DawprojectInfoRow,
    DawprojectMergeRequestRow, ExternalEditRow, ExternalEditStateRow, ForDawCheckRow,
    ForDawRequestRow, ImportTargetRow, JobRow, MediaRow, MidiFileInfoRow, MidiImportRequestRow,
    OpenOptions, PresetDone, PresetFrom, PresetWork, ProjectFormatRow, ProjectInfoRow,
    RecoveryInfo, ReportRow, SmfExportRequestRow, SnapshotRow, SongInfoRow, StemsImportRequestRow,
    StemsInfoRow,
};
use vizdaw_ffi::{BuiltinSound, CatalogRowFfi, EditorResize, EditorSize};
use vizdaw_ffi::{ClickRow, InputInfoRow, NoteInRow, OverviewRows};
use vizdaw_ffi::{InPlaceCheckRow, InPlaceReportRow, InPlaceRequestRow};

/// What a plugin timer tick brought (the core's `IdleUpdate`, the parts
/// the app reads).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IdleNews {
    /// The document, when plugin-UI gestures became undo steps.
    pub snapshot: Option<DocSnapshot>,
    /// Slots finished loading, failed, restarted or came back: the mixer
    /// is read again.
    pub slots_changed: bool,
    /// The media rows changed (a job finished, media went offline).
    pub media_changed: bool,
    /// Plug-ins still loading; `None` when the tick did not look.
    pub plugins_loading: Option<u32>,
    /// Slots whose parameter list or values changed outside a gesture:
    /// their windows read them again.
    pub params_changed: Vec<u64>,
    /// Open editors that asked for a new size (points), the latest per
    /// slot: their windows follow.
    pub editor_resize: Vec<EditorResize>,
    /// New problem lines (a file not moved to the Trash, a failed
    /// autosave).
    pub problems: Vec<String>,
    /// Some overview or sample window became available: waveforms that
    /// answered `Pending` or `Coarse` are asked again.
    pub overviews_changed: bool,
}

/// What the app logic needs from a core session. The real `Session`
/// implements it; tests use a scripted fake.
pub trait DocSession: Send + Sync {
    /// The current package path, `None` when untitled.
    fn path(&self) -> Result<Option<String>, VizError>;
    fn save(&self) -> Result<(), VizError>;
    fn save_as(&self, path: String) -> Result<(), VizError>;
    fn snapshot(&self) -> Result<DocSnapshot, VizError>;
    fn undo(&self) -> Result<DocSnapshot, VizError>;
    fn redo(&self) -> Result<DocSnapshot, VizError>;
    fn transport(&self) -> Result<TransportState, VizError>;
    fn play(&self, seq: u64) -> Result<(), VizError>;
    fn play_from(&self, seq: u64, from: i64, to: Option<i64>) -> Result<(), VizError>;
    fn stop(&self) -> Result<(), VizError>;
    fn locate(&self, tick: i64) -> Result<(), VizError>;
    fn close(&self) -> Result<(), VizError>;
    /// The live unsaved state (the snapshot's flag can lag behind).
    fn has_unsaved_changes(&self) -> Result<bool, VizError>;
    /// A plugin timer tick: the new document when gestures became undo
    /// steps, and whether the slots changed.
    fn idle(&self) -> Result<IdleNews, VizError>;
    fn lanes(&self, seq: u64) -> Result<Vec<LaneRow>, VizError>;
    /// Where every track plays (the mixer's hidden channels).
    fn track_plays(&self) -> Result<Vec<TrackPlaysRow>, VizError>;
    fn new_track(
        &self,
        seq: u64,
        kind: TrackKindRow,
        after: Option<u64>,
    ) -> Result<DocSnapshot, VizError>;
    fn duplicate_track(&self, seq: u64, lane: u64) -> Result<DocSnapshot, VizError>;
    /// A new sequence named `name` from `template`, as one undo step.
    fn new_sequence_from_template(
        &self,
        name: String,
        template: SequenceTemplate,
    ) -> Result<DocSnapshot, VizError>;
    /// Make Mine (plan 8b Ruling 1): the composer takes over Co-Producer's
    /// track `lane`, its strip and that strip's sends and plug-ins (one
    /// undo step "Make Mine").
    fn make_mine_track(&self, seq: u64, lane: u64) -> Result<DocSnapshot, VizError>;
    /// Make Mine on Co-Producer's strip `strip`, its sends and plug-ins.
    fn make_mine_strip(&self, strip: u64) -> Result<DocSnapshot, VizError>;
    fn edit(&self, cmd: EditCommand) -> Result<DocSnapshot, VizError>;
    /// [`DocSession::edit`] through a view's filter: what it hides is
    /// left alone (a list-opened Modify panel, Modify Again).
    fn edit_filtered(
        &self,
        cmd: EditCommand,
        filter: Option<ViewFilterRow>,
    ) -> Result<DocSnapshot, VizError>;
    /// The saved select-and-modify templates, by name.
    fn modify_templates(&self) -> Result<Vec<ModifyTemplateRow>, VizError>;
    /// The modification Modify Again repeats, if any.
    fn last_modify(&self) -> Result<Option<ModifyRow>, VizError>;
    fn set_lane_mute(&self, seq: u64, lane: u64, mute: bool) -> Result<DocSnapshot, VizError>;
    fn selection(&self) -> Result<SelectionRow, VizError>;
    fn set_selection(&self, s: SelectionRow) -> Result<(), VizError>;
    /// Turns the loop (the whole sequence) on or off.
    fn set_loop(&self, on: bool) -> Result<(), VizError>;
    /// The marker nearest `tick` in the given direction.
    fn marker_step(&self, seq: u64, tick: i64, forward: bool) -> Result<Option<i64>, VizError>;
    /// One bar on or back; the new tick.
    fn transport_step_bar(&self, forward: bool) -> Result<i64, VizError>;
    /// A held key's bar step (landed by `transport_hold_end`).
    fn transport_key_step(&self, forward: bool) -> Result<i64, VizError>;
    /// A held button's wind by `quarters` (negative: back).
    fn transport_wind(&self, quarters: f64) -> Result<i64, VizError>;
    /// The end of a hold: lands an open pass once.
    fn transport_hold_end(&self) -> Result<i64, VizError>;
    /// The time span the selection covers in `seq`, if any.
    fn selection_span(&self, seq: u64) -> Result<Option<TickRange>, VizError>;
    /// What rulers and readouts need about `seq` (meter map, markers).
    fn sequence_info(&self, seq: u64) -> Result<SequenceInfo, VizError>;
    /// The regions and references of `seq` (track `lane` only, when given);
    /// `Model` for an unknown `seq` or `lane`. Read only.
    fn regions(
        &self,
        seq: u64,
        lane: Option<u64>,
    ) -> Result<Vec<vizdaw_ffi::regions_read::RegionReadRow>, VizError>;
    /// The tempo and meter maps and play settings of every sequence.
    fn document_read(&self) -> Result<vizdaw_ffi::regions_read::DocumentReadRow, VizError>;
    /// The arrangement blocks of one track.
    fn blocks(&self, seq: u64, lane: u64, rule: BlockRule) -> Result<Vec<BlockRow>, VizError>;
    /// Whether any track of `seq` holds loose events (ones no MIDI region
    /// owns), so the block rule still groups something.
    fn has_loose_events(&self, seq: u64) -> bool;
    /// Each repeat's span after looped MIDI region `region` on track
    /// `lane` of `seq` (MIDI regions Task 18).
    fn loop_ghosts(&self, seq: u64, lane: u64, region: u64) -> Result<Vec<TickRange>, VizError>;
    /// One track's events, in time order (the arrangement's note sketch).
    fn lane_events(&self, seq: u64, lane: u64) -> Result<LaneEvents, VizError>;
    /// The pattern of region `region`; `None` for an event without one.
    fn pattern(&self, region: u64) -> Result<Option<PatternRow>, VizError>;
    /// The hits of each pattern on the active take of a track, in the
    /// sequence's ticks: the first pass of a loop only, muted rows too.
    fn pattern_hits(&self, seq: u64, lane: u64) -> Result<Vec<PatternHitRow>, VizError>;
    /// Whether any take of the song holds a pattern.
    fn has_pattern(&self) -> bool;
    /// `pattern.get`: the pattern of region `region` in words.
    fn pattern_read(&self, region: u64) -> Result<PatternReadRow, VizError>;
    /// Sequence `seq`'s markers, in order.
    fn markers(&self, seq: u64) -> Result<Vec<MarkerRow>, VizError>;
    /// The destinations, with their return latency and MIDI mix.
    fn destinations(&self) -> Result<Vec<DestRow>, VizError>;
    /// The document's output paths, in id order (release-fixes Task 6:
    /// an audio track's output picker).
    fn output_paths(&self) -> Result<Vec<OutputPathRow>, VizError>;
    /// Opens an edit (a drag) that becomes one undo step named `label`.
    fn begin_edit(&self, label: &str) -> Result<(), VizError>;
    /// Inside an open edit: rewinds it and runs `cmd` (a drag's whole
    /// target so far).
    fn edit_gesture(&self, cmd: EditCommand) -> Result<DocSnapshot, VizError>;
    /// Closes the open edit as one undo step.
    fn end_edit(&self) -> Result<DocSnapshot, VizError>;
    /// Drops the open edit; the document is as it was before it.
    fn abort_edit(&self) -> Result<DocSnapshot, VizError>;
    /// Runs `cmds` as one undo step named `label`: all or none.
    fn edit_all(&self, label: &str, cmds: Vec<EditCommand>) -> Result<DocSnapshot, VizError>;
    /// Each tick's time in seconds under `seq`'s tempo map.
    fn seconds_at(&self, seq: u64, ticks: Vec<i64>) -> Result<Vec<f64>, VizError>;
    /// Each time's tick under `seq`'s tempo map.
    fn ticks_at(&self, seq: u64, seconds: Vec<f64>) -> Result<Vec<i64>, VizError>;
    /// The package's `ui.json` as the session holds it (`None`: none yet).
    fn ui_layout(&self) -> Result<Option<String>, VizError>;
    /// Hands `ui.json` to the session; the next save writes it.
    fn set_ui_layout(&self, json: String) -> Result<(), VizError>;
    /// Sounds (`on`) or releases `pitch` on destination `dest`, touching
    /// no document. False: this session does not hold the engine, or the
    /// loaded sequence does not play on `dest`.
    fn audition(&self, dest: u64, pitch: u8, velocity: u16, on: bool) -> Result<bool, VizError>;

    // The mixer (slice 6a).

    /// The whole mixer: strips in display order (master last), buses,
    /// groups and VCAs.
    fn mixer(&self) -> Result<MixerSnapshot, VizError>;
    /// The peaks since the last read, DSP load and faults; empty for a
    /// session that does not hold the engine.
    fn levels(&self) -> Result<MixerLevels, VizError>;
    fn loudness(&self) -> Result<LiveLoudnessRow, VizError>;
    fn reset_loudness(&self) -> Result<(), VizError>;
    /// A gesture phase on `target` from the mouse.
    fn gesture(&self, target: AutomationTargetRow, phase: GesturePhaseRow) -> Result<(), VizError>;
    /// A gesture phase from `holder`; `alone` moves the target without its
    /// group.
    fn gesture_as(
        &self,
        target: AutomationTargetRow,
        phase: GesturePhaseRow,
        holder: GestureHolderRow,
        alone: bool,
    ) -> Result<(), VizError>;
    /// The modes, the targets touched now and their values.
    fn automation_state(&self) -> Result<AutomationStateRow, VizError>;
    /// Sets `strips`' automation mode as one undo step.
    fn set_automation_mode(
        &self,
        strips: Vec<u64>,
        mode: AutomationModeRow,
    ) -> Result<DocSnapshot, VizError>;
    /// While playing, each target's heard value (dB, −1…1 for a pan);
    /// stopped, all `None`. At most 4096 targets.
    fn heard_values(&self, targets: Vec<AutomationTargetRow>)
    -> Result<Vec<Option<f64>>, VizError>;
    /// Runs a `mixer.*` (or group) registry command as one undo step.
    fn run_mixer(&self, id: &str, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError>;
    fn add_bus(&self, name: &str) -> Result<DocSnapshot, VizError>;
    /// A bus fed by a post-fader send from `strip`, one undo step "New Bus".
    fn new_bus_from(&self, strip: u64, name: &str) -> Result<DocSnapshot, VizError>;
    fn remove_bus(&self, strip: u64) -> Result<DocSnapshot, VizError>;
    fn rename_strip(&self, strip: u64, name: &str) -> Result<DocSnapshot, VizError>;
    /// Routes `strip` to `bus` (`None`: master).
    fn set_output(&self, strip: u64, bus: Option<u64>) -> Result<DocSnapshot, VizError>;
    /// A post-fader 0 dB send from `strip` to bus `target`, last.
    fn add_send(&self, strip: u64, target: u64) -> Result<DocSnapshot, VizError>;
    /// Replaces `strip`'s send `index` (counting from 0) with `send`.
    fn edit_send(&self, strip: u64, index: u32, send: SendRow) -> Result<DocSnapshot, VizError>;
    /// Removes `strip`'s send `index` (counting from 0).
    fn remove_send(&self, strip: u64, index: u32) -> Result<DocSnapshot, VizError>;
    fn set_strip_colour(
        &self,
        strip: u64,
        colour: Option<SwatchRow>,
    ) -> Result<DocSnapshot, VizError>;
    /// Releases every touch the control channel holds; how many.
    fn release_channel_touches(&self) -> Result<u32, VizError>;
    /// The app's selected strips, for the control surfaces.
    fn set_surface_selection(&self, strips: Vec<u64>) -> Result<(), VizError>;
    /// The first strip the app's shown mixer shows (`None`: no mixer
    /// shows), for the keyboards' banks.
    fn set_surface_mixer(&self, first: Option<u64>) -> Result<(), VizError>;

    // Slots and MIDI strips (slice 6b).

    /// Adds `plugin` to `strip`'s inserts at `index` (`None`: the end).
    fn add_insert(
        &self,
        strip: u64,
        index: Option<u32>,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError>;
    /// Adds a plug-in instrument destination named `name` playing
    /// `plugin`, with its instrument strip ("New Plugin Instrument…").
    fn add_plugin_instrument(
        &self,
        name: String,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError>;
    /// Makes destination `dest` play `plugin` (every track using it now
    /// plays the plug-in; one undo step).
    fn set_destination_plugin(
        &self,
        dest: u64,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError>;
    /// Removes insert `slot`.
    fn remove_insert(&self, slot: u64) -> Result<DocSnapshot, VizError>;
    /// Moves insert `slot` to position `index` of `strip`'s inserts.
    fn move_insert(&self, slot: u64, strip: u64, index: u32) -> Result<DocSnapshot, VizError>;
    fn set_bypass(&self, slot: u64, bypass: bool) -> Result<DocSnapshot, VizError>;
    /// Feeds `slot`'s sidechain from strip `source` (`None`: nothing).
    fn set_sidechain(&self, slot: u64, source: Option<u64>) -> Result<DocSnapshot, VizError>;
    /// Loads `plugin` into `strip`'s EQ slot, or empties it (`None`).
    fn set_eq(&self, strip: u64, plugin: Option<PluginRefRow>) -> Result<DocSnapshot, VizError>;
    /// Loads slots safe mode held off.
    fn load_plugins(&self, slots: Vec<u64>) -> Result<(), VizError>;
    /// The slots safe mode holds off.
    fn held_slots(&self) -> Result<Vec<u64>, VizError>;
    /// Sets an external destination's MIDI strip mix, one undo step.
    fn set_midi_mix(&self, dest: u64, mix: MidiMixRow) -> Result<DocSnapshot, VizError>;
    /// Destination `dest`'s MPE output (`None`: off), one undo step "Set
    /// Destination MPE" (plan 5g-2 Ruling 7).
    fn set_destination_mpe(
        &self,
        dest: u64,
        mpe: Option<vizdaw_ffi::mpe::MpeRow>,
    ) -> Result<DocSnapshot, VizError>;
    /// Track Synth on MIDI track `lane` of `seq` (plan 5c-2; spec §6.7),
    /// one undo step "Track Synth": the return recorded from device input
    /// `first` (0-based; and the next with `stereo`).
    fn track_synth(
        &self,
        seq: u64,
        lane: u64,
        first: u16,
        stereo: bool,
        arm_midi: bool,
        mute_after: bool,
    ) -> Result<DocSnapshot, VizError>;
    /// Sends a drag's volume and pan to `dest` without touching the
    /// document (`None` leaves that controller). False: nothing was sent.
    fn preview_midi_mix(
        &self,
        dest: u64,
        volume: Option<u8>,
        pan: Option<u8>,
    ) -> Result<bool, VizError>;

    // Files and jobs (slice 7a).

    /// The media pool, with offline items and use counts.
    fn media(&self) -> Result<Vec<MediaRow>, VizError>;
    /// Checks every media file again; true when the offline set changed.
    fn recheck_media(&self) -> Result<bool, VizError>;
    /// The project's format, its mismatched media and the device's rate.
    fn project_info(&self) -> Result<ProjectInfoRow, VizError>;
    /// Starts changing the project format (a `Format` job); the job ID.
    fn set_project_format(&self, format: ProjectFormatRow) -> Result<u64, VizError>;
    /// Starts converting media to the project format (a `Convert` job).
    fn convert_media(&self) -> Result<u64, VizError>;
    /// Starts converting media item `media` alone (a `Convert` job).
    fn convert_media_item(&self, media: u64) -> Result<u64, VizError>;
    /// Starts importing `paths` (an `Import` job); `target` places regions.
    fn import_audio(
        &self,
        paths: Vec<String>,
        target: Option<ImportTargetRow>,
    ) -> Result<u64, VizError>;
    /// Job `id`, applied first when it just finished.
    fn job(&self, id: u64) -> Result<JobRow, VizError>;
    /// Asks job `id` to stop (nothing it did is applied).
    fn cancel_job(&self, id: u64) -> Result<(), VizError>;
    /// Starts relinking media item `media` to `path` (a `Relink` job).
    fn relink_media(&self, media: u64, path: String) -> Result<u64, VizError>;
    /// Starts searching `folder` for offline media (a `Relink` job).
    fn search_media(&self, folder: String) -> Result<u64, VizError>;
    /// Starts a bounce (a `Bounce` job).
    fn bounce(&self, req: BounceRequestRow) -> Result<u64, VizError>;
    /// What `bounce` would do with `req` (nothing starts).
    fn bounce_check(&self, req: BounceRequestRow) -> Result<BounceCheckRow, VizError>;
    /// What bounce job `job` wrote, once it is done.
    fn bounce_result(&self, job: u64) -> Result<Option<BounceResultRow>, VizError>;
    /// What a MIDI file holds (slow: call it off the UI thread).
    fn midi_file_info(&self, path: String) -> Result<MidiFileInfoRow, VizError>;
    /// Starts a MIDI file import (an `ImportMidi` job).
    fn import_midi(&self, req: MidiImportRequestRow) -> Result<u64, VizError>;
    /// Starts a Standard MIDI File export (an `ExportMidi` job).
    fn export_midi(&self, req: SmfExportRequestRow) -> Result<u64, VizError>;
    /// The dry run of `export_midi`.
    fn export_midi_check(&self, req: SmfExportRequestRow) -> Result<ReportRow, VizError>;
    /// Starts a MIDI clip file export (an `ExportMidi` job).
    fn export_midi_clip(&self, req: ClipExportRequestRow) -> Result<u64, VizError>;
    /// The dry run of `export_midi_clip`.
    fn export_midi_clip_check(&self, req: ClipExportRequestRow) -> Result<ReportRow, VizError>;
    /// The file names a clip export into a folder writes, and those taken.
    fn export_midi_clip_names(&self, req: ClipExportRequestRow) -> Result<ClipNamesRow, VizError>;
    /// Starts an export for another DAW (an `ExportProject` job).
    fn export_for_daw(&self, req: ForDawRequestRow) -> Result<u64, VizError>;
    /// The dry run of `export_for_daw`.
    fn export_for_daw_check(&self, req: ForDawRequestRow) -> Result<ForDawCheckRow, VizError>;
    /// Starts a DAWproject export (an `ExportDawproject` job).
    fn export_dawproject(&self, req: DawprojectExportRequestRow) -> Result<u64, VizError>;
    /// The dry run of `export_dawproject`.
    fn export_dawproject_check(
        &self,
        req: DawprojectExportRequestRow,
    ) -> Result<ReportRow, VizError>;
    /// Starts a DAWproject import into this (new) project (an
    /// `ImportProject` job).
    fn import_dawproject(&self, req: DawprojectImportRequestRow) -> Result<u64, VizError>;
    /// The file name a DAWproject export of `seq` suggests.
    fn dawproject_name(&self, seq: u64) -> Result<String, VizError>;
    /// The project's DAWproject snapshots, newest first (slow).
    fn dawproject_snapshots(&self) -> Result<Vec<SnapshotRow>, VizError>;
    /// Starts a DAWproject merge (a `MergeDawproject` job).
    fn merge_dawproject(&self, req: DawprojectMergeRequestRow) -> Result<u64, VizError>;
    /// Applies the merge job `job` holds; its report.
    fn confirm_merge(&self, job: u64) -> Result<ReportRow, VizError>;
    /// Drops the merge job `job` holds.
    fn cancel_merge(&self, job: u64) -> Result<(), VizError>;
    /// Starts an AAF export (an `ExportAaf` job).
    fn export_aaf(&self, req: AafExportRequestRow) -> Result<u64, VizError>;
    /// The dry run of `export_aaf`.
    fn export_aaf_check(&self, req: AafExportRequestRow) -> Result<ReportRow, VizError>;
    /// Starts an AAF import (an `ImportAaf` job).
    fn import_aaf(&self, req: AafImportRequestRow) -> Result<u64, VizError>;
    /// Starts importing a folder of stems into this new project (an
    /// `ImportStems` job).
    fn import_stems(&self, req: StemsImportRequestRow) -> Result<u64, VizError>;
    /// The folder name an AAF export of `seq` suggests.
    fn aaf_folder_name(&self, seq: u64) -> Result<String, VizError>;
    /// The report of the last import or export job, if any.
    fn interchange_report(&self) -> Result<Option<ReportRow>, VizError>;
    fn song_info(&self) -> Result<SongInfoRow, VizError>;
    /// Sets the song info, one undo step "Set Song Info".
    fn set_song_info(&self, info: SongInfoRow) -> Result<DocSnapshot, VizError>;
    /// The recordings offered for recovery.
    fn recovered_files(&self) -> Result<Vec<RecoveredFileRow>, VizError>;
    /// Answers the recovery offer (`import`: onto new tracks).
    fn recover_recordings(&self, import: bool) -> Result<DocSnapshot, VizError>;
    /// How many Co-Producer copies the project keeps, and their bytes.
    fn co_producer_copies_size(&self) -> Result<CopiesSizeRow, VizError>;
    /// The project's ID (its record's head), if it has one.
    fn project_id(&self) -> Result<Option<String>, VizError>;
    /// Whether the project keeps the snapshot of export `export_id` (one
    /// lstat).
    fn has_snapshot(&self, export_id: String) -> Result<bool, VizError>;

    // Recording, step entry and the click (slice 8a).

    /// Starts a record pass on `seq` (`Model` when nothing armed has an
    /// input; `Busy` while recording, an edit is open, a format change is
    /// waiting or the disk is almost full).
    fn record(&self, seq: u64, spec: RecordSpecRow) -> Result<(), VizError>;
    /// `record.keep_pass`: keeps the loop passes completed so far.
    fn keep_pass(&self) -> Result<(), VizError>;
    /// `record.discard_pass`: drops the loop passes since the last keep.
    fn discard_pass(&self) -> Result<(), VizError>;
    /// What recording is doing (`state.get record`).
    fn record_state(&self) -> Result<RecordStateRow, VizError>;
    /// `columns` columns of the take `lane` is recording, over file frames
    /// `[from, to)`.
    fn recording_waveform(
        &self,
        lane: u64,
        from: u64,
        to: u64,
        columns: u32,
    ) -> Result<OverviewRows, VizError>;
    /// `columns` columns (1–8192) of audio region `event` over ticks
    /// `[from_tick, to_tick)`, with its gain and fades applied by the
    /// core (a memory lookup; still never called on the UI thread).
    fn region_waveform(
        &self,
        event: u64,
        from_tick: i64,
        to_tick: i64,
        columns: u32,
    ) -> Result<OverviewRows, VizError>;
    /// `columns` columns (1–8192) of media item `media` over frames
    /// `[from_frame, to_frame)` (cut to the file); never waits for a file:
    /// what is not loaded answers `Pending` (the Audio Editor's waveform).
    fn overview(
        &self,
        media: u64,
        from_frame: u64,
        to_frame: u64,
        columns: u32,
    ) -> Result<OverviewRows, VizError>;
    /// The gain the engine plays across region `event`, one value per
    /// column of media frames `[from_frame, to_frame)` (0 outside the
    /// region); needs no file.
    fn region_envelope(
        &self,
        event: u64,
        from_frame: u64,
        to_frame: u64,
        columns: u32,
    ) -> Result<Vec<f32>, VizError>;
    /// Normalize: each region among `events` so its loudest sample
    /// reaches `peak_db` (−96…0 dBFS), one undo step; `Busy` while an
    /// overview is still being built.
    fn normalize_regions(&self, events: Vec<u64>, peak_db: f32) -> Result<DocSnapshot, VizError>;
    /// [`Session::normalize_regions_joined`]: Co-Producer's Normalize
    /// lands in its open request (gap slice Task 17).
    fn normalize_regions_joined(
        &self,
        events: Vec<u64>,
        peak_db: f32,
        co_producer: bool,
    ) -> Result<DocSnapshot, VizError>;
    /// [`Session::co_producer_acting`].
    fn co_producer_acting(&self) -> bool;
    /// Open in External Editor: writes region `event`'s span as a WAV
    /// copy under `Media/Edits` and keeps it as the region's copy while
    /// the project is open.
    fn open_external(&self, event: u64) -> Result<ExternalEditRow, VizError>;
    /// What Reload finds for region `event`: its copy, a copy that is
    /// gone, or no external edit.
    fn external_edit(&self, event: u64) -> Result<ExternalEditStateRow, VizError>;
    /// Starts importing region `event`'s copy at `path` (an External Edit
    /// job): its ID. `Busy` while a media job is unapplied.
    fn apply_external_edit(&self, event: u64, path: String) -> Result<u64, VizError>;
    /// The frame of `media` nearest `frame` where the signal crosses zero,
    /// within `radius` frames each side (`frame` when none is found).
    fn zero_crossing(&self, media: u64, frame: u64, radius: u64) -> Result<u64, VizError>;
    /// The recordings offered for recovery (package-relative paths).
    fn recovered_recordings(&self) -> Result<Vec<String>, VizError>;
    /// Moves record arm to the next or previous track, one undo step
    /// "Move Record Arm" (`Model` at either end).
    fn move_record_arm(&self, seq: u64, forward: bool) -> Result<DocSnapshot, VizError>;
    /// The project's metronome settings.
    fn click(&self) -> Result<ClickRow, VizError>;
    /// Runs `transport.click`, `transport.set_click_level` or
    /// `transport.set_click_mode` with the channel's arguments.
    fn run_click(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError>;
    /// One step entry `input` on `lane` of `seq` from `state`.
    fn step_entry(
        &self,
        seq: u64,
        lane: u64,
        state: StepStateRow,
        input: StepInputRow,
    ) -> Result<StepResultRow, VizError>;
    /// Runs a note or marker chore (`marker.add`, …) as one undo step.
    fn run_chore(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError>;
    /// Runs one of the translator table's commands (gap slice Task 2) as
    /// one undo step, built as Co-Producer's preview builds it.
    fn run_translated(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError>;
    /// What the audio input offers while this document holds the engine.
    fn input_info(&self) -> Result<InputInfoRow, VizError>;
    /// Each input channel's peak since the last call, linear.
    fn input_levels(&self) -> Result<Vec<f32>, VizError>;
    /// Feeds MIDI `bytes` as if source `port` sent them now
    /// (`midi.inject`): true when something took them.
    fn inject_midi(&self, port: String, bytes: Vec<u8>) -> Result<bool, VizError>;
    /// Whether a Save made while recording saves again once the pass
    /// lands.
    fn saves_after_pass(&self) -> Result<bool, VizError>;
    /// After a save, before the document closes: what its loopers recorded
    /// is waited for and saved too. The error says which loop is not.
    fn save_loops(&self) -> Result<(), VizError>;
    /// Don't Save on a recording song: the owed save is dropped.
    fn cancel_save_after_pass(&self) -> Result<(), VizError>;
    /// Why Save As would be refused before its panel opens, if it would.
    fn save_as_refusal(&self) -> Result<Option<String>, VizError>;

    // Plug-in windows (host H2).

    /// Slot `slot`'s parameters with their values (empty while it is not
    /// running).
    fn params(&self, slot: u64) -> Result<Vec<ParamRow>, VizError>;
    /// The presets for slot `slot` and the one it shows. It reads no files:
    /// the user's are those listed last.
    fn plugin_presets(&self, slot: u64) -> Result<vizdaw_ffi::PluginPresetsRow, VizError>;
    /// Lists the user's presets for slot `slot` again.
    ///
    /// This and the four after it only begin. [`PresetWork::run`] reads or
    /// writes the files, on the background executor, as it may take
    /// seconds; [`DocSession::preset_finish`] then takes the result, on the
    /// main thread.
    fn preset_list(&self, slot: u64) -> Result<PresetWork, VizError>;
    /// Loads a preset (see [`Session::preset_load`]).
    fn preset_load(
        &self,
        slot: u64,
        name: String,
        from: Option<PresetFrom>,
        mark: Option<String>,
    ) -> Result<PresetWork, VizError>;
    /// Saves the slot's sound as the user's preset `name`; `replace` is the
    /// mark of the one to replace.
    fn preset_save(
        &self,
        slot: u64,
        name: String,
        replace: Option<String>,
    ) -> Result<PresetWork, VizError>;
    /// Renames one of the user's presets.
    fn preset_rename(
        &self,
        slot: u64,
        name: String,
        to: String,
        mark: String,
    ) -> Result<PresetWork, VizError>;
    /// Moves one of the user's presets to the Trash.
    fn preset_delete(&self, slot: u64, name: String, mark: String) -> Result<PresetWork, VizError>;
    /// Begins preset command `id`, which names the preset (see
    /// [`Session::preset_command`]).
    fn preset_command(&self, id: &str, args: &[(String, ArgValue)])
    -> Result<PresetWork, VizError>;
    /// The folder of the user's presets for the plug-in in slot `slot`;
    /// made if missing. Call it off the main thread.
    fn presets_folder(&self, slot: u64) -> Result<String, VizError>;
    /// Takes the result of preset work into the song. Ask for
    /// [`DocSession::plugin_presets`] again after it, also after an error.
    fn preset_finish(&self, done: PresetDone) -> Result<DocSnapshot, VizError>;
    /// The looper in slot `slot`, as the song has it and as it sounds now;
    /// none for any other plug-in.
    fn looper(&self, _slot: u64) -> Option<(LooperRow, LooperLive)> {
        None
    }
    /// A press on looper `slot`, made at `host_time_ns` on the host clock
    /// (0: now).
    fn looper_press(&self, slot: u64, press: Press, host_time_ns: u64) -> Result<(), VizError>;
    /// Starts putting loop `loop_` (0 is Loop 1) of looper `slot` on a new
    /// track, or with `split` on one for each layer (a `LoopToTrack` job).
    /// The playhead counts as it was at `host_time_ns` (0: now).
    fn looper_to_track(
        &self,
        slot: u64,
        loop_: u8,
        split: bool,
        host_time_ns: u64,
    ) -> Result<u64, VizError>;
    /// What such a job made, once it is done.
    fn looper_to_track_report(&self, job: u64) -> Result<Option<ToTrackReport>, VizError>;
    /// What Bounce in Place would do with `r`, and whether it can run now.
    fn bounce_in_place_check(&self, r: InPlaceRequestRow) -> Result<InPlaceCheckRow, VizError>;
    /// Starts it (a `BounceInPlace` job). `without_missing` says yes to the
    /// check's question.
    fn bounce_in_place(&self, r: InPlaceRequestRow, without_missing: bool)
    -> Result<u64, VizError>;
    /// What such a job added, once it has landed.
    fn bounce_in_place_report(&self, job: u64) -> Option<InPlaceReportRow>;
    /// Runs looper command `id`, a change to the song, with every argument
    /// given: one undo step, or part of the open edit.
    fn looper_change(&self, id: &str, args: &[(String, ArgValue)])
    -> Result<DocSnapshot, VizError>;
    /// A bus named `name` with loop `loop_` (0 is Loop 1) of looper `slot`
    /// sent to it, one undo step "New Bus".
    fn new_bus_for_loop(&self, slot: u64, loop_: u8, name: &str) -> Result<DocSnapshot, VizError>;
    /// Opens slot `slot`'s editor in the view at address `parent` (an
    /// `NSView *` or an X11 window id, kept alive until `close_editor`
    /// succeeds) at window scale `scale`; its size in points. `Busy`
    /// "editor opening" (an editor still on its way) or a busy host: the
    /// window calls again on its tick. "editor unavailable: …" when it has
    /// none.
    fn open_editor(&self, slot: u64, parent: u64, scale: f64) -> Result<EditorSize, VizError>;
    /// Asks slot `slot`'s editor for a new size (points); what it took.
    fn resize_editor(&self, slot: u64, width: u32, height: u32) -> Result<EditorSize, VizError>;
    /// Hides slot `slot`'s editor, ends its gestures and drops a resize it
    /// asked for. `Busy`: the parent view stays alive and the call is
    /// retried.
    fn close_editor(&self, slot: u64) -> Result<(), VizError>;
    /// Records slot `slot`'s window as open or closed (saved with the
    /// project).
    fn set_window_open(&self, slot: u64, open: bool) -> Result<(), VizError>;
    /// The windows saved open whose slot still exists.
    fn open_windows(&self) -> Result<Vec<u64>, VizError>;
    /// Sets Built-in Synth `dest`'s sound, one undo step "Set Built-in
    /// Synth Sound".
    fn set_builtin_sound(&self, dest: u64, sound: BuiltinSound) -> Result<(), VizError>;

    // Control surfaces and MIDI learn (slice 9d).

    /// Makes this session the one the surfaces drive (the app's command
    /// target; called when the front document changes).
    fn focus_surfaces(&self) -> Result<(), VizError>;
    /// The document's record count-in is on: a keyboard lights its
    /// Count-in button by it.
    fn set_surface_count_in(&self, on: bool) -> Result<(), VizError>;
    /// Feeds `bytes` to surface `surface` as if from its input, focuses
    /// this session and services it at once (`surface.inject`).
    fn inject_surface(&self, surface: u32, bytes: Vec<u8>) -> Result<(), VizError>;
    /// `state.get surfaces` for this window, with what feedback sent.
    fn surface_state(&self) -> Result<SurfaceStateRow, VizError>;
    /// The surfaces' commands, selects, arms and jogs since the last call,
    /// oldest first.
    fn take_surface_events(&self) -> Result<Vec<SurfaceEventRow>, VizError>;
    /// Learns the next control for `target` into this project.
    fn learn_target(&self, target: AutomationTargetRow) -> Result<(), VizError>;
    /// The project's learn maps.
    fn learn_maps(&self) -> Result<Vec<LearnMapRow>, VizError>;
    /// Sets the mode of the map from `source` (undo step "MIDI Learn").
    fn set_learn_mode(
        &self,
        source: LearnSourceRow,
        mode: LearnModeRow,
    ) -> Result<DocSnapshot, VizError>;
    /// Turns pick-up of the map from `source` on or off ("MIDI Learn").
    fn set_learn_pickup(&self, source: LearnSourceRow, on: bool) -> Result<DocSnapshot, VizError>;
    /// Removes the map from `source` ("Remove MIDI Learn").
    fn remove_learn(&self, source: LearnSourceRow) -> Result<DocSnapshot, VizError>;
    /// Removes every map to `target`, as one step.
    fn unlearn_target(&self, target: AutomationTargetRow) -> Result<DocSnapshot, VizError>;

    // The Strip Chart (slice 10c).

    /// The write in progress for `target` in the current pass, as it
    /// would land now (`(tick, value)` in the playing sequence); empty
    /// when it is not being written (Plan 5e-2 Ruling 9).
    fn automation_preview(
        &self,
        target: AutomationTargetRow,
    ) -> Result<Vec<PreviewPointRow>, VizError>;

    // The Drum Grid (slice 10d).

    /// The drum tracks of sequence `seq`, in track order.
    fn drum_lanes(&self, seq: u64) -> Result<Vec<DrumLaneRow>, VizError>;

    // Destinations (slice 10i).

    /// Sets external destination `dest`'s return latency (0-500 ms), one
    /// undo step "Set Return Latency".
    fn set_return_latency(&self, dest: u64, ms: f32) -> Result<DocSnapshot, VizError>;
    /// Adds an external MIDI destination on `port`, 0-based `channel`
    /// (undo step "Add Destination").
    fn add_midi_destination(
        &self,
        name: String,
        port: String,
        channel: u8,
    ) -> Result<DocSnapshot, VizError>;
    /// Sets external destination `dest`'s name, port and 0-based channel.
    fn edit_midi_destination(
        &self,
        dest: u64,
        name: String,
        port: String,
        channel: u8,
    ) -> Result<DocSnapshot, VizError>;
    /// Measures `dest`'s return latency and sets it ("Set Return
    /// Latency"). Blocks for up to 10 s: call it off the UI thread.
    fn measure_return(&self, dest: u64) -> Result<MeasureRow, VizError>;
    // The Media Pool (slice 10j).

    /// Renames media item `media`, one undo step "Rename Media".
    fn rename_media(&self, media: u64, name: String) -> Result<DocSnapshot, VizError>;
    /// Removes item `media` and the regions using it, one undo step
    /// "Remove Media".
    fn remove_media(&self, media: u64) -> Result<DocSnapshot, VizError>;
    /// Removes every unused item, one undo step "Compact Media".
    fn compact_media(&self) -> Result<DocSnapshot, VizError>;
    /// The regions using `media`, in sequence, track and time order.
    fn media_users(&self, media: u64) -> Result<Vec<vizdaw_ffi::MediaUseRow>, VizError>;
    /// The item's file, as a path.
    fn media_file(&self, media: u64) -> Result<String, VizError>;
    /// The song's Co-Producer copies, oldest first.
    fn co_producer_copies(&self) -> Result<Vec<vizdaw_ffi::session::CopyRow>, VizError>;
    /// Moves the named Co-Producer copies to the Trash.
    fn remove_co_producer_copies(
        &self,
        names: Vec<String>,
    ) -> Result<vizdaw_ffi::session::RemovedCopiesRow, VizError>;
    /// The song's notes file, made when absent (Window › Song Notes).
    fn notes_path(&self) -> Result<String, VizError>;

    // ---- Co-Producer (slice 10l Task 3): one forward per core call ----

    /// Opens request `name`.
    fn co_producer_begin(&self, name: String) -> Result<CoProducerRequestRow, VizError>;
    /// Names the saved copy's time for a request that never enters.
    fn co_producer_set_stamp(&self, stamp: String) -> Result<(), VizError>;
    /// What the composer asked, as the request's entry says.
    fn co_producer_set_asked(&self, asked: String) -> Result<(), VizError>;
    /// Ends the request: its undo label.
    fn co_producer_end(&self) -> Result<Option<String>, VizError>;
    /// The open request, if any.
    fn co_producer_request(&self) -> Option<CoProducerRequestRow>;
    /// Co-Producer acts, on this thread only, until `co_producer_leave`.
    fn co_producer_enter(&self, stamp: String) -> Result<Option<String>, VizError>;
    /// Co-Producer stops acting.
    fn co_producer_leave(&self);
    /// Ends a request idle for `idle_ms`: its name.
    fn co_producer_idle(&self, idle_ms: u64) -> Option<String>;
    /// What `plan` would change, and the token to apply it with.
    fn co_producer_preview(&self, plan: Vec<PlannedRow>) -> Result<PreviewRow, VizError>;
    /// [`Session::co_producer_preview_shown`]: positions in the meter of
    /// `shown`, the sequence the transport counts in (gap slice Task 17).
    fn co_producer_preview_shown(
        &self,
        plan: Vec<PlannedRow>,
        shown: Option<u64>,
    ) -> Result<PreviewRow, VizError>;
    /// The preview a take needs, checked again.
    fn co_producer_pending(
        &self,
        token: String,
        plan: Vec<PlannedRow>,
    ) -> Result<PreviewRow, VizError>;
    /// Takes the preview's token with VizDAW's own approval.
    fn co_producer_take(
        &self,
        token: String,
        plan: Vec<PlannedRow>,
        approval: CoProducerApproval,
    ) -> Result<(), VizError>;
    /// Drops the latest preview when its token is `token`.
    fn co_producer_forget(&self, token: String);
    /// The song's notes as Co-Producer reads them.
    fn co_producer_notes(&self) -> Result<NotesRow, VizError>;
    /// Adds a line to the request's entry.
    fn co_producer_note(&self, text: String) -> Result<(), VizError>;
    /// Lists a file the request wrote in its entry.
    fn co_producer_file(&self, path: String) -> Result<(), VizError>;
    /// The new, empty, dated folder an export goes into.
    fn co_producer_export_folder(
        &self,
        what: ExportWhatRow,
        date: String,
        parent: Option<String>,
    ) -> Result<String, VizError>;
    /// One export chore: its folder and the command that fills it.
    fn co_producer_export_plan(
        &self,
        what: ExportWhatRow,
        date: String,
        parent: Option<String>,
        strips: Option<Vec<u64>>,
    ) -> Result<ExportPlanRow, VizError>;
    /// Removes an export's empty folder from the entry: whether it is gone.
    fn co_producer_drop_export(&self, folder: String) -> Result<bool, VizError>;
    /// A loaded plug-in's parameters.
    fn co_producer_params(&self, slot: u64) -> Result<CoProducerParamsRow, VizError>;
    /// Builds a starter project in a new song.
    fn co_producer_starter(&self, spec: String) -> Result<CoProducerStarterRow, VizError>;
    /// A track's notes in `start..end`, and the controllers of `kinds`
    /// (gap slice Task 19).
    fn co_producer_midi_notes(
        &self,
        seq: u64,
        lane: u64,
        start: Option<u64>,
        end: Option<u64>,
        kinds: Vec<String>,
    ) -> Result<CoProducerNotesRow, VizError>;
    /// A target's automation in `start..=end`.
    fn co_producer_automation(
        &self,
        seq: u64,
        target: String,
        start: u64,
        end: u64,
    ) -> Result<CoProducerCurveRow, VizError>;
    /// A creative command (`automation.write`) as one undo step.
    fn run_creative(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError>;
}

impl DocSession for Session {
    fn looper(&self, slot: u64) -> Option<(LooperRow, LooperLive)> {
        let (row, view, peaks) = Session::looper(self, slot)?;
        let live = LooperLive {
            peaks,
            ..view.into()
        };
        Some((row, live))
    }
    fn looper_press(&self, slot: u64, press: Press, host_time_ns: u64) -> Result<(), VizError> {
        Session::looper_press(self, slot, press, host_time_ns)
    }
    fn looper_to_track(
        &self,
        slot: u64,
        loop_: u8,
        split: bool,
        host_time_ns: u64,
    ) -> Result<u64, VizError> {
        Session::looper_to_track(self, slot, loop_, split, host_time_ns)
    }
    fn looper_to_track_report(&self, job: u64) -> Result<Option<ToTrackReport>, VizError> {
        Session::looper_to_track_report(self, job)
    }
    fn bounce_in_place_check(&self, r: InPlaceRequestRow) -> Result<InPlaceCheckRow, VizError> {
        Session::bounce_in_place_check(self, r)
    }
    fn bounce_in_place(
        &self,
        r: InPlaceRequestRow,
        without_missing: bool,
    ) -> Result<u64, VizError> {
        Session::bounce_in_place(self, r, without_missing)
    }
    fn bounce_in_place_report(&self, job: u64) -> Option<InPlaceReportRow> {
        Session::bounce_in_place_report(self, job)
    }
    fn looper_change(
        &self,
        id: &str,
        args: &[(String, ArgValue)],
    ) -> Result<DocSnapshot, VizError> {
        Session::looper_change(self, id, args)
    }
    fn new_bus_for_loop(&self, slot: u64, loop_: u8, name: &str) -> Result<DocSnapshot, VizError> {
        Session::new_bus_for_loop(self, slot, loop_, name.to_owned())
    }
    fn path(&self) -> Result<Option<String>, VizError> {
        Session::path(self)
    }
    fn save(&self) -> Result<(), VizError> {
        Session::save(self)
    }
    fn save_as(&self, path: String) -> Result<(), VizError> {
        Session::save_as(self, path)
    }
    fn snapshot(&self) -> Result<DocSnapshot, VizError> {
        Session::snapshot(self)
    }
    fn undo(&self) -> Result<DocSnapshot, VizError> {
        Session::undo(self)
    }
    fn redo(&self) -> Result<DocSnapshot, VizError> {
        Session::redo(self)
    }
    fn transport(&self) -> Result<TransportState, VizError> {
        Session::transport(self)
    }
    fn play(&self, seq: u64) -> Result<(), VizError> {
        Session::play(self, seq)
    }
    fn play_from(&self, seq: u64, from: i64, to: Option<i64>) -> Result<(), VizError> {
        Session::play_from(self, seq, from, to)
    }
    fn stop(&self) -> Result<(), VizError> {
        Session::stop(self)
    }
    fn locate(&self, tick: i64) -> Result<(), VizError> {
        Session::locate(self, tick)
    }
    fn close(&self) -> Result<(), VizError> {
        Session::close(self)
    }
    fn has_unsaved_changes(&self) -> Result<bool, VizError> {
        Session::has_unsaved_changes(self)
    }
    fn idle(&self) -> Result<IdleNews, VizError> {
        Session::idle(self).map(|u| IdleNews {
            snapshot: u.snapshot,
            slots_changed: u.slots_changed,
            media_changed: u.media_changed,
            plugins_loading: u.plugins_loading,
            params_changed: u.params_changed,
            editor_resize: u.editor_resize,
            problems: u.problems,
            overviews_changed: u.overviews_changed,
        })
    }
    fn lanes(&self, seq: u64) -> Result<Vec<LaneRow>, VizError> {
        Session::lanes(self, seq)
    }
    fn track_plays(&self) -> Result<Vec<TrackPlaysRow>, VizError> {
        Session::track_plays(self)
    }
    fn new_track(
        &self,
        seq: u64,
        kind: TrackKindRow,
        after: Option<u64>,
    ) -> Result<DocSnapshot, VizError> {
        Session::new_track(self, seq, kind, after)
    }
    fn duplicate_track(&self, seq: u64, lane: u64) -> Result<DocSnapshot, VizError> {
        Session::duplicate_track(self, seq, lane)
    }
    fn new_sequence_from_template(
        &self,
        name: String,
        template: SequenceTemplate,
    ) -> Result<DocSnapshot, VizError> {
        Session::new_sequence_from_template(self, name, template)
    }
    fn make_mine_track(&self, seq: u64, lane: u64) -> Result<DocSnapshot, VizError> {
        Session::make_mine_track(self, seq, lane)
    }
    fn make_mine_strip(&self, strip: u64) -> Result<DocSnapshot, VizError> {
        Session::make_mine_strip(self, strip)
    }
    fn edit(&self, cmd: EditCommand) -> Result<DocSnapshot, VizError> {
        Session::edit(self, cmd, None)
    }
    fn edit_filtered(
        &self,
        cmd: EditCommand,
        filter: Option<ViewFilterRow>,
    ) -> Result<DocSnapshot, VizError> {
        Session::edit(self, cmd, filter)
    }
    fn modify_templates(&self) -> Result<Vec<ModifyTemplateRow>, VizError> {
        Session::modify_templates(self)
    }
    fn last_modify(&self) -> Result<Option<ModifyRow>, VizError> {
        Session::last_modify(self)
    }
    fn set_lane_mute(&self, seq: u64, lane: u64, mute: bool) -> Result<DocSnapshot, VizError> {
        Session::set_lane_mute(self, seq, lane, mute)
    }
    fn selection(&self) -> Result<SelectionRow, VizError> {
        Session::selection(self)
    }
    fn set_selection(&self, s: SelectionRow) -> Result<(), VizError> {
        Session::set_selection(self, s)
    }
    fn set_loop(&self, on: bool) -> Result<(), VizError> {
        Session::set_loop(self, on)
    }
    fn marker_step(&self, seq: u64, tick: i64, forward: bool) -> Result<Option<i64>, VizError> {
        Session::marker_step(self, seq, tick, forward)
    }
    fn transport_step_bar(&self, forward: bool) -> Result<i64, VizError> {
        Session::transport_step_bar(self, forward)
    }
    fn transport_key_step(&self, forward: bool) -> Result<i64, VizError> {
        Session::transport_key_step(self, forward)
    }
    fn transport_wind(&self, quarters: f64) -> Result<i64, VizError> {
        Session::transport_wind(self, quarters)
    }
    fn transport_hold_end(&self) -> Result<i64, VizError> {
        Session::transport_hold_end(self)
    }
    fn selection_span(&self, seq: u64) -> Result<Option<TickRange>, VizError> {
        Session::selection_span(self, seq)
    }
    fn sequence_info(&self, seq: u64) -> Result<SequenceInfo, VizError> {
        Session::sequence_info(self, seq)
    }
    fn regions(
        &self,
        seq: u64,
        lane: Option<u64>,
    ) -> Result<Vec<vizdaw_ffi::regions_read::RegionReadRow>, VizError> {
        Session::regions(self, seq, lane)
    }
    fn document_read(&self) -> Result<vizdaw_ffi::regions_read::DocumentReadRow, VizError> {
        Session::document_read(self)
    }
    fn blocks(&self, seq: u64, lane: u64, rule: BlockRule) -> Result<Vec<BlockRow>, VizError> {
        Session::blocks(self, seq, lane, rule)
    }
    fn has_loose_events(&self, seq: u64) -> bool {
        Session::has_loose_events(self, seq)
    }
    fn loop_ghosts(&self, seq: u64, lane: u64, region: u64) -> Result<Vec<TickRange>, VizError> {
        Session::loop_ghosts(self, seq, lane, region)
    }
    fn lane_events(&self, seq: u64, lane: u64) -> Result<LaneEvents, VizError> {
        Session::lane_events(self, seq, lane)
    }
    fn pattern(&self, region: u64) -> Result<Option<PatternRow>, VizError> {
        Session::pattern(self, region)
    }
    fn pattern_hits(&self, seq: u64, lane: u64) -> Result<Vec<PatternHitRow>, VizError> {
        Session::pattern_hits(self, seq, lane)
    }
    fn has_pattern(&self) -> bool {
        Session::has_pattern(self)
    }
    fn pattern_read(&self, region: u64) -> Result<PatternReadRow, VizError> {
        Session::pattern_read(self, region)
    }
    fn markers(&self, seq: u64) -> Result<Vec<MarkerRow>, VizError> {
        Session::sequence_info(self, seq).map(|i| i.markers)
    }
    fn destinations(&self) -> Result<Vec<DestRow>, VizError> {
        Session::destinations(self)
    }
    fn output_paths(&self) -> Result<Vec<OutputPathRow>, VizError> {
        Session::output_paths(self)
    }
    fn begin_edit(&self, label: &str) -> Result<(), VizError> {
        Session::begin_edit(self, label.to_owned())
    }
    fn edit_gesture(&self, cmd: EditCommand) -> Result<DocSnapshot, VizError> {
        Session::edit_gesture(self, cmd, None)
    }
    fn end_edit(&self) -> Result<DocSnapshot, VizError> {
        Session::end_edit(self)
    }
    fn abort_edit(&self) -> Result<DocSnapshot, VizError> {
        Session::abort_edit(self)
    }
    fn edit_all(&self, label: &str, cmds: Vec<EditCommand>) -> Result<DocSnapshot, VizError> {
        Session::edit_all(self, label.to_owned(), cmds, None)
    }
    fn seconds_at(&self, seq: u64, ticks: Vec<i64>) -> Result<Vec<f64>, VizError> {
        Session::seconds_at(self, seq, ticks)
    }
    fn ticks_at(&self, seq: u64, seconds: Vec<f64>) -> Result<Vec<i64>, VizError> {
        Session::ticks_at(self, seq, seconds)
    }
    fn ui_layout(&self) -> Result<Option<String>, VizError> {
        Session::ui_layout(self)
    }
    fn set_ui_layout(&self, json: String) -> Result<(), VizError> {
        Session::set_ui_layout(self, json)
    }
    fn audition(&self, dest: u64, pitch: u8, velocity: u16, on: bool) -> Result<bool, VizError> {
        Session::audition(self, dest, pitch, velocity, on)
    }
    fn mixer(&self) -> Result<MixerSnapshot, VizError> {
        Session::mixer(self)
    }
    fn levels(&self) -> Result<MixerLevels, VizError> {
        Session::levels(self)
    }
    fn loudness(&self) -> Result<LiveLoudnessRow, VizError> {
        Session::loudness(self)
    }
    fn reset_loudness(&self) -> Result<(), VizError> {
        Session::reset_loudness(self)
    }
    fn gesture(&self, target: AutomationTargetRow, phase: GesturePhaseRow) -> Result<(), VizError> {
        Session::gesture(self, target, phase)
    }
    fn gesture_as(
        &self,
        target: AutomationTargetRow,
        phase: GesturePhaseRow,
        holder: GestureHolderRow,
        alone: bool,
    ) -> Result<(), VizError> {
        Session::gesture_as(self, target, phase, holder, alone)
    }
    fn automation_state(&self) -> Result<AutomationStateRow, VizError> {
        Session::automation_state(self)
    }
    fn set_automation_mode(
        &self,
        strips: Vec<u64>,
        mode: AutomationModeRow,
    ) -> Result<DocSnapshot, VizError> {
        Session::set_automation_mode(self, strips, mode)
    }
    fn heard_values(
        &self,
        targets: Vec<AutomationTargetRow>,
    ) -> Result<Vec<Option<f64>>, VizError> {
        Session::heard_values(self, targets)
    }
    fn run_mixer(&self, id: &str, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        Session::run_mixer(self, id.to_owned(), args)
    }
    fn add_bus(&self, name: &str) -> Result<DocSnapshot, VizError> {
        Session::add_bus(self, name.to_owned())
    }
    fn new_bus_from(&self, strip: u64, name: &str) -> Result<DocSnapshot, VizError> {
        Session::new_bus_from(self, strip, name.to_owned())
    }
    fn remove_bus(&self, strip: u64) -> Result<DocSnapshot, VizError> {
        Session::remove_bus(self, strip)
    }
    fn rename_strip(&self, strip: u64, name: &str) -> Result<DocSnapshot, VizError> {
        Session::rename_strip(self, strip, name.to_owned())
    }
    fn set_output(&self, strip: u64, bus: Option<u64>) -> Result<DocSnapshot, VizError> {
        Session::set_output(self, strip, bus)
    }
    fn add_send(&self, strip: u64, target: u64) -> Result<DocSnapshot, VizError> {
        Session::add_send(self, strip, target)
    }
    fn edit_send(&self, strip: u64, index: u32, send: SendRow) -> Result<DocSnapshot, VizError> {
        Session::edit_send(self, strip, index, send)
    }
    fn remove_send(&self, strip: u64, index: u32) -> Result<DocSnapshot, VizError> {
        Session::remove_send(self, strip, index)
    }
    fn set_strip_colour(
        &self,
        strip: u64,
        colour: Option<SwatchRow>,
    ) -> Result<DocSnapshot, VizError> {
        Session::set_strip_colour(self, strip, colour)
    }
    fn release_channel_touches(&self) -> Result<u32, VizError> {
        Session::release_channel_touches(self)
    }
    fn set_surface_selection(&self, strips: Vec<u64>) -> Result<(), VizError> {
        Session::set_surface_selection(self, strips)
    }
    fn set_surface_mixer(&self, first: Option<u64>) -> Result<(), VizError> {
        Session::set_surface_mixer(self, first)
    }
    fn add_insert(
        &self,
        strip: u64,
        index: Option<u32>,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError> {
        Session::add_insert(self, strip, index, plugin)
    }
    fn add_plugin_instrument(
        &self,
        name: String,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError> {
        Session::add_plugin_instrument(self, name, plugin)
    }
    fn set_destination_plugin(
        &self,
        dest: u64,
        plugin: PluginRefRow,
    ) -> Result<DocSnapshot, VizError> {
        Session::set_destination_plugin(self, dest, plugin)
    }
    fn remove_insert(&self, slot: u64) -> Result<DocSnapshot, VizError> {
        Session::remove_insert(self, slot)
    }
    fn move_insert(&self, slot: u64, strip: u64, index: u32) -> Result<DocSnapshot, VizError> {
        Session::move_insert(self, slot, strip, index)
    }
    fn set_bypass(&self, slot: u64, bypass: bool) -> Result<DocSnapshot, VizError> {
        Session::set_bypass(self, slot, bypass)
    }
    fn set_sidechain(&self, slot: u64, source: Option<u64>) -> Result<DocSnapshot, VizError> {
        Session::set_sidechain(self, slot, source)
    }
    fn set_eq(&self, strip: u64, plugin: Option<PluginRefRow>) -> Result<DocSnapshot, VizError> {
        Session::set_eq(self, strip, plugin)
    }
    fn load_plugins(&self, slots: Vec<u64>) -> Result<(), VizError> {
        Session::load_plugins(self, slots)
    }
    fn held_slots(&self) -> Result<Vec<u64>, VizError> {
        Session::held_slots(self)
    }
    fn set_midi_mix(&self, dest: u64, mix: MidiMixRow) -> Result<DocSnapshot, VizError> {
        Session::set_midi_mix(self, dest, mix)
    }
    fn set_destination_mpe(
        &self,
        dest: u64,
        mpe: Option<vizdaw_ffi::mpe::MpeRow>,
    ) -> Result<DocSnapshot, VizError> {
        Session::set_destination_mpe(self, dest, mpe)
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
        Session::track_synth(self, seq, lane, first, stereo, arm_midi, mute_after)
    }
    fn preview_midi_mix(
        &self,
        dest: u64,
        volume: Option<u8>,
        pan: Option<u8>,
    ) -> Result<bool, VizError> {
        Session::preview_midi_mix(self, dest, volume, pan)
    }
    fn media(&self) -> Result<Vec<MediaRow>, VizError> {
        Session::media(self)
    }
    fn recheck_media(&self) -> Result<bool, VizError> {
        Session::recheck_media(self)
    }
    fn project_info(&self) -> Result<ProjectInfoRow, VizError> {
        Session::project_info(self)
    }
    fn set_project_format(&self, format: ProjectFormatRow) -> Result<u64, VizError> {
        Session::set_project_format(self, format)
    }
    fn convert_media(&self) -> Result<u64, VizError> {
        Session::convert_media(self)
    }
    fn convert_media_item(&self, media: u64) -> Result<u64, VizError> {
        Session::convert_media_item(self, media)
    }
    fn import_audio(
        &self,
        paths: Vec<String>,
        target: Option<ImportTargetRow>,
    ) -> Result<u64, VizError> {
        Session::import_audio(self, paths, target)
    }
    fn job(&self, id: u64) -> Result<JobRow, VizError> {
        Session::job(self, id)
    }
    fn cancel_job(&self, id: u64) -> Result<(), VizError> {
        Session::cancel_job(self, id)
    }
    fn relink_media(&self, media: u64, path: String) -> Result<u64, VizError> {
        Session::relink_media(self, media, path)
    }
    fn search_media(&self, folder: String) -> Result<u64, VizError> {
        Session::search_media(self, folder)
    }
    fn bounce(&self, req: BounceRequestRow) -> Result<u64, VizError> {
        Session::bounce(self, req)
    }
    fn bounce_check(&self, req: BounceRequestRow) -> Result<BounceCheckRow, VizError> {
        Session::bounce_check(self, req)
    }
    fn bounce_result(&self, job: u64) -> Result<Option<BounceResultRow>, VizError> {
        Session::bounce_result(self, job)
    }
    fn midi_file_info(&self, path: String) -> Result<MidiFileInfoRow, VizError> {
        Session::midi_file_info(self, path)
    }
    fn import_midi(&self, req: MidiImportRequestRow) -> Result<u64, VizError> {
        Session::import_midi(self, req)
    }
    fn export_midi(&self, req: SmfExportRequestRow) -> Result<u64, VizError> {
        Session::export_midi(self, req)
    }
    fn export_midi_check(&self, req: SmfExportRequestRow) -> Result<ReportRow, VizError> {
        Session::export_midi_check(self, req)
    }
    fn export_midi_clip(&self, req: ClipExportRequestRow) -> Result<u64, VizError> {
        Session::export_midi_clip(self, req)
    }
    fn export_midi_clip_check(&self, req: ClipExportRequestRow) -> Result<ReportRow, VizError> {
        Session::export_midi_clip_check(self, req)
    }
    fn export_midi_clip_names(&self, req: ClipExportRequestRow) -> Result<ClipNamesRow, VizError> {
        Session::export_midi_clip_names(self, req)
    }
    fn export_for_daw(&self, req: ForDawRequestRow) -> Result<u64, VizError> {
        Session::export_for_daw(self, req)
    }
    fn export_for_daw_check(&self, req: ForDawRequestRow) -> Result<ForDawCheckRow, VizError> {
        Session::export_for_daw_check(self, req)
    }
    fn export_dawproject(&self, req: DawprojectExportRequestRow) -> Result<u64, VizError> {
        Session::export_dawproject(self, req)
    }
    fn export_dawproject_check(
        &self,
        req: DawprojectExportRequestRow,
    ) -> Result<ReportRow, VizError> {
        Session::export_dawproject_check(self, req)
    }
    fn import_dawproject(&self, req: DawprojectImportRequestRow) -> Result<u64, VizError> {
        Session::import_dawproject(self, req)
    }
    fn dawproject_name(&self, seq: u64) -> Result<String, VizError> {
        Session::dawproject_name(self, seq)
    }
    fn dawproject_snapshots(&self) -> Result<Vec<SnapshotRow>, VizError> {
        Session::dawproject_snapshots(self)
    }
    fn merge_dawproject(&self, req: DawprojectMergeRequestRow) -> Result<u64, VizError> {
        Session::merge_dawproject(self, req)
    }
    fn confirm_merge(&self, job: u64) -> Result<ReportRow, VizError> {
        Session::confirm_merge(self, job)
    }
    fn cancel_merge(&self, job: u64) -> Result<(), VizError> {
        Session::cancel_merge(self, job)
    }
    fn export_aaf(&self, req: AafExportRequestRow) -> Result<u64, VizError> {
        Session::export_aaf(self, req)
    }
    fn export_aaf_check(&self, req: AafExportRequestRow) -> Result<ReportRow, VizError> {
        Session::export_aaf_check(self, req)
    }
    fn import_aaf(&self, req: AafImportRequestRow) -> Result<u64, VizError> {
        Session::import_aaf(self, req)
    }
    fn import_stems(&self, req: StemsImportRequestRow) -> Result<u64, VizError> {
        Session::import_stems(self, req)
    }
    fn aaf_folder_name(&self, seq: u64) -> Result<String, VizError> {
        Session::aaf_folder_name(self, seq)
    }
    fn interchange_report(&self) -> Result<Option<ReportRow>, VizError> {
        Session::interchange_report(self)
    }
    fn song_info(&self) -> Result<SongInfoRow, VizError> {
        Session::song_info(self)
    }
    fn set_song_info(&self, info: SongInfoRow) -> Result<DocSnapshot, VizError> {
        Session::set_song_info(self, info)
    }
    fn recovered_files(&self) -> Result<Vec<RecoveredFileRow>, VizError> {
        Session::recovered_files(self)
    }
    fn recover_recordings(&self, import: bool) -> Result<DocSnapshot, VizError> {
        Session::recover_recordings(self, import)
    }
    fn co_producer_copies_size(&self) -> Result<CopiesSizeRow, VizError> {
        Session::co_producer_copies_size(self)
    }
    fn project_id(&self) -> Result<Option<String>, VizError> {
        Session::project_id(self)
    }
    fn has_snapshot(&self, export_id: String) -> Result<bool, VizError> {
        Session::has_snapshot(self, export_id)
    }
    fn record(&self, seq: u64, spec: RecordSpecRow) -> Result<(), VizError> {
        Session::record(self, seq, spec)
    }
    fn keep_pass(&self) -> Result<(), VizError> {
        Session::keep_pass(self)
    }
    fn discard_pass(&self) -> Result<(), VizError> {
        Session::discard_pass(self)
    }
    fn record_state(&self) -> Result<RecordStateRow, VizError> {
        Session::record_state(self)
    }
    fn recording_waveform(
        &self,
        lane: u64,
        from: u64,
        to: u64,
        columns: u32,
    ) -> Result<OverviewRows, VizError> {
        Session::recording_waveform(self, lane, from, to, columns)
    }
    fn region_waveform(
        &self,
        event: u64,
        from_tick: i64,
        to_tick: i64,
        columns: u32,
    ) -> Result<OverviewRows, VizError> {
        Session::region_waveform(self, event, from_tick, to_tick, columns)
    }
    fn overview(
        &self,
        media: u64,
        from_frame: u64,
        to_frame: u64,
        columns: u32,
    ) -> Result<OverviewRows, VizError> {
        Session::overview(self, media, from_frame, to_frame, columns)
    }
    fn region_envelope(
        &self,
        event: u64,
        from_frame: u64,
        to_frame: u64,
        columns: u32,
    ) -> Result<Vec<f32>, VizError> {
        Session::region_envelope(self, event, from_frame, to_frame, columns)
    }
    fn normalize_regions(&self, events: Vec<u64>, peak_db: f32) -> Result<DocSnapshot, VizError> {
        Session::normalize_regions(self, events, peak_db)
    }
    fn normalize_regions_joined(
        &self,
        events: Vec<u64>,
        peak_db: f32,
        co_producer: bool,
    ) -> Result<DocSnapshot, VizError> {
        Session::normalize_regions_joined(self, events, peak_db, co_producer)
    }
    fn co_producer_acting(&self) -> bool {
        Session::co_producer_acting(self)
    }
    fn open_external(&self, event: u64) -> Result<ExternalEditRow, VizError> {
        Session::open_external(self, event)
    }
    fn external_edit(&self, event: u64) -> Result<ExternalEditStateRow, VizError> {
        Session::external_edit(self, event)
    }
    fn apply_external_edit(&self, event: u64, path: String) -> Result<u64, VizError> {
        Session::apply_external_edit(self, event, path)
    }
    fn zero_crossing(&self, media: u64, frame: u64, radius: u64) -> Result<u64, VizError> {
        Session::zero_crossing(self, media, frame, radius)
    }
    fn recovered_recordings(&self) -> Result<Vec<String>, VizError> {
        Session::recovered_recordings(self)
    }
    fn move_record_arm(&self, seq: u64, forward: bool) -> Result<DocSnapshot, VizError> {
        Session::move_record_arm(self, seq, forward)
    }
    fn click(&self) -> Result<ClickRow, VizError> {
        Session::click(self)
    }
    fn run_click(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        Session::run_click(self, id, args)
    }
    fn step_entry(
        &self,
        seq: u64,
        lane: u64,
        state: StepStateRow,
        input: StepInputRow,
    ) -> Result<StepResultRow, VizError> {
        Session::step_entry(self, seq, lane, state, input)
    }
    fn run_chore(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        Session::run_chore(self, id, args)
    }
    fn run_translated(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        Session::run_translated(self, id, args)
    }
    fn input_info(&self) -> Result<InputInfoRow, VizError> {
        Session::input_info(self)
    }
    fn input_levels(&self) -> Result<Vec<f32>, VizError> {
        Session::input_levels(self)
    }
    fn inject_midi(&self, port: String, bytes: Vec<u8>) -> Result<bool, VizError> {
        Session::inject_midi(self, port, bytes)
    }
    fn saves_after_pass(&self) -> Result<bool, VizError> {
        Session::saves_after_pass(self)
    }
    fn save_loops(&self) -> Result<(), VizError> {
        Session::save_loops(self)
    }
    fn cancel_save_after_pass(&self) -> Result<(), VizError> {
        Session::cancel_save_after_pass(self)
    }
    fn save_as_refusal(&self) -> Result<Option<String>, VizError> {
        Session::save_as_refusal(self)
    }
    fn params(&self, slot: u64) -> Result<Vec<ParamRow>, VizError> {
        Session::params(self, slot)
    }
    fn plugin_presets(&self, slot: u64) -> Result<vizdaw_ffi::PluginPresetsRow, VizError> {
        Session::plugin_presets(self, slot)
    }
    fn preset_list(&self, slot: u64) -> Result<PresetWork, VizError> {
        Session::preset_list(self, slot)
    }
    fn preset_load(
        &self,
        slot: u64,
        name: String,
        from: Option<PresetFrom>,
        mark: Option<String>,
    ) -> Result<PresetWork, VizError> {
        Session::preset_load(self, slot, name, from, mark)
    }
    fn preset_save(
        &self,
        slot: u64,
        name: String,
        replace: Option<String>,
    ) -> Result<PresetWork, VizError> {
        Session::preset_save(self, slot, name, replace)
    }
    fn preset_rename(
        &self,
        slot: u64,
        name: String,
        to: String,
        mark: String,
    ) -> Result<PresetWork, VizError> {
        Session::preset_rename(self, slot, name, to, mark)
    }
    fn preset_delete(&self, slot: u64, name: String, mark: String) -> Result<PresetWork, VizError> {
        Session::preset_delete(self, slot, name, mark)
    }
    fn preset_command(
        &self,
        id: &str,
        args: &[(String, ArgValue)],
    ) -> Result<PresetWork, VizError> {
        Session::preset_command(self, id, args)
    }
    fn presets_folder(&self, slot: u64) -> Result<String, VizError> {
        Session::presets_folder(self, slot)
    }
    fn preset_finish(&self, done: PresetDone) -> Result<DocSnapshot, VizError> {
        Session::preset_finish(self, done)
    }
    fn open_editor(&self, slot: u64, parent: u64, scale: f64) -> Result<EditorSize, VizError> {
        Session::open_editor(self, slot, parent, scale)
    }
    fn resize_editor(&self, slot: u64, width: u32, height: u32) -> Result<EditorSize, VizError> {
        Session::resize_editor(self, slot, width, height)
    }
    fn close_editor(&self, slot: u64) -> Result<(), VizError> {
        Session::close_editor(self, slot)
    }
    fn set_window_open(&self, slot: u64, open: bool) -> Result<(), VizError> {
        Session::set_window_open(self, slot, open)
    }
    fn open_windows(&self) -> Result<Vec<u64>, VizError> {
        Session::open_windows(self)
    }
    fn set_builtin_sound(&self, dest: u64, sound: BuiltinSound) -> Result<(), VizError> {
        Session::set_builtin_sound(self, dest, sound)
    }
    fn focus_surfaces(&self) -> Result<(), VizError> {
        Session::focus_surfaces(self)
    }
    fn set_surface_count_in(&self, on: bool) -> Result<(), VizError> {
        Session::set_surface_count_in(self, on)
    }
    fn inject_surface(&self, surface: u32, bytes: Vec<u8>) -> Result<(), VizError> {
        Session::inject_surface(self, surface, bytes)
    }
    fn surface_state(&self) -> Result<SurfaceStateRow, VizError> {
        Session::surface_state(self)
    }
    fn take_surface_events(&self) -> Result<Vec<SurfaceEventRow>, VizError> {
        Session::take_surface_events(self)
    }
    fn learn_target(&self, target: AutomationTargetRow) -> Result<(), VizError> {
        Session::learn_target(self, target)
    }
    fn learn_maps(&self) -> Result<Vec<LearnMapRow>, VizError> {
        Session::learn_maps(self)
    }
    fn set_learn_mode(
        &self,
        source: LearnSourceRow,
        mode: LearnModeRow,
    ) -> Result<DocSnapshot, VizError> {
        Session::set_learn_mode(self, source, mode)
    }
    fn set_learn_pickup(&self, source: LearnSourceRow, on: bool) -> Result<DocSnapshot, VizError> {
        Session::set_learn_pickup(self, source, on)
    }
    fn remove_learn(&self, source: LearnSourceRow) -> Result<DocSnapshot, VizError> {
        Session::remove_learn(self, source)
    }
    fn unlearn_target(&self, target: AutomationTargetRow) -> Result<DocSnapshot, VizError> {
        Session::unlearn_target(self, target)
    }
    fn automation_preview(
        &self,
        target: AutomationTargetRow,
    ) -> Result<Vec<PreviewPointRow>, VizError> {
        Session::automation_preview(self, target)
    }
    fn drum_lanes(&self, seq: u64) -> Result<Vec<DrumLaneRow>, VizError> {
        Session::drum_lanes(self, seq)
    }
    fn set_return_latency(&self, dest: u64, ms: f32) -> Result<DocSnapshot, VizError> {
        Session::set_return_latency(self, dest, ms)
    }
    fn add_midi_destination(
        &self,
        name: String,
        port: String,
        channel: u8,
    ) -> Result<DocSnapshot, VizError> {
        Session::add_midi_destination(self, name, port, channel)
    }
    fn edit_midi_destination(
        &self,
        dest: u64,
        name: String,
        port: String,
        channel: u8,
    ) -> Result<DocSnapshot, VizError> {
        Session::edit_midi_destination(self, dest, name, port, channel)
    }
    fn measure_return(&self, dest: u64) -> Result<MeasureRow, VizError> {
        Session::measure_return(self, dest)
    }
    fn rename_media(&self, media: u64, name: String) -> Result<DocSnapshot, VizError> {
        Session::rename_media(self, media, name)
    }
    fn remove_media(&self, media: u64) -> Result<DocSnapshot, VizError> {
        Session::remove_media(self, media)
    }
    fn compact_media(&self) -> Result<DocSnapshot, VizError> {
        Session::compact_media(self)
    }
    fn media_users(&self, media: u64) -> Result<Vec<vizdaw_ffi::MediaUseRow>, VizError> {
        Session::media_users(self, media)
    }
    fn media_file(&self, media: u64) -> Result<String, VizError> {
        Session::media_file(self, media)
    }
    fn co_producer_copies(&self) -> Result<Vec<vizdaw_ffi::session::CopyRow>, VizError> {
        Session::co_producer_copies(self)
    }
    fn remove_co_producer_copies(
        &self,
        names: Vec<String>,
    ) -> Result<vizdaw_ffi::session::RemovedCopiesRow, VizError> {
        Session::remove_co_producer_copies(self, names)
    }
    fn notes_path(&self) -> Result<String, VizError> {
        Session::notes_path(self)
    }
    fn co_producer_begin(&self, name: String) -> Result<CoProducerRequestRow, VizError> {
        Session::co_producer_begin(self, name)
    }
    fn co_producer_set_stamp(&self, stamp: String) -> Result<(), VizError> {
        Session::co_producer_set_stamp(self, stamp)
    }
    fn co_producer_set_asked(&self, asked: String) -> Result<(), VizError> {
        Session::co_producer_set_asked(self, asked)
    }
    fn co_producer_end(&self) -> Result<Option<String>, VizError> {
        Session::co_producer_end(self)
    }
    fn co_producer_request(&self) -> Option<CoProducerRequestRow> {
        Session::co_producer_request(self)
    }
    fn co_producer_enter(&self, stamp: String) -> Result<Option<String>, VizError> {
        Session::co_producer_enter(self, stamp)
    }
    fn co_producer_leave(&self) {
        Session::co_producer_leave(self)
    }
    fn co_producer_idle(&self, idle_ms: u64) -> Option<String> {
        Session::co_producer_idle(self, idle_ms)
    }
    fn co_producer_preview(&self, plan: Vec<PlannedRow>) -> Result<PreviewRow, VizError> {
        Session::co_producer_preview(self, plan)
    }
    fn co_producer_preview_shown(
        &self,
        plan: Vec<PlannedRow>,
        shown: Option<u64>,
    ) -> Result<PreviewRow, VizError> {
        Session::co_producer_preview_shown(self, plan, shown)
    }
    fn co_producer_pending(
        &self,
        token: String,
        plan: Vec<PlannedRow>,
    ) -> Result<PreviewRow, VizError> {
        Session::co_producer_pending(self, token, plan)
    }
    fn co_producer_take(
        &self,
        token: String,
        plan: Vec<PlannedRow>,
        approval: CoProducerApproval,
    ) -> Result<(), VizError> {
        Session::co_producer_take(self, token, plan, approval)
    }
    fn co_producer_forget(&self, token: String) {
        Session::co_producer_forget(self, token)
    }
    fn co_producer_notes(&self) -> Result<NotesRow, VizError> {
        Session::co_producer_notes(self)
    }
    fn co_producer_note(&self, text: String) -> Result<(), VizError> {
        Session::co_producer_note(self, text)
    }
    fn co_producer_file(&self, path: String) -> Result<(), VizError> {
        Session::co_producer_file(self, path)
    }
    fn co_producer_export_folder(
        &self,
        what: ExportWhatRow,
        date: String,
        parent: Option<String>,
    ) -> Result<String, VizError> {
        Session::co_producer_export_folder(self, what, date, parent)
    }
    fn co_producer_export_plan(
        &self,
        what: ExportWhatRow,
        date: String,
        parent: Option<String>,
        strips: Option<Vec<u64>>,
    ) -> Result<ExportPlanRow, VizError> {
        Session::co_producer_export_plan(self, what, date, parent, strips)
    }
    fn co_producer_drop_export(&self, folder: String) -> Result<bool, VizError> {
        Session::co_producer_drop_export(self, folder)
    }
    fn co_producer_params(&self, slot: u64) -> Result<CoProducerParamsRow, VizError> {
        Session::co_producer_params(self, slot)
    }
    fn co_producer_starter(&self, spec: String) -> Result<CoProducerStarterRow, VizError> {
        Session::co_producer_starter(self, spec)
    }
    fn co_producer_midi_notes(
        &self,
        seq: u64,
        lane: u64,
        start: Option<u64>,
        end: Option<u64>,
        kinds: Vec<String>,
    ) -> Result<CoProducerNotesRow, VizError> {
        Session::co_producer_midi_read(self, seq, lane, start, end, kinds)
    }
    fn co_producer_automation(
        &self,
        seq: u64,
        target: String,
        start: u64,
        end: u64,
    ) -> Result<CoProducerCurveRow, VizError> {
        Session::co_producer_automation(self, seq, target, start, end)
    }
    fn run_creative(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> {
        Session::run_creative(self, id, args)
    }
}

/// The core's constructors and free functions the app uses (open, new,
/// file reads before an open). The store holds one: `LiveCore` over the
/// real core, `FakeCore` (testing) in tests.
pub trait CoreCalls: Send + Sync {
    /// An empty untitled document (the default format).
    fn new_empty(&self) -> Result<Arc<dyn DocSession>, VizError>;
    /// The demo song.
    fn new_demo(&self) -> Result<Arc<dyn DocSession>, VizError>;
    /// The demo song with audio.
    fn new_demo_audio(&self) -> Result<Arc<dyn DocSession>, VizError>;
    /// An empty untitled document in `format`.
    fn new_project(&self, format: ProjectFormatRow) -> Result<Arc<dyn DocSession>, VizError>;
    /// Opens the `.vizdaw` package at `path`.
    fn open(&self, path: &str) -> Result<Arc<dyn DocSession>, VizError>;
    /// Opens `path` with recovery options (plugins off, an autosave).
    fn open_with(&self, path: &str, options: OpenOptions) -> Result<Arc<dyn DocSession>, VizError>;
    /// Opens a Co-Producer copy (refused when `path` is not one).
    fn open_copy(&self, path: &str) -> Result<Arc<dyn DocSession>, VizError>;
    /// What a DAWproject file holds before an import (slow).
    fn dawproject_info(&self, path: &str) -> Result<DawprojectInfoRow, VizError>;
    /// What an AAF file holds before an import (slow).
    fn aaf_info(&self, path: &str) -> Result<AafInfoRow, VizError>;
    /// What a folder of stems holds before an import (slow).
    fn stems_info(&self, path: &str) -> Result<StemsInfoRow, VizError>;
    /// What to ask before opening `path` (a crash, a newer autosave).
    fn recovery_check(&self, path: &str) -> Result<RecoveryInfo, VizError>;
    /// Moves the recordings of untitled projects that were not closed out
    /// of the temporary folder, and answers what to tell (slow: a copy
    /// across disks; call it off the UI thread, once at launch). No default
    /// body: no fake may reach the user's own folders.
    fn recover_untitled_recordings(&self) -> Result<Option<RescuedRecordingsRow>, VizError>;
    /// Listens for notes played on every MIDI source present now (again:
    /// picks up new ones), beside playing and recording, which keep their
    /// own; answers how many sources. Opens ports: call it off the UI
    /// thread. No default body: no fake may open a port.
    fn note_input_start(&self) -> Result<u32, VizError>;
    /// Stops listening for played notes; the notes queued stay until taken.
    fn note_input_stop(&self) -> Result<(), VizError>;
    /// The notes played since the last take, oldest first.
    fn note_input_take(&self) -> Result<Vec<NoteInRow>, VizError>;
    /// The allowed project rates.
    fn project_rates(&self) -> Vec<u32>;
    /// Display text, e.g. "44.1 kHz, 16-bit".
    fn format_label(&self, format: ProjectFormatRow) -> String;
    /// The bounce settings (the tail cap).
    fn bounce_settings(&self) -> BounceSettingsRow;
    /// Step entry starting at `tick` with quarter notes (the core's pure
    /// function, the same for every table).
    fn step_state_new(&self, tick: i64) -> StepStateRow {
        vizdaw_ffi::step_state_new(tick)
    }
    /// Typed pitches (`60 64 67`, `C4 E4 G4`; the core's pure function).
    fn step_parse_pitches(&self, text: String) -> Result<Vec<u8>, VizError> {
        vizdaw_ffi::step_parse_pitches(text)
    }
    /// The audio settings now (record defaults, software monitoring; the
    /// process's, read from the core).
    fn audio_settings(&self) -> AudioSettingsRow {
        vizdaw_ffi::audio::audio_settings()
    }
    /// The chosen input device's channels and names for the input picker
    /// (core `audio_input_channels`), read without opening the device.
    /// `None` when unknown (no device, or another system); offline the
    /// fake input's. Slow (a device read): call it off the UI thread.
    fn audio_input_channels(&self) -> Option<InputChannelsRow> {
        vizdaw_ffi::host::audio_input_channels()
    }
    /// The MIDI sources a MIDI track's input picker offers (core
    /// `midi_source_ports`): none offline. Slow (a system MIDI
    /// listing): call it off the UI thread.
    fn midi_source_ports(&self) -> Vec<String> {
        vizdaw_ffi::host::midi_source_ports()
    }
    /// The short names (as older builds saved them) that mean one of those
    /// sources, each with its full name. Slow, as the listing.
    fn midi_source_short_names(&self) -> HashMap<String, String> {
        vizdaw_ffi::host::midi_source_short_names()
    }
    /// Software Monitoring on or off (core `set_software_monitoring`).
    fn set_software_monitoring(&self, on: bool) {
        vizdaw_ffi::audio::set_software_monitoring(on)
    }
    /// The I/O buffer size; `Busy` while recording, refused off the list.
    fn set_io_buffer_frames(&self, frames: u32) -> Result<(), VizError> {
        vizdaw_ffi::audio::set_io_buffer_frames(frames)
    }
    /// The RAM cache (MiB) and the disk read-ahead (s).
    fn set_stream_settings(&self, cache_mb: u32, read_ahead_seconds: u32) -> Result<(), VizError> {
        vizdaw_ffi::audio::set_stream_settings(cache_mb, read_ahead_seconds)
    }
    /// The monitor mode new tracks get.
    fn set_default_monitor_mode(&self, mode: MonitorModeRow) {
        vizdaw_ffi::audio::set_default_monitor_mode(mode)
    }
    /// The input device by UID, else name (`None`: "Same as output, or system input").
    fn set_audio_input_device(&self, name: Option<String>) {
        vizdaw_ffi::host::set_audio_input_device(name)
    }
    /// The record latency trim in frames.
    fn set_record_latency_trim(&self, frames: i32) {
        vizdaw_ffi::record::set_record_latency_trim(frames)
    }
    /// The bounce settings (the tail cap).
    fn set_bounce_settings(&self, row: BounceSettingsRow) {
        vizdaw_ffi::bounce::set_bounce_settings(row)
    }
    /// The input devices Settings › Audio offers, with their UIDs (a HAL
    /// listing on macOS: call it off the UI thread; none elsewhere).
    fn audio_input_device_list(&self) -> Vec<InputDeviceRow> {
        vizdaw_ffi::host::audio_input_device_list()
    }
    /// Why there is no live audio, if there is none (Linux without a
    /// running PipeWire; Windows without an output device or its audio
    /// service; a connection test: call it off the UI thread).
    fn audio_unavailable(&self) -> Option<String> {
        vizdaw_ffi::host::audio_unavailable()
    }
    /// Why the system has no MIDI devices to list, if it has none (`None`
    /// on macOS, Linux and Windows). Quick: no listing.
    fn midi_unavailable(&self) -> Option<String> {
        vizdaw_ffi::host::midi_unavailable()
    }
    /// The automation settings (after Write, return time, thinning).
    fn set_automation_settings(&self, row: AutomationSettingsRow) -> Result<(), VizError> {
        vizdaw_ffi::automation::set_automation_settings(row)
    }
    /// "Put an EQ on new channels" on or off (core `set_new_channel_eq`).
    fn set_new_channel_eq(&self, on: bool) {
        vizdaw_ffi::bundled::set_new_channel_eq(on)
    }
    /// Switches plug-in formats off, all others on (core
    /// `set_plugin_formats_off`).
    fn set_plugin_formats_off(&self, formats: Vec<PluginFormatTag>) {
        vizdaw_ffi::catalog::set_plugin_formats_off(formats)
    }
    /// The EQ new channels get; `None`: Multi-Q.
    fn set_default_eq(&self, choice: Option<DefaultEqRow>) {
        vizdaw_ffi::bundled::set_default_eq(choice)
    }
    /// The core's line on the chosen EQ; `None` when it is usable, unset,
    /// or the switch is off.
    fn default_eq_note(&self) -> Option<String> {
        vizdaw_ffi::bundled::default_eq_note()
    }
    /// The bundled EQ's name; `None` when the build has none.
    fn bundled_eq_name(&self) -> Option<String> {
        vizdaw_ffi::bundled::bundled_eq_name()
    }
    /// Whether the build has the AU "Install Multi-Q" copies.
    fn bundled_au_present(&self) -> bool {
        vizdaw_ffi::bundled::bundled_au_present()
    }
    /// Copies the bundled AU into `dest` (`None`: the user's Components
    /// folder); `Exists` when something is in the way and `replace` is off.
    fn install_multiq(&self, dest: Option<String>, replace: bool) -> Result<String, VizError> {
        vizdaw_ffi::bundled::install_multiq(dest, replace)
    }
    /// The folder of all the user's plug-in presets; made if missing. Call
    /// it off the UI thread. No fake may reach the user's own folder.
    fn presets_folder(&self) -> Result<String, VizError> {
        Err(VizError::Model {
            message: "There is no presets folder here.".into(),
        })
    }
    /// The installed effects the EQ picker offers (the plug-in catalog's
    /// usable, enabled effects, Multi-Q's own CLAP left out). Reads the
    /// catalog: call it off the UI thread when it may be slow.
    fn eq_choices(&self) -> Vec<CatalogRowFfi> {
        live_catalog()
            .and_then(|c| c.rows())
            .map(|rows| crate::plugin_prefs::eq_choices_from(&rows))
            .unwrap_or_default()
    }
    /// Reads `surfaces.json` (at launch, on the UI thread, as Swift); a
    /// damaged file is kept aside and VizDAW starts with no surfaces.
    fn surfaces_load(&self) -> Result<(), VizError> {
        vizdaw_ffi::surfaces::surfaces_load()
    }
    /// The configured surfaces, by ID.
    fn surface_list(&self) -> Vec<SurfaceRow> {
        vizdaw_ffi::surfaces::surface_list()
    }
    /// The MIDI ports the surfaces' transport sees (a system MIDI listing on
    /// a live host: call it off the UI thread).
    fn surface_ports(&self) -> SurfacePortsRow {
        vizdaw_ffi::surfaces::surface_ports()
    }
    /// The ports a host-integration keyboard's DAW port answers on.
    fn kontrol_ports(&self) -> SurfacePortsRow {
        vizdaw_ffi::surfaces::kontrol_ports()
    }
    /// Adds a surface and saves; `position` `None`: the next free one.
    /// The new surface's ID.
    fn surface_add(
        &self,
        kind: SurfaceKindRow,
        input: &str,
        output: &str,
        position: Option<u8>,
    ) -> Result<u32, VizError> {
        vizdaw_ffi::surfaces::surface_add(kind, input.to_owned(), output.to_owned(), position)
    }
    /// Removes surface `id` and saves.
    fn surface_remove(&self, id: u32) -> Result<(), VizError> {
        vizdaw_ffi::surfaces::surface_remove(id)
    }
    /// `state.get surfaces` without a document (no feedback rows).
    fn surfaces_state(&self) -> SurfaceStateRow {
        vizdaw_ffi::surfaces::surfaces_state()
    }
    /// The learned commands, in the order they were learnt.
    fn command_maps(&self) -> Vec<CommandMapRow> {
        vizdaw_ffi::surfaces::command_maps()
    }
    /// Removes every MIDI control learned to `command` and saves; `Model`
    /// when there is none.
    fn remove_command_map(&self, command: &str) -> Result<(), VizError> {
        vizdaw_ffi::surfaces::remove_command_map(command.to_owned())
    }
    /// Learns the next control for command `id` (needs a focused session;
    /// only key-bindable IDs).
    fn learn_command(&self, id: &str) -> Result<(), VizError> {
        vizdaw_ffi::surfaces::learn_command(id.to_owned())
    }
    /// Cancels a waiting learn.
    fn cancel_learn(&self) {
        vizdaw_ffi::surfaces::cancel_learn()
    }
    /// What a learn waits for and what the last one learnt.
    fn learn_state(&self) -> LearnStateRow {
        vizdaw_ffi::surfaces::learn_state()
    }
    /// Turns `plugins` off in the app's plug-in settings (the Plugin
    /// Manager's catalog, saved), the crash question's "Disable <names>".
    /// Without a catalog: refused.
    fn disable_plugins(&self, plugins: &[PluginRefRow]) -> Result<(), VizError> {
        let _ = plugins;
        Err(VizError::Model {
            message: "there are no plug-in settings to change".into(),
        })
    }
    /// The MIDI destination ports New MIDI Destination and the destination
    /// editor offer (core `midi_destination_ports`). Slow (a system MIDI
    /// listing): call it off the UI thread.
    fn midi_destination_ports(&self) -> Vec<String> {
        vizdaw_ffi::host::midi_destination_ports()
    }
    /// The same for the destinations.
    fn midi_destination_short_names(&self) -> HashMap<String, String> {
        vizdaw_ffi::host::midi_destination_short_names()
    }
}

/// `CoreCalls` over the real core.
pub struct LiveCore;

fn doc(s: Result<Arc<Session>, VizError>) -> Result<Arc<dyn DocSession>, VizError> {
    Ok(s? as Arc<dyn DocSession>)
}

impl CoreCalls for LiveCore {
    fn presets_folder(&self) -> Result<String, VizError> {
        vizdaw_ffi::all_presets_folder()
    }
    fn new_empty(&self) -> Result<Arc<dyn DocSession>, VizError> {
        doc(Session::new_empty())
    }
    fn new_demo(&self) -> Result<Arc<dyn DocSession>, VizError> {
        doc(Session::new_demo())
    }
    fn new_demo_audio(&self) -> Result<Arc<dyn DocSession>, VizError> {
        doc(Session::new_demo_audio_song())
    }
    fn new_project(&self, format: ProjectFormatRow) -> Result<Arc<dyn DocSession>, VizError> {
        doc(Session::new_project(format))
    }
    fn open(&self, path: &str) -> Result<Arc<dyn DocSession>, VizError> {
        doc(Session::open(path.to_owned()))
    }
    fn open_with(&self, path: &str, options: OpenOptions) -> Result<Arc<dyn DocSession>, VizError> {
        doc(Session::open_with(path.to_owned(), options))
    }
    fn open_copy(&self, path: &str) -> Result<Arc<dyn DocSession>, VizError> {
        doc(Session::open_copy(path.to_owned()))
    }
    fn dawproject_info(&self, path: &str) -> Result<DawprojectInfoRow, VizError> {
        vizdaw_ffi::dawproject_info(path.to_owned())
    }
    fn aaf_info(&self, path: &str) -> Result<AafInfoRow, VizError> {
        vizdaw_ffi::aaf_info(path.to_owned())
    }
    fn stems_info(&self, path: &str) -> Result<StemsInfoRow, VizError> {
        vizdaw_ffi::stems_info(path.to_owned())
    }
    fn recovery_check(&self, path: &str) -> Result<RecoveryInfo, VizError> {
        vizdaw_ffi::recovery::recovery_check(path.to_owned())
    }
    fn recover_untitled_recordings(&self) -> Result<Option<RescuedRecordingsRow>, VizError> {
        vizdaw_ffi::rescue::recover_untitled_recordings()
    }
    /// The offline build opens no port: it has no source.
    fn note_input_start(&self) -> Result<u32, VizError> {
        if vizdaw_ffi::host::offline_mode() {
            return Ok(0);
        }
        note_input().start()
    }
    fn note_input_stop(&self) -> Result<(), VizError> {
        note_input().stop()
    }
    fn note_input_take(&self) -> Result<Vec<NoteInRow>, VizError> {
        note_input().take()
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
    fn disable_plugins(&self, plugins: &[PluginRefRow]) -> Result<(), VizError> {
        let catalog = live_catalog()?;
        for p in plugins {
            catalog.set_enabled(crate::plugins::plugin_key(p), false)?;
        }
        Ok(())
    }
}

/// The app's one note input (Swift's `NoteInput()` in `VizDAWApp.swift`),
/// made when first asked: it opens nothing until started.
fn note_input() -> &'static Arc<vizdaw_ffi::NoteInput> {
    static INPUT: std::sync::OnceLock<Arc<vizdaw_ffi::NoteInput>> = std::sync::OnceLock::new();
    INPUT.get_or_init(vizdaw_ffi::NoteInput::new)
}

/// `vizdaw-scan`, next to the app's executable (`.exe` on Windows).
pub fn scan_helper_path() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok().and_then(|e| {
        e.parent()
            .map(|d| d.join(format!("vizdaw-scan{}", std::env::consts::EXE_SUFFIX)))
    })
}

/// The app's plug-in catalog (`plugins.json` in the support folder),
/// opened at launch, before any project, as Swift did (every session's
/// host learns where the scanned plug-ins live, so a project's slots
/// load; `crate::plugins::live_plugin_catalog`), or when first needed.
pub(crate) fn live_catalog() -> Result<Arc<vizdaw_ffi::PluginCatalog>, VizError> {
    static CATALOG: std::sync::Mutex<Option<Arc<vizdaw_ffi::PluginCatalog>>> =
        std::sync::Mutex::new(None);
    let mut c = CATALOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = c.as_ref() {
        return Ok(c.clone());
    }
    let support = vizdaw_ffi::recovery::support_dir();
    let scanner = scan_helper_path().unwrap_or_default();
    let opened = vizdaw_ffi::PluginCatalog::open(vizdaw_ffi::CatalogConfig {
        path: support.join("plugins.json").to_string_lossy().into_owned(),
        scanner: scanner.to_string_lossy().into_owned(),
        clap_dirs: vec![],
        include_au: cfg!(target_os = "macos"),
        timeout_ms: None,
        include_vst3: true,
        vst3_dirs: vec![],
    })?;
    *c = Some(opened.clone());
    Ok(opened)
}
