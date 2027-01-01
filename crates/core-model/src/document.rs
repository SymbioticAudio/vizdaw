//! The document: settings, instrument list, outputs, media pool and
//! sequences, plus a derived event index.

use crate::arc_map::ArcMap;
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody};
use crate::format::AudioFormat;
use crate::ids::{
    AnyId, Counters, DestId, EventId, LaneId, MediaId, OutputPathId, PluginInstanceId, SeqId,
    StateBlobId, StripId, TakeId,
};
use crate::lane::{Lane, Take};
use crate::midi_region::{NOT_A_HOME, check_home};
use crate::mixer::{BUILTIN_SYNTH_REF, Mixer, PluginRef, PluginSlot, derive_mixer};
use crate::modify::ModifyTemplate;
use crate::sequence::Sequence;
use crate::time::Tick;
use im::{OrdMap, OrdSet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Project-wide settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Undo depth limit (default 200).
    pub history_depth: u32,
    /// Autosave copies to keep (default 10).
    pub autosave_keep: u32,
    /// Named select-and-modify templates.
    pub templates: ArcMap<String, ModifyTemplate>,
    /// The project's audio format: every media file is stored in it
    /// (sub-project 5 spec §4.1).
    pub format: AudioFormat,
    /// MIDI-learn maps whose targets are project objects (sub-project 5
    /// spec §4.8; plan 5f-1 Ruling 6). Absent in files when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub learn: Vec<crate::learn::LearnMap>,
    /// Song info (plan 6a; format version 8). Absent in files when empty.
    #[serde(default, skip_serializing_if = "SongInfo::is_empty")]
    pub info: SongInfo,
    /// The project's stable ID (plan 6a): 36 characters of lowercase hex
    /// in 8-4-4-4-12 groups, stamped when the project is first saved.
    /// Absent in files until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// The metronome (groups-vcas-transport Ruling 19; format version
    /// 11). Absent in files while it is the default.
    #[serde(default, skip_serializing_if = "ClickSettings::is_default")]
    pub click: ClickSettings,
}

/// The quietest click level in dB.
pub const CLICK_LEVEL_MIN_DB: f64 = -60.0;
/// The loudest click level in dB.
pub const CLICK_LEVEL_MAX_DB: f64 = 0.0;

/// When the metronome clicks (Ruling 19).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClickMode {
    /// Every beat while the transport plays.
    #[default]
    PlayAndRecord,
    /// Only while a record pass runs, its pre-roll included.
    RecordOnly,
}

/// The project's metronome settings (Ruling 19): saved per project.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClickSettings {
    /// Whether it clicks.
    pub on: bool,
    /// Its level in dB, [`CLICK_LEVEL_MIN_DB`] to [`CLICK_LEVEL_MAX_DB`]:
    /// it scales both the accent's and the other beats' peaks.
    pub level_db: f64,
    /// When it clicks.
    pub mode: ClickMode,
}

impl Default for ClickSettings {
    fn default() -> Self {
        ClickSettings {
            on: false,
            level_db: -6.0,
            mode: ClickMode::PlayAndRecord,
        }
    }
}

impl ClickSettings {
    /// Whether these are the defaults (then a file leaves them out).
    pub fn is_default(&self) -> bool {
        *self == ClickSettings::default()
    }

    /// `ModelError::Range` for a level that is not finite or not within
    /// [`CLICK_LEVEL_MIN_DB`]..=[`CLICK_LEVEL_MAX_DB`].
    pub fn check(&self) -> Result<()> {
        if self.level_db.is_finite()
            && (CLICK_LEVEL_MIN_DB..=CLICK_LEVEL_MAX_DB).contains(&self.level_db)
        {
            Ok(())
        } else {
            Err(ModelError::range("click.level_db", self.level_db))
        }
    }
}

/// The longest song-info field, and the longest region name, in bytes.
pub const MAX_INFO_BYTES: usize = 4096;

/// Whether `s` is a project ID: 36 characters, lowercase hex in 8-4-4-4-12
/// groups.
pub fn check_project_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

/// Song info: the descriptive fields a MIDI or music file can carry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SongInfo {
    /// Title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Artist.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    /// Album.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// Original artist.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_artist: Option<String>,
    /// Composer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer: Option<String>,
    /// Songwriter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub songwriter: Option<String>,
    /// Producer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer: Option<String>,
    /// Arranger.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arranger: Option<String>,
    /// Year.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    /// Genre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    /// Copyright.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    /// Website.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    /// Free-form comment (may span lines).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

impl SongInfo {
    /// The 13 fields in declaration order.
    pub fn fields(&self) -> [&Option<String>; 13] {
        [
            &self.title,
            &self.artist,
            &self.album,
            &self.original_artist,
            &self.composer,
            &self.songwriter,
            &self.producer,
            &self.arranger,
            &self.year,
            &self.genre,
            &self.copyright,
            &self.website,
            &self.comment,
        ]
    }

    /// The 13 fields in declaration order, mutably.
    pub fn fields_mut(&mut self) -> [&mut Option<String>; 13] {
        [
            &mut self.title,
            &mut self.artist,
            &mut self.album,
            &mut self.original_artist,
            &mut self.composer,
            &mut self.songwriter,
            &mut self.producer,
            &mut self.arranger,
            &mut self.year,
            &mut self.genre,
            &mut self.copyright,
            &mut self.website,
            &mut self.comment,
        ]
    }

    /// Whether every field is unset.
    pub fn is_empty(&self) -> bool {
        self.fields().iter().all(|f| f.is_none())
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            history_depth: 200,
            autosave_keep: 10,
            templates: ArcMap::new(),
            format: AudioFormat::DEFAULT,
            learn: Vec::new(),
            info: SongInfo::default(),
            project_id: None,
            click: ClickSettings::default(),
        }
    }
}

/// An instrument-list entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    /// Destination ID.
    pub id: DestId,
    /// Display name.
    pub name: String,
    /// Where events go.
    pub kind: DestKind,
    /// Patch sent when the destination is first used.
    pub default_patch: Option<Patch>,
    /// An external MIDI destination's return latency (spec §4.5a): from a
    /// note leaving to its sound at the synth's audio output (the MIDI
    /// interface plus the synth's response), in ms,
    /// 0–[`MAX_RETURN_LATENCY_MS`]. Absent in files when 0 (plan 5c-2
    /// Ruling 1).
    #[serde(default, skip_serializing_if = "is_zero_ms")]
    pub return_latency_ms: f32,
    /// An external MIDI destination's mix (plan 5g-1b; spec §6.8a): the
    /// volume, pan and mute its MIDI strip sends as controller messages.
    /// Absent in files when default.
    #[serde(default, skip_serializing_if = "MidiMix::is_default")]
    pub midi_mix: MidiMix,
    /// MPE output (plan 5g-2 Ruling 7): notes rotate across this zone's
    /// member channels. Absent in files when off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpe: Option<crate::mpe::MpeConfig>,
}

/// The pan value that is centre (MIDI CC 10).
pub const MIDI_CENTRE: u8 = 64;

/// A MIDI strip's mix (plan 5g-1b): volume and pan are controller values
/// (0–127) or `None` while never set, so nothing is sent for them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiMix {
    /// Volume (CC 7), 0–127; `None` until set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<u8>,
    /// Pan (CC 10), 0–127 with [`MIDI_CENTRE`] in the middle; `None` until set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<u8>,
    /// Mute.
    #[serde(default, skip_serializing_if = "is_false")]
    pub mute: bool,
}

impl MidiMix {
    /// True when nothing is set.
    pub fn is_default(&self) -> bool {
        *self == MidiMix::default()
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The largest return latency a destination may have (spec §4.5a).
pub const MAX_RETURN_LATENCY_MS: f32 = 500.0;

fn is_zero_ms(v: &f32) -> bool {
    *v == 0.0
}

/// Destination kinds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DestKind {
    /// A MIDI endpoint with a UMP group and channel (each 0–15).
    MidiEndpoint {
        /// Opaque endpoint reference (defined by 2b).
        endpoint_ref: String,
        /// UMP group.
        group: u8,
        /// Channel.
        channel: u8,
    },
    /// A hosted plugin instrument (group 0, channel 0) and its own slot.
    PluginInstrument {
        /// The instrument's plugin instance.
        slot: PluginSlot,
    },
}

impl DestKind {
    /// A plugin instrument whose slot holds `PluginRef::from_legacy(name)`
    /// with instance ID 0; `AddDestination` and `EditDestination` ignore the
    /// caller's ID and allocate a fresh one (an edit to the same plugin keeps
    /// the existing slot).
    pub fn plugin(name: &str) -> DestKind {
        DestKind::PluginInstrument {
            slot: PluginSlot::new(PluginInstanceId(0), PluginRef::from_legacy(name)),
        }
    }

    /// True for an external MIDI destination (spec §4.5a): a MIDI endpoint
    /// that is not the built-in synth (plan 5c-2 Ruling 2).
    pub fn is_external(&self) -> bool {
        matches!(self, DestKind::MidiEndpoint { .. }) && !self.is_builtin_synth()
    }

    /// True for MIDI endpoints that play on the built-in synth.
    pub fn is_builtin_synth(&self) -> bool {
        matches!(self, DestKind::MidiEndpoint { endpoint_ref, .. } if endpoint_ref == BUILTIN_SYNTH_REF)
    }
}

/// Where a plugin slot lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotOwner {
    /// A plugin instrument destination's own slot.
    Instrument(DestId),
    /// Insert `index` of a strip.
    Insert(StripId, usize),
    /// A strip's EQ slot (plan 7b Ruling 7).
    Eq(StripId),
}

/// Program and optional bank `(msb, lsb)`, each 0–127.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    /// Program 0–127.
    pub program: u8,
    /// Bank select.
    pub bank: Option<(u8, u8)>,
}

/// An audio output path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputPath {
    /// Output ID.
    pub id: OutputPathId,
    /// Display name.
    pub name: String,
    /// Opaque engine bus or hardware output reference.
    pub reference: String,
}

/// A media-pool item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaItem {
    /// Media ID.
    pub id: MediaId,
    /// Path relative to the package, e.g. `Media/kick.wav`.
    pub path: String,
    /// Sample rate in Hz (> 0).
    pub sample_rate: u32,
    /// Channel count (> 0).
    pub channels: u16,
    /// Length in sample frames.
    pub length_frames: u64,
    /// BLAKE3 hex of the CAF's audio bytes; `None` in projects older than
    /// version 3 (5a Ruling 4).
    pub content_hash: Option<String>,
    /// Display name (defaults to the file stem).
    pub name: String,
    /// Where the media came from.
    pub origin: MediaOrigin,
}

/// Where a media item came from (sub-project 5 spec §4.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MediaOrigin {
    /// Imported (converted) from a file.
    Imported {
        /// The original file's name.
        original_name: String,
    },
    /// Recorded in a recording pass.
    Recorded {
        /// The pass number.
        pass: u32,
    },
    /// A bounce placed into the project.
    Bounced,
    /// Returned by the external sample editor.
    ExternalEdit {
        /// The item the edit started from.
        from: MediaId,
    },
    /// Recorded by a looper, as a layer of a loop.
    Looped,
}

impl Default for MediaOrigin {
    fn default() -> MediaOrigin {
        MediaOrigin::Imported {
            original_name: String::new(),
        }
    }
}

impl MediaItem {
    /// `path`'s file name and stem (`("a.caf", "a")`).
    pub fn file_parts(path: &str) -> (String, String) {
        let file = path.rsplit('/').next().unwrap_or(path).to_string();
        let stem = match file.rsplit_once('.') {
            Some((s, _)) if !s.is_empty() => s.to_string(),
            _ => file.clone(),
        };
        (file, stem)
    }
}

/// A MIDI region in the region index: its take, then its ID.
type RegionKey = (SeqId, LaneId, TakeId, EventId);

/// Where an event lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventLoc {
    /// Owning sequence.
    pub seq: SeqId,
    /// Owning lane.
    pub lane: LaneId,
    /// Owning take.
    pub take: TakeId,
    /// The event's tick (part of its take key).
    pub tick: Tick,
}

/// A whole project. Immutable from outside the crate: change it with
/// commands. Cloning is cheap (persistent collections).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(into = "DocumentRepr", try_from = "DocumentRepr")]
pub struct Document {
    settings: Settings,
    instruments: ArcMap<DestId, Destination>,
    outputs: ArcMap<OutputPathId, OutputPath>,
    media: ArcMap<MediaId, MediaItem>,
    sequences: ArcMap<SeqId, Sequence>,
    mixer: Mixer,
    /// Plugin state blobs by ID (Plan Ruling 8). Never serialized into
    /// `project.json`; `file::save`/`load` keep them in `PluginState/`.
    states: OrdMap<StateBlobId, Arc<[u8]>>,
    counters: Counters,
    /// Derived, never serialized: event ID -> location.
    index: ArcMap<EventId, EventLoc>,
    /// Derived, never serialized: the MIDI regions, by take, so the owner
    /// rules find a take's regions without walking its events.
    regions: OrdSet<RegionKey>,
    /// Derived, never serialized: whether any Co-Producer mark may be in
    /// it ([`Document::may_have_marks`]).
    marks: MayHaveMarks,
}

/// Whether a document may hold Co-Producer marks (plan 8b Ruling 1):
/// false only when it surely holds none, so a hand step on it can skip
/// [`crate::marks::settle`]. Set when a file with marks is read and by
/// every acting step; never cleared, so a song whose marks were all taken
/// over keeps settling. It is a cache, not content: equality ignores it.
#[derive(Debug, Clone, Copy, Default)]
struct MayHaveMarks(bool);

impl PartialEq for MayHaveMarks {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Whether any track, strip, send, plug-in slot, group or VCA of these is
/// marked.
fn holds_marks<'a>(
    instruments: impl Iterator<Item = &'a Destination>,
    sequences: impl Iterator<Item = &'a Sequence>,
    mixer: &Mixer,
) -> bool {
    let inst = |d: &Destination| matches!(&d.kind, DestKind::PluginInstrument { slot } if slot.co_producer);
    let mut insts = instruments;
    let mut seqs = sequences;
    insts.any(inst)
        || seqs.any(|s| s.lanes.iter().any(|l| l.co_producer))
        || mixer.strips().values().any(|s| {
            s.co_producer
                || s.sends.iter().any(|x| x.co_producer)
                || s.chain().any(|p| p.co_producer)
        })
        || mixer.groups().values().any(|g| g.co_producer)
        || mixer.vcas().values().any(|v| v.co_producer)
}

impl Default for Document {
    fn default() -> Self {
        Document::new()
    }
}

/// The serialized shape of a [`Document`]: collections are arrays ordered by
/// ID, each element carrying its own ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentRepr {
    /// Settings.
    pub settings: Settings,
    /// Instrument list.
    pub instruments: Vec<Destination>,
    /// Output paths.
    pub outputs: Vec<OutputPath>,
    /// Media pool.
    pub media: Vec<MediaItem>,
    /// Sequences.
    pub sequences: Vec<Sequence>,
    /// The mixer; `None` (version-1 input, programmatic construction)
    /// derives one (Plan Ruling 6).
    #[serde(default)]
    pub mixer: Option<Mixer>,
    /// ID counters.
    pub counters: Counters,
}

impl From<Document> for DocumentRepr {
    fn from(d: Document) -> Self {
        DocumentRepr {
            settings: d.settings,
            instruments: d.instruments.values().cloned().collect(),
            outputs: d.outputs.values().cloned().collect(),
            media: d.media.values().cloned().collect(),
            sequences: d.sequences.values().cloned().collect(),
            mixer: Some(d.mixer),
            counters: d.counters,
        }
    }
}

fn collect_unique<K: Ord + Clone + std::fmt::Display, V: Clone>(
    items: Vec<V>,
    key: impl Fn(&V) -> K,
    what: &str,
) -> std::result::Result<ArcMap<K, V>, String> {
    let mut m = ArcMap::new();
    for v in items {
        let k = key(&v);
        if m.insert(k.clone(), v).is_some() {
            return Err(format!("duplicate {what} id {k}"));
        }
    }
    Ok(m)
}

impl TryFrom<DocumentRepr> for Document {
    type Error = String;
    fn try_from(r: DocumentRepr) -> std::result::Result<Self, String> {
        let instruments = collect_unique(r.instruments, |v| v.id, "destination")?;
        let outputs = collect_unique(r.outputs, |v| v.id, "output")?;
        let mut counters = r.counters;
        let mixer = match r.mixer {
            Some(m) => m,
            None => derive_mixer(instruments.values(), outputs.values(), &mut counters),
        };
        let sequences = collect_unique(r.sequences, |v| v.id, "sequence")?;
        let marks = MayHaveMarks(holds_marks(
            instruments.values(),
            sequences.values(),
            &mixer,
        ));
        let mut d = Document {
            settings: r.settings,
            instruments,
            outputs,
            media: collect_unique(r.media, |v| v.id, "media")?,
            sequences,
            mixer,
            states: OrdMap::new(),
            counters,
            index: ArcMap::new(),
            regions: OrdSet::new(),
            marks,
        };
        d.rebuild_index()?;
        Ok(d)
    }
}

impl Document {
    /// An empty document with default settings and a mixer holding only
    /// the master strip.
    pub fn new() -> Document {
        let mut counters = Counters::default();
        let mixer = Mixer::new(counters.alloc_strip());
        Document {
            settings: Settings::default(),
            instruments: ArcMap::new(),
            outputs: ArcMap::new(),
            media: ArcMap::new(),
            sequences: ArcMap::new(),
            mixer,
            states: OrdMap::new(),
            counters,
            index: ArcMap::new(),
            regions: OrdSet::new(),
            marks: MayHaveMarks(false),
        }
    }

    /// Builds a document from parts (used by importers and tests). Rejects
    /// duplicate IDs; run [`crate::rules::validate`] for the full checks.
    pub fn from_parts(repr: DocumentRepr) -> Result<Document> {
        Document::try_from(repr).map_err(|p| ModelError::Corrupt { problems: vec![p] })
    }

    /// Whether it may hold Co-Producer marks (plan 8b Ruling 1): false
    /// only when it surely holds none. A song read from a file with marks,
    /// or changed by any Co-Producer step, says true from then on.
    pub fn may_have_marks(&self) -> bool {
        self.marks.0
    }

    pub(crate) fn set_may_have_marks(&mut self) {
        self.marks = MayHaveMarks(true);
    }

    /// Settings.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    /// Instrument list.
    pub fn instruments(&self) -> &ArcMap<DestId, Destination> {
        &self.instruments
    }
    /// Output paths.
    pub fn outputs(&self) -> &ArcMap<OutputPathId, OutputPath> {
        &self.outputs
    }
    /// Media pool.
    pub fn media(&self) -> &ArcMap<MediaId, MediaItem> {
        &self.media
    }
    /// Sequences.
    pub fn sequences(&self) -> &ArcMap<SeqId, Sequence> {
        &self.sequences
    }
    /// ID counters.
    pub fn counters(&self) -> &Counters {
        &self.counters
    }

    /// The mixer.
    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }

    /// Where plugin instance `id` lives.
    pub fn find_slot(&self, id: PluginInstanceId) -> Option<SlotOwner> {
        for d in self.instruments.values() {
            if let DestKind::PluginInstrument { slot } = &d.kind {
                if slot.id == id {
                    return Some(SlotOwner::Instrument(d.id));
                }
            }
        }
        if let Some(s) = self
            .mixer
            .strips()
            .values()
            .find(|s| s.eq.as_ref().is_some_and(|p| p.id == id))
        {
            return Some(SlotOwner::Eq(s.id));
        }
        self.mixer
            .inserts()
            .find(|(_, _, p)| p.id == id)
            .map(|(s, i, _)| SlotOwner::Insert(s, i))
    }

    /// Plugin instance `id`'s slot.
    pub fn plugin_slot(&self, id: PluginInstanceId) -> Option<&PluginSlot> {
        match self.find_slot(id)? {
            SlotOwner::Instrument(d) => match &self.instruments.get(&d)?.kind {
                DestKind::PluginInstrument { slot } => Some(slot),
                DestKind::MidiEndpoint { .. } => None,
            },
            SlotOwner::Insert(s, i) => self.mixer.strip(s).ok()?.inserts.get(i),
            SlotOwner::Eq(s) => self.mixer.strip(s).ok()?.eq.as_ref(),
        }
    }

    /// The bytes of state blob `id`, when loaded.
    pub fn state_blob(&self, id: StateBlobId) -> Option<&[u8]> {
        self.states.get(&id).map(|b| &b[..])
    }

    /// State blob `id` as stored, when loaded: shared, not copied, so a
    /// reader can tell the same bytes by pointer.
    pub fn state_arc(&self, id: StateBlobId) -> Option<Arc<[u8]>> {
        self.states.get(&id).cloned()
    }

    /// Every loaded state blob as stored (for the history's byte budget).
    pub(crate) fn state_arcs(&self) -> impl Iterator<Item = &Arc<[u8]>> {
        self.states.values()
    }

    /// Every blob a plugin slot points at.
    pub fn referenced_states(&self) -> BTreeSet<StateBlobId> {
        let insts = self.instruments.values().filter_map(|d| match &d.kind {
            DestKind::PluginInstrument { slot } => slot.state,
            DestKind::MidiEndpoint { .. } => None,
        });
        let inserts = self.mixer.slots().filter_map(|(_, p)| p.state);
        insts.chain(inserts).collect()
    }

    /// Referenced blobs whose bytes are not loaded (a missing file).
    pub fn missing_states(&self) -> Vec<StateBlobId> {
        self.referenced_states()
            .into_iter()
            .filter(|id| !self.states.contains_key(id))
            .collect()
    }

    /// A sequence by ID.
    pub fn sequence(&self, id: SeqId) -> Result<&Sequence> {
        self.sequences
            .get(&id)
            .ok_or(ModelError::UnknownId(AnyId::Seq(id)))
    }

    /// A lane by ID.
    pub fn lane(&self, seq: SeqId, lane: LaneId) -> Result<&Lane> {
        self.sequence(seq)?
            .lane(lane)
            .ok_or(ModelError::UnknownId(AnyId::Lane(lane)))
    }

    /// Where an event lives.
    pub fn locate(&self, id: EventId) -> Result<EventLoc> {
        self.index
            .get(&id)
            .copied()
            .ok_or(ModelError::UnknownId(AnyId::Event(id)))
    }

    /// An event and its location.
    pub fn event(&self, id: EventId) -> Result<(&Event, EventLoc)> {
        let loc = self.locate(id)?;
        let ev = self
            .lane(loc.seq, loc.lane)?
            .take(loc.take)
            .and_then(|t| t.events.get(&(loc.tick, id)))
            .ok_or(ModelError::UnknownId(AnyId::Event(id)))?;
        Ok((ev, loc))
    }

    /// Every event in every take, with its location.
    pub fn all_events(&self) -> impl Iterator<Item = (EventLoc, &Event)> + '_ {
        self.sequences.values().flat_map(|s| {
            s.lanes.iter().flat_map(move |l| {
                l.takes.iter().flat_map(move |t| {
                    t.events.values().map(move |e| {
                        (
                            EventLoc {
                                seq: s.id,
                                lane: l.id,
                                take: t.id,
                                tick: e.tick,
                            },
                            e,
                        )
                    })
                })
            })
        })
    }
}

impl Document {
    /// This document with project ID `id`, unchanged when it already has
    /// one (plan 6a: the ID is stamped once and never replaced).
    pub fn with_project_id(mut self, id: &str) -> Document {
        if self.settings.project_id.is_none() {
            self.settings.project_id = Some(id.to_owned());
        }
        self
    }

    /// The document with project ID `id` in place of any it has: an opened
    /// Co-Producer copy is a song of its own (plan 8b Task 3 review I1).
    pub fn with_new_project_id(mut self, id: &str) -> Document {
        self.settings.project_id = Some(id.to_owned());
        self
    }
}

/// Crate-internal mutation, used only by commands.
impl Document {
    pub(crate) fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }
    pub(crate) fn instruments_mut(&mut self) -> &mut ArcMap<DestId, Destination> {
        &mut self.instruments
    }
    pub(crate) fn outputs_mut(&mut self) -> &mut ArcMap<OutputPathId, OutputPath> {
        &mut self.outputs
    }
    pub(crate) fn media_mut(&mut self) -> &mut ArcMap<MediaId, MediaItem> {
        &mut self.media
    }
    pub(crate) fn counters_mut(&mut self) -> &mut Counters {
        &mut self.counters
    }
    pub(crate) fn mixer_mut(&mut self) -> &mut Mixer {
        &mut self.mixer
    }

    /// Mutable slot of plugin instance `id`.
    pub(crate) fn slot_mut(&mut self, id: PluginInstanceId) -> Result<&mut PluginSlot> {
        let unknown = ModelError::UnknownId(AnyId::Plugin(id));
        match self.find_slot(id).ok_or(unknown.clone())? {
            SlotOwner::Instrument(d) => match self.instruments.get_mut(&d).map(|x| &mut x.kind) {
                Some(DestKind::PluginInstrument { slot }) => Ok(slot),
                _ => Err(unknown),
            },
            SlotOwner::Insert(s, i) => self.mixer.strip_mut(s)?.inserts.get_mut(i).ok_or(unknown),
            SlotOwner::Eq(s) => self.mixer.strip_mut(s)?.eq.as_mut().ok_or(unknown),
        }
    }

    pub(crate) fn states_mut(&mut self) -> &mut OrdMap<StateBlobId, Arc<[u8]>> {
        &mut self.states
    }

    /// Mutable sequence. Callers must not add or remove take events through
    /// it; use the event functions below so the index stays correct.
    pub(crate) fn seq_mut(&mut self, id: SeqId) -> Result<&mut Sequence> {
        self.sequences
            .get_mut(&id)
            .ok_or(ModelError::UnknownId(AnyId::Seq(id)))
    }

    /// Mutable lane, with the same caveat as [`Document::seq_mut`].
    pub(crate) fn lane_mut(&mut self, seq: SeqId, lane: LaneId) -> Result<&mut Lane> {
        self.seq_mut(seq)?
            .lanes
            .iter_mut()
            .find(|l| l.id == lane)
            .ok_or(ModelError::UnknownId(AnyId::Lane(lane)))
    }

    /// Inserts an event into a take (the active take when `take` is None).
    /// Refuses an event owned by a pattern, whichever comes first. A
    /// pattern keeps its rows' IDs, which may come from another song or an
    /// undone step, so the counter moves past them.
    pub(crate) fn insert_event(
        &mut self,
        seq: SeqId,
        lane: LaneId,
        take: Option<TakeId>,
        ev: Event,
    ) -> Result<EventLoc> {
        if self.index.contains_key(&ev.id) {
            return Err(ModelError::invalid(format!(
                "event {} already exists",
                ev.id
            )));
        }
        check_home(self, &ev)?;
        let last_row = ev.pattern().and_then(|p| p.rows.iter().map(|r| r.id).max());
        let step_row = match last_row {
            Some(id) => {
                let next = id.0.checked_add(1);
                next.ok_or_else(|| ModelError::range("step_row.id", id))?
            }
            None => 0,
        };
        let l = self.lane_mut(seq, lane)?;
        let take_id = take.unwrap_or(l.active_take);
        let t = l
            .takes
            .iter_mut()
            .find(|t| t.id == take_id)
            .ok_or(ModelError::UnknownId(AnyId::Take(take_id)))?;
        if ev.pattern().is_some() && t.events.values().any(|e| e.region == Some(ev.id)) {
            return Err(ModelError::invalid(NOT_A_HOME));
        }
        let loc = EventLoc {
            seq,
            lane,
            take: take_id,
            tick: ev.tick,
        };
        let id = ev.id;
        let region = matches!(ev.body, EventBody::MidiRegion { .. });
        t.events.insert(ev.key(), ev);
        self.index.insert(id, loc);
        if region {
            self.regions.insert((seq, lane, take_id, id));
        }
        self.counters.step_row = self.counters.step_row.max(step_row);
        Ok(loc)
    }

    /// Removes an event wherever it is.
    pub(crate) fn remove_event(&mut self, id: EventId) -> Result<(Event, EventLoc)> {
        let loc = self.locate(id)?;
        let l = self.lane_mut(loc.seq, loc.lane)?;
        let ev = l
            .takes
            .iter_mut()
            .find(|t| t.id == loc.take)
            .and_then(|t| t.events.remove(&(loc.tick, id)))
            .ok_or(ModelError::UnknownId(AnyId::Event(id)))?;
        self.unindex(id);
        Ok((ev, loc))
    }

    /// Replaces an event (matched by ID) in place; its tick may change. A
    /// note that got shorter loses its per-note points past the new end.
    pub(crate) fn replace_event(&mut self, mut ev: Event) -> Result<EventLoc> {
        let (old, loc) = self.remove_event(ev.id)?;
        if let (EventBody::Note { duration: was, .. }, EventBody::Note { duration: now, .. }) =
            (&old.body, &ev.body)
            && now < was
        {
            ev.body.trim_per_note();
        }
        self.insert_event(loc.seq, loc.lane, Some(loc.take), ev)
    }

    fn unindex_seq(&mut self, s: &Sequence) {
        for l in &s.lanes {
            self.unindex_lane(l);
        }
    }

    fn unindex_lane(&mut self, l: &Lane) {
        for t in &l.takes {
            for id in t.events.keys().map(|(_, id)| *id) {
                self.unindex(id);
            }
        }
    }

    /// Drops an event from the index and the region index.
    fn unindex(&mut self, id: EventId) {
        if let Some(loc) = self.index.remove(&id) {
            self.regions.remove(&(loc.seq, loc.lane, loc.take, id));
        }
    }

    /// Whether any take of the song holds a pattern. Looks only at the MIDI
    /// regions, not at every note.
    pub fn has_pattern(&self) -> bool {
        let mut regions = self.regions.iter().map(|k| k.3);
        regions.any(|id| self.event(id).is_ok_and(|(e, _)| e.pattern().is_some()))
    }

    /// The MIDI regions on a take, in ID order.
    pub(crate) fn regions_on(
        &self,
        seq: SeqId,
        lane: LaneId,
        take: TakeId,
    ) -> impl Iterator<Item = EventId> + '_ {
        self.regions
            .range((seq, lane, take, EventId(0))..=(seq, lane, take, EventId(u64::MAX)))
            .map(|k| k.3)
    }

    fn index_seq(&mut self, s: &Sequence) {
        for l in &s.lanes {
            for t in &l.takes {
                for e in t.events.values() {
                    self.index.insert(
                        e.id,
                        EventLoc {
                            seq: s.id,
                            lane: l.id,
                            take: t.id,
                            tick: e.tick,
                        },
                    );
                    if matches!(e.body, EventBody::MidiRegion { .. }) {
                        self.regions.insert((s.id, l.id, t.id, e.id));
                    }
                }
            }
        }
    }

    /// Inserts or replaces a whole sequence, re-indexing its events.
    pub(crate) fn put_sequence(&mut self, s: Sequence) {
        if let Some(old) = self.sequences.get(&s.id).cloned() {
            self.unindex_seq(&old);
        }
        self.index_seq(&s);
        self.sequences.insert(s.id, s);
    }

    /// Removes a sequence and its events from the index.
    pub(crate) fn remove_sequence(&mut self, id: SeqId) -> Result<Sequence> {
        let s = self
            .sequences
            .remove(&id)
            .ok_or(ModelError::UnknownId(AnyId::Seq(id)))?;
        self.unindex_seq(&s);
        Ok(s)
    }

    /// Removes a lane and its events from the index.
    pub(crate) fn remove_lane(&mut self, seq: SeqId, lane: LaneId) -> Result<Lane> {
        let s = self.seq_mut(seq)?;
        let i = s
            .lane_index(lane)
            .ok_or(ModelError::UnknownId(AnyId::Lane(lane)))?;
        let l = s.lanes.remove(i);
        self.unindex_lane(&l);
        Ok(l)
    }

    /// Removes a take and unindexes its events (plan 5c-2 takes Ruling 4).
    /// The track's only take is refused. When the removed take was the
    /// active one, the take before it becomes active, or the next one when
    /// it was first.
    pub(crate) fn remove_take(&mut self, seq: SeqId, lane: LaneId, take: TakeId) -> Result<Take> {
        let l = self.lane_mut(seq, lane)?;
        let i = l
            .take_index(take)
            .ok_or(ModelError::UnknownId(AnyId::Take(take)))?;
        if l.takes.len() < 2 {
            return Err(ModelError::invalid("a track keeps at least one take"));
        }
        let t = l.takes.remove(i);
        if l.active_take == take {
            let next = l.takes.get(i.saturating_sub(1)).map(|t| t.id);
            l.active_take = next.ok_or(ModelError::UnknownId(AnyId::Take(take)))?;
        }
        for id in t.events.keys().map(|(_, id)| *id) {
            self.unindex(id);
        }
        Ok(t)
    }

    /// Rebuilds the event index; fails on duplicate event IDs.
    pub(crate) fn rebuild_index(&mut self) -> std::result::Result<(), String> {
        let mut index = ArcMap::new();
        let mut regions = OrdSet::new();
        for (loc, e) in self.all_events() {
            if index.insert(e.id, loc).is_some() {
                return Err(format!("duplicate event id {}", e.id));
            }
            if matches!(e.body, EventBody::MidiRegion { .. }) {
                regions.insert((loc.seq, loc.lane, loc.take, e.id));
            }
        }
        self.index = index;
        self.regions = regions;
        Ok(())
    }
}
