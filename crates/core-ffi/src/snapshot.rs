//! Snapshot records (copied to Swift) and the queries that build them.

use crate::error::VizError;
use core_model::automation::{ParamScale, ParamTaper, ParamUnit, param_text};
use core_model::document::Document;
use core_model::event::EventBody;
use core_model::ids::SeqId;
use core_model::query::length::seq_length;
use core_model::query::usage::{unresolved_events, use_counts};
use core_model::time::Tick;

/// Display units per beat in `TransportState.position_bbu` ("5.2.480" is
/// halfway through beat 2 of bar 5).
pub const UNITS_PER_BEAT: u32 = 960;

/// The document at sequence level.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DocSnapshot {
    /// Increases with every applied command, undo and redo; never saved.
    pub version: u64,
    /// The present step's serial (`History::present_serial`): a new step
    /// raises it, undo and redo return to the step's own (plan 8f Ruling 4).
    pub step: u64,
    /// File name without `.vizdaw`, or "Untitled".
    pub title: String,
    /// Differs from the last opened or saved document.
    pub dirty: bool,
    /// Label of the step Undo would revert.
    pub undo_label: Option<String>,
    /// Label of the step Redo would reapply.
    pub redo_label: Option<String>,
    /// Every sequence, in ID order.
    pub sequences: Vec<SeqRow>,
    /// Standing problems worth showing (unresolved references): they stay
    /// while the document has them.
    pub warnings: Vec<String>,
    /// Every lane's revision (spec §3.1): editors refetch a lane's events
    /// only when its revision changed.
    pub lane_revs: Vec<crate::revs::LaneRev>,
    /// One-shot notes of the edit that made this snapshot (a crossfade
    /// shortened or dropped; plan 6c), empty for every other snapshot.
    #[uniffi(default = [])]
    pub edit_notes: Vec<String>,
    /// Some track of some sequence is hidden.
    #[uniffi(default = false)]
    pub hidden_tracks: bool,
}

/// A keyboard slot: one key plus a modifier bitmask (1 = shift,
/// 2 = control, 4 = option, 8 = command).
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct KeySlotRow {
    /// The key, e.g. "a" or "F5".
    pub key: String,
    /// Modifier bitmask.
    pub modifiers: u8,
}

/// One sequence.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SeqRow {
    /// Sequence ID.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Number of reference events that use it.
    pub use_count: u32,
    /// Not used by any reference.
    pub top_level: bool,
    /// Length in ticks.
    pub length_ticks: i64,
    /// Number of lanes.
    pub lane_count: u32,
    /// Comment.
    pub comment: String,
    /// The key chord that auditions or inserts it.
    pub keyboard_slot: Option<KeySlotRow>,
}

/// One lane of a sequence.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LaneRow {
    /// Lane ID.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Name of the lane's MIDI destination.
    pub destination: Option<String>,
    /// Events in the active take other than references, regions and
    /// automation points, and the hits of its patterns (one pass each).
    pub midi_event_count: u32,
    /// MIDI regions in the active take.
    #[uniffi(default)]
    pub midi_region_count: u32,
    /// Audio regions in the active take.
    pub region_count: u32,
    /// References in the active take.
    pub reference_count: u32,
    /// Muted.
    pub mute: bool,
    /// Soloed.
    pub solo: bool,
    /// Loops to the sequence end.
    pub looped: bool,
    /// Number of takes.
    pub take_count: u32,
    /// Name of the active take.
    pub active_take: String,
    /// Has a drum layout.
    pub is_drum: bool,
    /// Record-armed.
    pub arm: bool,
    /// The lane's MIDI destination ID.
    pub midi_dest: Option<u64>,
    /// The lane's audio output path ID.
    pub audio_out: Option<u64>,
    /// What the lane records (plan 5c).
    pub input: Option<crate::edit::LaneInputRow>,
    /// When its input is heard (plan 5c).
    pub monitor: crate::edit::MonitorModeRow,
    /// What its MIDI effects act on (format 15).
    pub fx_acts_on: crate::edit::FxActsOnRow,
    /// What the track is for, from its routing (plan tracks Ruling 6).
    pub kind: crate::tracks::TrackKindRow,
    /// Name of the lane's audio output path (an audio track's header shows
    /// it); `None` with no output path.
    #[uniffi(default)]
    pub audio_out_name: Option<String>,
    /// Its MIDI input effect chain (plan 5g-1).
    #[uniffi(default)]
    pub input_fx: Vec<crate::input_fx::InputFxRow>,
    /// Its MPE input decoding (plan 5g-2 Ruling 3), `None` when off.
    #[uniffi(default)]
    pub mpe: Option<crate::mpe::MpeRow>,
    /// Its takes, in order (plan 5c-2 takes Task 1).
    #[uniffi(default)]
    pub takes: Vec<TakeRow>,
    /// The active take's ID.
    #[uniffi(default)]
    pub active_take_id: u64,
    /// Co-Producer made it and the composer has not taken it over (plan
    /// 8b Ruling 1).
    #[uniffi(default)]
    pub co_producer: bool,
    /// Left out of the arrangement; it plays all the same.
    #[uniffi(default)]
    pub hidden: bool,
    /// Its content is locked against changes.
    #[uniffi(default)]
    pub locked: bool,
}

/// One take of a lane, in order (plan 5c-2 takes Task 1).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TakeRow {
    /// Take ID.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Events in the take other than references, regions and
    /// automation points, with patterns' hits (as [`LaneRow::midi_event_count`] counts them).
    pub midi_event_count: u32,
    /// Audio regions in the take.
    pub region_count: u32,
}

/// What a take holds, as the lane row counts its active take.
#[derive(Default)]
struct TakeCounts {
    midi: usize,
    midi_regions: usize,
    audio_regions: usize,
    references: usize,
}

fn take_counts(take: &core_model::lane::Take) -> TakeCounts {
    let mut n = TakeCounts::default();
    for ev in take.events.values() {
        if let (Some(p), EventBody::MidiRegion { length, .. }) = (ev.pattern(), &ev.body) {
            n.midi += usize::try_from(p.hit_count(*length)).unwrap_or(0);
        }
        match ev.body {
            EventBody::Reference { .. } => n.references += 1,
            EventBody::AudioRegion { .. } => n.audio_regions += 1,
            EventBody::MidiRegion { .. } => n.midi_regions += 1,
            EventBody::Automation { .. } => {}
            _ => n.midi += 1,
        }
    }
    n
}

/// What the transport is doing.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TransportState {
    /// Playing (including the release tail after the end).
    pub playing: bool,
    /// The sequence loaded in the engine for this session.
    pub seq: Option<u64>,
    /// Position in ticks.
    pub tick: i64,
    /// Position as bar.beat.unit, [`UNITS_PER_BEAT`] units per beat.
    pub position_bbu: String,
    /// Position in seconds from bar 1 (negative in a pickup).
    pub seconds: f64,
    /// Stream sample rate (0 before the first Play).
    pub sample_rate: f64,
    /// Output device name, "Offline", or "" before the first Play.
    pub device: String,
    /// Real-time faults since the last Play.
    pub faults: Vec<String>,
    /// Messages of the last compile report.
    pub report: Vec<String>,
    /// Host time (ns; `CACurrentMediaTime`'s clock on macOS) when `tick`
    /// was read.
    pub host_time_ns: u64,
    /// Tempo at `tick` in ticks per second.
    pub ticks_per_second: f64,
    /// The device runs at another rate than the project: regions are
    /// muted (5a Ruling 20). Known only once a host exists, i.e. after the
    /// first Play (F19).
    #[uniffi(default = false)]
    pub rate_mismatch: bool,
    /// Record's count-in is playing: the transport rolls when it ends
    /// (plan 5d-1 Ruling 7).
    #[uniffi(default = false)]
    pub counting_in: bool,
    /// The project's metronome settings (groups-vcas-transport Ruling 19;
    /// the Click item's check). Always given by a session.
    #[uniffi(default)]
    pub click: Option<crate::session::click::ClickRow>,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Converts an FFI ID back to a sequence ID, rejecting unknown ones.
pub fn seq_id(doc: &Document, seq: u64) -> Result<SeqId, VizError> {
    let id = SeqId(seq);
    doc.sequence(id)?;
    Ok(id)
}

/// The sequence rows of `doc`.
pub fn seq_rows(doc: &Document) -> Result<Vec<SeqRow>, VizError> {
    let uses = use_counts(doc);
    doc.sequences()
        .values()
        .map(|s| {
            let use_count = uses.get(&s.id).copied().unwrap_or(0);
            Ok(SeqRow {
                id: s.id.0,
                name: s.name.clone(),
                use_count: count(use_count),
                top_level: use_count == 0,
                length_ticks: seq_length(doc, s.id)?.0,
                lane_count: count(s.lanes.len()),
                comment: s.comment.clone(),
                keyboard_slot: s.keyboard_slot.as_ref().map(|k| KeySlotRow {
                    key: k.key.clone(),
                    modifiers: k.modifiers,
                }),
            })
        })
        .collect()
}

/// The lane rows of sequence `seq`.
pub fn lane_rows(doc: &Document, seq: u64) -> Result<Vec<LaneRow>, VizError> {
    let sid = seq_id(doc, seq)?;
    let s = doc.sequence(sid)?;
    s.lanes
        .iter()
        .map(|l| {
            let held = l.active().map(take_counts).unwrap_or_default();
            let takes = l
                .takes
                .iter()
                .map(|t| {
                    let held = take_counts(t);
                    TakeRow {
                        id: t.id.0,
                        name: t.name.clone(),
                        midi_event_count: count(held.midi),
                        region_count: count(held.audio_regions),
                    }
                })
                .collect();
            Ok(LaneRow {
                id: l.id.0,
                name: l.name.clone(),
                destination: l
                    .midi_dest
                    .and_then(|d| doc.instruments().get(&d).map(|d| d.name.clone())),
                midi_event_count: count(held.midi),
                midi_region_count: count(held.midi_regions),
                region_count: count(held.audio_regions),
                reference_count: count(held.references),
                mute: l.mute,
                solo: l.solo,
                looped: l.looped,
                take_count: count(l.takes.len()),
                active_take: l.active().map(|t| t.name.clone()).unwrap_or_default(),
                is_drum: l.drum.is_some(),
                arm: l.arm,
                midi_dest: l.midi_dest.map(|d| d.0),
                audio_out: l.audio_out.map(|o| o.0),
                input: l.input.as_ref().map(Into::into),
                monitor: l.monitor.into(),
                fx_acts_on: l.acts_on.into(),
                kind: crate::tracks::track_kind(doc, sid, l.id)?,
                audio_out_name: l
                    .audio_out
                    .and_then(|o| doc.outputs().get(&o).map(|p| p.name.clone())),
                input_fx: l.input_fx.iter().map(Into::into).collect(),
                mpe: l.mpe.map(Into::into),
                takes,
                active_take_id: l.active_take.0,
                co_producer: l.co_producer,
                hidden: l.hidden,
                locked: l.locked,
            })
        })
        .collect()
}

/// Problems worth showing for `doc`.
pub fn warnings(doc: &Document) -> Vec<String> {
    let n = unresolved_events(doc).len();
    if n == 0 {
        Vec::new()
    } else {
        vec![if n == 1 {
            "1 MIDI event has no destination".into()
        } else {
            format!("{n} MIDI events have no destination")
        }]
    }
}

/// `tick` in `seq` as "bar.beat.unit".
pub fn position_bbu(doc: &Document, seq: SeqId, tick: Tick) -> String {
    doc.sequence(seq).map_or_else(
        |_| String::new(),
        |s| {
            let p = s.meter.tick_to_bbu(tick, UNITS_PER_BEAT);
            format!("{}.{}.{}", p.bar, p.beat, p.unit)
        },
    )
}

/// `tick` in `seq` as seconds from bar 1, through the sequence's tempo map.
pub fn seconds(doc: &Document, seq: SeqId, tick: Tick) -> f64 {
    doc.sequence(seq)
        .map_or(0.0, |s| s.tempo.tick_to_seconds(tick))
}

/// A plugin format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PluginFormatTag {
    /// Audio Unit (v2 or v3).
    Au,
    /// CLAP.
    Clap,
    /// VST3.
    Vst3,
    /// One of VizDAW's built-in effects.
    Builtin,
}

impl From<core_model::mixer::PluginFormat> for PluginFormatTag {
    fn from(f: core_model::mixer::PluginFormat) -> Self {
        match f {
            core_model::mixer::PluginFormat::Au => PluginFormatTag::Au,
            core_model::mixer::PluginFormat::Clap => PluginFormatTag::Clap,
            core_model::mixer::PluginFormat::Vst3 => PluginFormatTag::Vst3,
            core_model::mixer::PluginFormat::Builtin => PluginFormatTag::Builtin,
        }
    }
}

impl From<PluginFormatTag> for core_model::mixer::PluginFormat {
    fn from(f: PluginFormatTag) -> Self {
        match f {
            PluginFormatTag::Au => core_model::mixer::PluginFormat::Au,
            PluginFormatTag::Clap => core_model::mixer::PluginFormat::Clap,
            PluginFormatTag::Vst3 => core_model::mixer::PluginFormat::Vst3,
            PluginFormatTag::Builtin => core_model::mixer::PluginFormat::Builtin,
        }
    }
}

/// Which plugin, as the app names it (spec §4 `PluginRef`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PluginRefRow {
    /// Format.
    pub format: PluginFormatTag,
    /// AU `type/subtype/manufacturer`, the CLAP id, or the VST3 class ID.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Vendor.
    pub vendor: String,
    /// Version.
    pub version: String,
}

impl From<&core_model::mixer::PluginRef> for PluginRefRow {
    fn from(p: &core_model::mixer::PluginRef) -> Self {
        PluginRefRow {
            format: p.format.into(),
            id: p.id.clone(),
            name: p.name.clone(),
            vendor: p.vendor.clone(),
            version: p.version.clone(),
        }
    }
}

impl From<&PluginRefRow> for core_model::mixer::PluginRef {
    fn from(p: &PluginRefRow) -> Self {
        core_model::mixer::PluginRef {
            format: p.format.into(),
            id: p.id.clone(),
            name: p.name.clone(),
            vendor: p.vendor.clone(),
            version: p.version.clone(),
        }
    }
}

/// Where a plugin slot stands.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SlotStatus {
    /// Loading.
    Loading,
    /// Running.
    Live,
    /// A placeholder (spec §9): it failed to load, is disabled, missing or
    /// blocklisted, or safe mode keeps it off; audio passes through.
    Placeholder {
        /// Why, as shown in the slot and its window.
        reason: String,
    },
}

/// One plugin slot: an insert, or a plugin instrument's own slot.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SlotRow {
    /// Instance ID.
    pub id: u64,
    /// The plugin.
    pub plugin: PluginRefRow,
    /// A plugin instrument's own slot (not an insert).
    pub instrument: bool,
    /// Bypassed.
    pub bypass: bool,
    /// Strip feeding its sidechain input.
    pub sidechain: Option<u64>,
    /// Loading, running or a placeholder.
    pub status: SlotStatus,
    /// Latency in frames (running plugins).
    pub latency: u32,
    /// It has a sidechain input (only then the sidechain menu shows).
    pub has_sidechain_input: bool,
    /// Output ports (multi-output instruments have more than one).
    pub outputs: u32,
    /// It has its own editor (otherwise its window lists its
    /// parameters).
    pub has_editor: bool,
}

/// What a plugin timer tick changed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct IdleUpdate {
    /// The document, when plugin-UI gestures became undo steps.
    pub snapshot: Option<DocSnapshot>,
    /// Slots finished loading, failed, restarted or came back: refetch
    /// the mixer.
    pub slots_changed: bool,
    /// Slots whose parameter list or values changed outside a gesture.
    pub params_changed: Vec<u64>,
    /// New problems: plugins that failed to load or refused their saved
    /// state; media that failed to read.
    pub problems: Vec<String>,
    /// The media rows changed (a job finished, media went offline):
    /// refetch `Session.media`.
    #[uniffi(default = false)]
    pub media_changed: bool,
    /// Plugins still loading; none given when this tick did not look.
    #[uniffi(default = None)]
    pub plugins_loading: Option<u32>,
    /// Waveform overviews or sample windows became available: views
    /// showing `Pending` or `Coarse` waveforms ask again (plan 5b).
    #[uniffi(default = false)]
    pub overviews_changed: bool,
    /// Open editors that asked for a new size (in points): their windows
    /// follow. At most one per slot, the latest.
    #[uniffi(default)]
    pub editor_resize: Vec<crate::editor::EditorResize>,
}

/// One plugin parameter and its current value.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ParamRow {
    /// Stable ID.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Group path (`/`-separated, may be empty).
    pub module: String,
    /// Lowest value.
    pub min: f64,
    /// Highest value.
    pub max: f64,
    /// Default value.
    pub default: f64,
    /// Current value.
    pub value: f64,
    /// Whole values only.
    pub stepped: bool,
    /// Automatable.
    pub automatable: bool,
    /// Hidden from the user.
    pub hidden: bool,
    /// The plugin only reports it; the user cannot set it.
    #[uniffi(default = false)]
    pub read_only: bool,
    /// How 0–1 maps onto the range (linear but for built-ins).
    #[uniffi(default)]
    pub taper: ParamTaperTag,
    /// The unit its value is shown in.
    #[uniffi(default)]
    pub unit: ParamUnitTag,
    /// The names of a stepped parameter's values (built-ins).
    #[uniffi(default)]
    pub choices: Vec<String>,
    /// The current value as text ([`param_text`]).
    #[uniffi(default)]
    pub text: String,
}

impl ParamRow {
    /// The row of host parameter `i` at plain `value`.
    pub fn from_info(i: core_host::ParamInfo, value: f64) -> ParamRow {
        let text = param_text(value, i.unit, &i.choices, i.stepped);
        ParamRow {
            id: i.id.0,
            value,
            name: i.name,
            module: i.module,
            min: i.min,
            max: i.max,
            default: i.default,
            stepped: i.stepped,
            automatable: i.automatable,
            hidden: i.hidden,
            read_only: i.read_only,
            taper: i.taper.into(),
            unit: i.unit.into(),
            choices: i.choices,
            text,
        }
    }

    /// Its range and taper, for mapping 0–1 to a plain value and back.
    pub fn scale(&self) -> ParamScale {
        ParamScale {
            min: self.min,
            max: self.max,
            stepped: self.stepped,
            taper: self.taper.into(),
        }
    }

    /// Plain `v` as this parameter's text (unit, choice names).
    pub fn text_of(&self, v: f64) -> String {
        param_text(v, self.unit.into(), &self.choices, self.stepped)
    }
}

/// Whose a preset is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PresetFrom {
    /// Built into a built-in effect.
    Factory,
    /// The user saved it.
    Yours,
}

/// The preset a slot shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CurrentPreset {
    /// Whose it is.
    pub from: PresetFrom,
    /// Its name.
    pub name: String,
}

/// One of the user's presets.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OwnPresetRow {
    /// Its name. Two may have one name.
    pub name: String,
    /// Which file it was when listed, as 64 hexadecimal digits: what
    /// replacing, renaming and deleting need.
    pub mark: String,
}

/// The presets for the plug-in in a slot, and the one it shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct PluginPresetsRow {
    /// A built-in's factory presets, in its order; none for any other.
    pub factory: Vec<String>,
    /// The user's, by name, as last listed.
    pub yours: Vec<OwnPresetRow>,
    /// How many files could not be read.
    pub unreadable: u32,
    /// There are more files than are listed.
    pub more: bool,
    /// The one the slot shows; none after a change.
    pub current: Option<CurrentPreset>,
    /// Why no preset can be used now: the plug-in is not running.
    pub off_reason: Option<String>,
    /// False: this slot has no presets at all (the looper, no plug-in).
    pub offered: bool,
}

/// A parameter's taper (spec §10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ParamTaperTag {
    /// Evenly over the range.
    #[default]
    Linear,
    /// Evenly over the range's ratio.
    Log,
}

impl From<ParamTaper> for ParamTaperTag {
    fn from(t: ParamTaper) -> Self {
        match t {
            ParamTaper::Linear => ParamTaperTag::Linear,
            ParamTaper::Log => ParamTaperTag::Log,
        }
    }
}

impl From<ParamTaperTag> for ParamTaper {
    fn from(t: ParamTaperTag) -> Self {
        match t {
            ParamTaperTag::Linear => ParamTaper::Linear,
            ParamTaperTag::Log => ParamTaper::Log,
        }
    }
}

/// The unit a parameter's value is shown in (spec §10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ParamUnitTag {
    /// A plain number.
    #[default]
    None,
    /// Decibels.
    Db,
    /// Hertz.
    Hz,
    /// Milliseconds.
    Ms,
    /// Seconds.
    Seconds,
    /// Percent.
    Percent,
    /// A ratio.
    Ratio,
}

impl From<ParamUnit> for ParamUnitTag {
    fn from(u: ParamUnit) -> Self {
        match u {
            ParamUnit::None => ParamUnitTag::None,
            ParamUnit::Db => ParamUnitTag::Db,
            ParamUnit::Hz => ParamUnitTag::Hz,
            ParamUnit::Ms => ParamUnitTag::Ms,
            ParamUnit::Seconds => ParamUnitTag::Seconds,
            ParamUnit::Percent => ParamUnitTag::Percent,
            ParamUnit::Ratio => ParamUnitTag::Ratio,
        }
    }
}

impl From<ParamUnitTag> for ParamUnit {
    fn from(u: ParamUnitTag) -> Self {
        match u {
            ParamUnitTag::None => ParamUnit::None,
            ParamUnitTag::Db => ParamUnit::Db,
            ParamUnitTag::Hz => ParamUnit::Hz,
            ParamUnitTag::Ms => ParamUnit::Ms,
            ParamUnitTag::Seconds => ParamUnit::Seconds,
            ParamUnitTag::Percent => ParamUnit::Percent,
            ParamUnitTag::Ratio => ParamUnit::Ratio,
        }
    }
}

/// A parameter value to record.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct ParamValue {
    /// Parameter ID.
    pub id: u64,
    /// Value.
    pub value: f64,
}
