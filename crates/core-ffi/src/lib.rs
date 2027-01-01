//! `core-ffi` (library `vizdaw_ffi`): the UniFFI surface the SwiftUI app
//! uses. Rust owns all state; Swift gets snapshot records and calls
//! commands. No panic crosses the FFI: every export runs in [`ffi_guard`].
// `im` maps nest deeply; the `Send + Sync` check of `Session` needs more depth.
#![recursion_limit = "256"]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )
)]

uniffi::setup_scaffolding!();

pub mod aaf;
pub mod audio;
pub mod automation;
pub mod autowrite;
pub mod blocks;
pub mod bounce;
mod bounce_in_place;
pub mod builtin_sound;
pub mod bundled;
pub mod catalog;
pub mod chores;
pub mod clock;
pub mod co_producer;
pub mod co_producer_ask;
pub mod co_producer_branches;
#[doc(hidden)]
pub mod co_producer_fixture;
pub mod control;
pub mod creative;
pub mod dawproject;
pub mod demo_loop;
pub mod drum;
pub mod durable;
pub mod edit;
pub mod editor;
pub mod error;
pub mod events;
pub mod external;
pub mod for_daw;
pub mod format;
pub mod guard;
pub mod host;
pub mod input;
pub mod input_fx;
pub mod interchange;
pub mod jobs;
pub mod keys;
pub mod live;
mod loop_to_track;
pub mod looper;
mod loops_out;
pub mod media;
pub mod metrics;
pub mod mixer;
pub mod mixer_chores;
pub mod modify;
pub mod mpe;
pub mod notes;
pub mod overviews;
pub mod passes;
pub mod pattern;
pub mod platform;
pub mod plugins;
pub mod presets;
pub mod project_id;
pub mod record;
pub mod recovery;
pub mod regions_read;
pub mod relink;
pub mod rescue;
pub mod retention;
pub mod revs;
pub mod selection;
pub mod session;
pub mod snapshot;
pub mod stand_ins;
pub mod starter;
pub mod startup;
pub mod stems;
pub mod step;
pub mod strip;
pub mod surfaces;
pub mod synth;
#[cfg(not(target_os = "macos"))]
pub mod synth_sinks;
pub mod templates;
#[cfg(test)]
mod test_support;
pub mod track_plays;
pub mod tracks;
pub mod translate;
#[cfg(unix)]
pub mod trash_xdg;

pub use aaf::{
    AafDepthRow, AafExportRequestRow, AafFpsRow, AafImportRequestRow, AafInfoRow, AafStereoRow,
};
pub use audio::AudioSettingsRow;
pub use automation::{
    AutomationModeRow, AutomationSettingsRow, AutomationStateRow, GesturePhaseRow, PreviewPointRow,
    StripModeRow, ThinningRow,
};
pub use blocks::{BlockKind, BlockRow, BlockRule};
pub use bounce::{
    BounceCheckRow, BounceRangeRow, BounceRequestRow, BounceResultRow, BounceSettingsRow,
    BounceSourceRow, BouncedFileRow, ContainerRow, LOUDEST_TARGET, LoudnessRow, PEAK_CEILING,
    QUIETEST_TARGET, bounce_settings, set_bounce_settings,
};
pub use bounce_in_place::{InPlaceCheckRow, InPlaceReportRow, InPlaceRequestRow};
pub use builtin_sound::BuiltinSound;
pub use bundled::{
    DefaultEqRow, bundled_au_present, bundled_eq_name, default_eq, default_eq_note, install_multiq,
    new_channel_eq, set_default_eq, set_new_channel_eq,
};
pub use catalog::{
    CatalogConfig, CatalogRowFfi, PluginCatalog, PluginKey, PluginKindTag, PluginStatusRow,
    ScanProgress,
};
pub use co_producer::{ChangeItemRow, CoProducerRequestRow, PlannedRow, PreviewRow};
pub use control::{
    AlertRow, AudioEditorBoxRow, AudioEditorRegionRow, AudioEditorStateRow, ControlArg,
    ControlCall, ControlErrorCode, ControlFailure, ControlRequest, ControlResult, ControlServer,
    ControlValue, CrashAnswerRow, DetailRow, DocFactsRow, EditorStateRow, ElementRefRow,
    ExportWhatRow, KeyStrokeRow, LayoutStateRow, ModifiersRow, MouseButtonRow, PaneRow, PointerRow,
    RecoveryAnswersRow, StateTargetRow, StepEntryStateRow, TornRow, TransportMarksRow, UiNodeRow,
    ViewPanesRow, WaitConditionRow, WaitFactsRow, WindowKindRow, WindowRefRow, WindowRow,
    control_command_ids, control_element_check, control_host_busy, control_wait_met,
};
pub use creative::{CoProducerCurveRow, CoProducerNotesRow, CurvePointRow, NoteRow};
pub use dawproject::{
    DawprojectExportRequestRow, DawprojectImportRequestRow, DawprojectInfoRow,
    DawprojectMergeRequestRow, MergePreviewRow, MergeStepRow, RegionGainRow, SnapshotRow,
};
pub use drum::{
    DrumBandKindRow, DrumBandRow, DrumCellRow, DrumEdit, DrumGridLayoutRow, DrumGridSettingsRow,
    DrumHitRow, DrumLaneRow, DrumNewRow, DrumPaintHitRow, DrumRowRow, DrumSpotRow, DrumStrokeRow,
    DrumViewRow, QuantizeChoiceRow,
};
pub use edit::{
    AudioEdit, CrossfadeLengthRow, EditCommand, EventEdit, FxActsOnRow, GeneratorRow, LaneEdit,
    LaneInputRow, LaneRef, MonitorModeRow, QuantizeRow, ReferenceEdit, RegionEdit, SequenceEdit,
    ViewFilterRow,
};
pub use editor::{EditorResize, EditorSize};
pub use error::VizError;
pub use events::{
    AutomationRow, AutomationTargetRow, EventKindRow, EventRow, FadeRow, FadeShapeRow,
    GroupChannel, LaneEvents, MarkerRow, MeterEntryRow, NoteAttributeRow, PerNoteKindRow,
    PerNotePoint, PerNoteValueRow, SequenceInfo, TempoPointRow, TextKindRow,
};
pub use external::{ExternalEditRow, ExternalEditStateRow};
pub use for_daw::{ForDawCheckRow, ForDawRequestRow};
pub use format::{BitDepthRow, ProjectFormatRow, ProjectInfoRow, format_label, project_rates};
pub use guard::ffi_guard;
pub use input::{NoteInRow, NoteInput};
pub use input_fx::{
    ArpModeRow, EuclidOrderRow, EuclidSourceRow, FeelRow, InputFxKindRow, InputFxRow,
    input_fx_from_json,
};
pub use interchange::{
    ChannelMapRow, ChannelUseRow, ClipExportRequestRow, ClipNamesRow, MidiFileInfoRow,
    MidiFileKindRow, MidiImportRequestRow, ReportItemRow, ReportKindRow, ReportRow,
    SmfExportRequestRow, SongInfoRow,
};
pub use jobs::{ImportTargetRow, JobKindRow, JobRow, JobStateRow};
pub use keys::{BindingRow, KeyPlaceRow, Keymap, chord_text, key_code_for};
pub use live::InputInfoRow;
pub use media::{MediaOriginRow, MediaRow, MediaUseRow, OfflineReasonRow};
pub use metrics::{
    MetricsCategoryRow, MetricsClockRow, MetricsCountRow, MetricsOverviewRow, MetricsRecorder,
    MetricsSecondsRow, MetricsSongRow, MetricsSongTotalsRow, MetricsSummaryRow, MetricsTotalsRow,
    metrics_delete_all, metrics_overview, metrics_summary,
};
pub use mixer::{
    BusRow, DestRow, GroupRow, MeterRow, MidiLevelRow, MidiMixRow, MixerLevels, MixerSnapshot,
    OutputPathRow, SendRow, StripColourRow, StripKindRow, StripRow, SwatchRow, VcaRow,
};
pub use mixer_chores::{CoProducerPluginRow, CoProducerPluginsRow, co_producer_plugins};
pub use modify::{
    AmountRow, ChangeOpRow, ConditionRow, ConditionTest, CurveRow, ModifyRow, ModifyTemplateRow,
    NoteMapEntry, RuleRow, SelectModeRow, SettingsEdit, SubstituteRow, ValueTargetRow, WaveRow,
};
pub use mpe::{MpeRow, MpeZoneRow};
pub use overviews::{OverviewRows, OverviewStateRow};
pub use pattern::{PatternHitRow, PatternRow, StepCell, StepRowRow, StepSizeRow};
pub use record::{RecordLaneRow, RecordSpecRow, RecordStateRow, set_record_latency_trim};
pub use recovery::RecoveryInfo;
pub use revs::LaneRev;
pub use selection::{SelectionRow, TickRange};
pub use session::click::{ClickModeRow, ClickRow};
pub use session::co_producer_mixer::CoProducerParamsRow;
pub use session::presets::commands::{all_presets_folder, wait_for_preset_writes};
pub use session::presets::{PresetDone, PresetWork};
pub use session::{CopyRow, NotesRow, OpenOptions, RemovedCopiesRow, Session};
pub use snapshot::{
    CurrentPreset, DocSnapshot, IdleUpdate, KeySlotRow, LaneRow, OwnPresetRow, ParamRow,
    ParamValue, PluginFormatTag, PluginPresetsRow, PluginRefRow, PresetFrom, SeqRow, SlotRow,
    SlotStatus, TakeRow, TransportState,
};
pub use stems::{StemTrackRow, StemsImportRequestRow, StemsInfoRow};
pub use step::{
    NoteValueRow, StepInputRow, StepKindRow, StepNoteRow, StepRecordRow, StepResultRow,
    StepStateRow, step_length, step_parse_pitches, step_state_new,
};
pub use strip::{
    LineOpRow, LinePointRow, LineRow, LineShapeRow, LineTargetRow, PeriodRow, SeriesRow,
};
pub use synth::MeasureRow;
pub use templates::SequenceTemplate;
pub use track_plays::TrackPlaysRow;
pub use tracks::TrackKindRow;

/// Starts loading the Built-in Synth's sounds on a thread of their own,
/// so the first Play doesn't wait (plan H5, preflight F10). Off macOS and
/// not offline only; on macOS the system synth needs nothing.
pub fn preload_builtin_synth() {
    #[cfg(not(target_os = "macos"))]
    if !host::offline_mode() {
        core_synth::preload();
    }
}

/// The app is quitting: stops and drops the engine host so no plugin
/// host is still rendering when thread-local destructors run at exit.
/// Call on the main thread after every session was closed; a later Play
/// would simply create a new host.
#[uniffi::export]
pub fn shutdown() -> Result<(), VizError> {
    ffi_guard(|| {
        // Surfaces that say goodbye hear it before the app goes (plan 5f-4 Ruling 4).
        surfaces::goodbye_all();
        host::reset();
        Ok(())
    })
}

/// What a DAWproject file at `path` holds for the app before an import
/// (plan 6d L8): the project rate to make, its tracks and audio files and
/// whether it came from VizDAW. A free function, so it works with no
/// document open; call it off the main thread (it opens and parses the
/// file). Nothing outside the package is looked at. `Model` for a path or
/// file refused (with the reader's sentence), `Io` when it cannot be read.
#[uniffi::export]
pub fn dawproject_info(path: String) -> Result<DawprojectInfoRow, VizError> {
    ffi_guard(|| dawproject::info(&path))
}

/// What an AAF file at `path` holds for the app before an import (plan
/// 6f Task 5): the project rate to make, its tracks, audio files and
/// offline ones, whether it came from VizDAW, and the MIDI file beside it
/// the import would read. A free function, so it works with no document
/// open; call it off the main thread (it opens and reads the file).
/// `Model` for a path or file refused (with the reader's sentence), `Io`
/// when it cannot be read.
#[uniffi::export]
pub fn aaf_info(path: String) -> Result<AafInfoRow, VizError> {
    ffi_guard(|| aaf::info(&path))
}

/// What a folder of stems at `path` holds for the import sheet (stems import,
/// Task 4): its tracks, the tempo range, the guess at the first downbeat and
/// each beat's time, and what can't be imported or may not be right. A free
/// function, so it works with no document open; call it off the main thread
/// (it reads every MIDI file and every WAV's header). It writes nothing.
/// `Model` for a path or folder refused, `Io` when it cannot be read.
#[uniffi::export]
pub fn stems_info(path: String) -> Result<StemsInfoRow, VizError> {
    ffi_guard(|| stems::info(&path))
}

/// Panics inside the guard (test hook): returns `VizError::Internal`.
#[cfg(feature = "test-hooks")]
#[uniffi::export]
pub fn debug_panic() -> Result<(), VizError> {
    ffi_guard(|| -> Result<(), VizError> {
        #[allow(clippy::panic)]
        {
            panic!("debug_panic called")
        }
    })
}
