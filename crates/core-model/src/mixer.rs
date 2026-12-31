//! The mixer model (spec §4): strips, plugin slots, sends and outputs.
//! Routing rules live in [`crate::mixer_rules`]; edits in
//! `crate::command::mixer`.

use crate::arc_map::ArcMap;
use crate::automation::AutomationMode;
use crate::document::{DestKind, Destination, OutputPath};
use crate::error::{ModelError, Result};
use crate::groups::{Group, Vca};
use crate::ids::{
    AnyId, Counters, DestId, GroupId, OutputPathId, PluginInstanceId, StateBlobId, StripId, VcaId,
};
use crate::looper::{LoopRow, LoopSet};
use im::{OrdMap, Vector};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Endpoint reference that selects Apple's built-in synth (engine spec §5).
pub const BUILTIN_SYNTH_REF: &str = "builtin:synth";
/// Fader and send levels at or below this are silence (−∞ dB).
pub const GAIN_FLOOR_DB: f64 = -144.0;
/// Highest fader and send level.
pub const GAIN_MAX_DB: f64 = 12.0;
/// Name of the master strip.
pub const MASTER_NAME: &str = "Master";
/// Name of the built-in synth's strip.
pub const BUILTIN_SYNTH_STRIP: &str = "Built-in Synth";

/// A plugin parameter ID (CLAP `clap_id`, AU parameter address, VST3
/// `ParamID`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ParamId(pub u64);

/// Plugin formats VizDAW hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginFormat {
    /// Audio Unit (v2 or v3).
    Au,
    /// CLAP.
    Clap,
    /// VST3 (song format 12 and later).
    Vst3,
    /// One of VizDAW's own built-in effects (song format 17 and later).
    Builtin,
}

/// `text` as a VST3 class ID: exactly 32 hexadecimal digits, given back in
/// upper case (the spelling a slot and the catalogue keep); `None` for any
/// other text.
pub fn vst3_class_id(text: &str) -> Option<String> {
    (text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| text.to_ascii_uppercase())
}

/// Which plugin a slot holds. Loading matches on `format` + `id` only; a
/// version change is reported, not refused.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginRef {
    /// Format.
    pub format: PluginFormat,
    /// AU: `type/subtype/manufacturer` four-char codes; CLAP: plugin id;
    /// VST3: the class ID as 32 upper-case hexadecimal digits; built-in:
    /// the unit ID (not validated here).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Vendor.
    pub vendor: String,
    /// Version as the plugin reports it.
    pub version: String,
}

impl PluginRef {
    /// The reference a version-1 `plugin_ref` string becomes: format `Au`
    /// for an `au:` prefix, else `Clap`; `id` and `name` are the whole
    /// string; vendor and version are empty (Plan Ruling 7).
    pub fn from_legacy(s: &str) -> PluginRef {
        PluginRef {
            format: if s.starts_with("au:") {
                PluginFormat::Au
            } else {
                PluginFormat::Clap
            },
            id: s.to_string(),
            name: s.to_string(),
            vendor: String::new(),
            version: String::new(),
        }
    }
}

/// A plugin instance: an insert, or a plugin instrument's own slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginSlot {
    /// Stable instance ID.
    pub id: PluginInstanceId,
    /// The plugin.
    pub plugin: PluginRef,
    /// Bypassed; a bypassed insert keeps its latency.
    pub bypass: bool,
    /// Strip whose post-fader output feeds this insert's sidechain input.
    pub sidechain: Option<StripId>,
    /// The last captured state blob.
    pub state: Option<StateBlobId>,
    /// Values changed through VizDAW since the last capture (the overlay).
    #[serde(with = "param_list")]
    pub params: OrdMap<ParamId, f64>,
    /// Co-Producer made it and the composer has not taken it over (plan
    /// 8b Ruling 1); absent in files when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub co_producer: bool,
    /// A looper's loops (song format 18 and later); absent for any other
    /// plug-in, and for a looper nothing was set on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looper: Option<Arc<LoopSet>>,
}

impl PluginSlot {
    /// An active slot with no sidechain, state, overlay or loops.
    pub fn new(id: PluginInstanceId, plugin: PluginRef) -> PluginSlot {
        PluginSlot {
            id,
            plugin,
            bypass: false,
            sidechain: None,
            state: None,
            params: OrdMap::new(),
            co_producer: false,
            looper: None,
        }
    }
}

/// The overlay serializes as `[[param, value], …]` ordered by param, so
/// JSON object keys never have to be numbers.
mod param_list {
    use super::ParamId;
    use im::OrdMap;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(m: &OrdMap<ParamId, f64>, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(m.iter().map(|(k, v)| (*k, *v)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<OrdMap<ParamId, f64>, D::Error> {
        let v: Vec<(ParamId, f64)> = Vec::deserialize(d)?;
        Ok(v.into_iter().collect())
    }
}

/// What feeds a strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StripKind {
    /// The main output of a plugin instrument destination.
    Instrument(DestId),
    /// Extra output `n` (≥ 1) of a multi-output plugin instrument.
    InstrumentOutput(DestId, u16),
    /// The built-in synth: an instrument strip whose instrument is built in
    /// (one per document, Plan Ruling 1).
    BuiltinSynth,
    /// An audio output path (silent source until sub-project 5).
    AudioPath(OutputPathId),
    /// An aux bus.
    Bus,
    /// The master.
    Master,
}

impl StripKind {
    /// True for strips fed by an instrument's main output.
    pub fn is_instrument(self) -> bool {
        matches!(self, StripKind::Instrument(_) | StripKind::BuiltinSynth)
    }
}

/// Where a strip's main output goes. Master itself always plays on device
/// channels 1–2 and keeps `Output::Master`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    /// The master strip.
    Master,
    /// An aux bus.
    Bus(StripId),
}

/// An aux send (the spec's `Send`, Plan Ruling 3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuxSend {
    /// The bus it feeds.
    pub target: StripId,
    /// Level in dB (`GAIN_FLOOR_DB` … `GAIN_MAX_DB`).
    pub level_db: f64,
    /// Tapped before the fader (after the inserts) instead of after it.
    pub pre_fader: bool,
    /// Off sends keep their settings but carry nothing.
    pub enabled: bool,
    /// Co-Producer made it and the composer has not taken it over (plan
    /// 8b Ruling 1); absent in files when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub co_producer: bool,
}

impl AuxSend {
    /// A post-fader send at 0 dB, enabled.
    pub fn new(target: StripId) -> AuxSend {
        AuxSend {
            target,
            level_db: 0.0,
            pre_fader: false,
            enabled: true,
            co_producer: false,
        }
    }
}

/// A strip's own colour (controller ruling C-1, plan 7b Ruling 12): one
/// of eight swatches the theme draws. A strip without one shows its kind's
/// colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Swatch {
    /// Red.
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Teal.
    Teal,
    /// Blue.
    Blue,
    /// Purple.
    Purple,
    /// Pink.
    Pink,
}

/// A mixer channel strip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Strip {
    /// Strip ID.
    pub id: StripId,
    /// Display name.
    pub name: String,
    /// What feeds it.
    pub kind: StripKind,
    /// The user's colour for it, if any (plan 7b Ruling 12); not written
    /// when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<Swatch>,
    /// The EQ slot (plan 7b Ruling 7): a saved part of the strip that
    /// processes before the inserts and is not one of them; not written
    /// when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq: Option<PluginSlot>,
    /// Insert chain, processed in order after the EQ.
    pub inserts: Vector<PluginSlot>,
    /// Fader in dB (`GAIN_FLOOR_DB` = −∞ … `GAIN_MAX_DB`).
    pub gain_db: f64,
    /// Pan −1 … +1 (constant power; ignored on master).
    pub pan: f64,
    /// Explicit mute (also silences its sidechain feed).
    pub mute: bool,
    /// Solo.
    pub solo: bool,
    /// Aux sends.
    pub sends: Vector<AuxSend>,
    /// Main output.
    pub output: Output,
    /// Its automation mode (sub-project 5 spec §4.6); not written when
    /// Read, so all-Read projects save as before (plan 5e-1 Ruling 2).
    #[serde(default, skip_serializing_if = "AutomationMode::is_read")]
    pub automation: AutomationMode,
    /// Co-Producer made it and the composer has not taken it over (plan
    /// 8b Ruling 1); absent in files when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub co_producer: bool,
}

impl Strip {
    /// A strip at 0 dB, centred, unmuted, with no inserts or sends, to
    /// master.
    pub fn new(id: StripId, name: impl Into<String>, kind: StripKind) -> Strip {
        Strip {
            id,
            name: name.into(),
            kind,
            colour: None,
            eq: None,
            inserts: Vector::new(),
            gain_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            sends: Vector::new(),
            output: Output::Master,
            automation: AutomationMode::Read,
            co_producer: false,
        }
    }

    /// Its processing chain: the EQ (when loaded), then the inserts.
    pub fn chain(&self) -> impl Iterator<Item = &PluginSlot> + '_ {
        self.eq.iter().chain(self.inserts.iter())
    }

    /// [`chain`](Self::chain), mutably.
    pub(crate) fn chain_mut(&mut self) -> impl Iterator<Item = &mut PluginSlot> + '_ {
        self.eq.iter_mut().chain(self.inserts.iter_mut())
    }
}

/// The mixer: strips by ID, display order, the master, the fader groups
/// and the VCAs. Change it with commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(into = "MixerRepr", try_from = "MixerRepr")]
pub struct Mixer {
    strips: ArcMap<StripId, Strip>,
    order: Vector<StripId>,
    master: StripId,
    groups: OrdMap<GroupId, Group>,
    vcas: OrdMap<VcaId, Vca>,
}

/// The serialized shape of a [`Mixer`]: strips, groups and VCAs ordered
/// by ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixerRepr {
    /// The master strip's ID.
    pub master: StripId,
    /// Display order of every strip except master.
    pub order: Vec<StripId>,
    /// Every strip, master included.
    pub strips: Vec<Strip>,
    /// Fader groups (plan groups-vcas Ruling 1); not written when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    /// VCAs (plan groups-vcas Ruling 1); not written when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vcas: Vec<Vca>,
}

impl From<Mixer> for MixerRepr {
    fn from(m: Mixer) -> MixerRepr {
        MixerRepr {
            master: m.master,
            order: m.order.iter().copied().collect(),
            strips: m.strips.values().cloned().collect(),
            groups: m.groups.values().cloned().collect(),
            vcas: m.vcas.values().cloned().collect(),
        }
    }
}

impl TryFrom<MixerRepr> for Mixer {
    type Error = String;
    fn try_from(r: MixerRepr) -> std::result::Result<Mixer, String> {
        let mut strips = ArcMap::new();
        for s in r.strips {
            let id = s.id;
            if strips.insert(id, s).is_some() {
                return Err(format!("duplicate strip id {id}"));
            }
        }
        let mut groups = OrdMap::new();
        for g in r.groups {
            let id = g.id;
            if groups.insert(id, g).is_some() {
                return Err(format!("duplicate group id {id}"));
            }
        }
        let mut vcas = OrdMap::new();
        for v in r.vcas {
            let id = v.id;
            if vcas.insert(id, v).is_some() {
                return Err(format!("duplicate VCA id {id}"));
            }
        }
        Ok(Mixer {
            strips,
            order: r.order.into_iter().collect(),
            master: r.master,
            groups,
            vcas,
        })
    }
}

impl Mixer {
    /// A mixer holding only the master strip `master`.
    pub fn new(master: StripId) -> Mixer {
        Mixer {
            strips: ArcMap::unit(master, Strip::new(master, MASTER_NAME, StripKind::Master)),
            order: Vector::new(),
            master,
            groups: OrdMap::new(),
            vcas: OrdMap::new(),
        }
    }

    /// Strips by ID.
    pub fn strips(&self) -> &ArcMap<StripId, Strip> {
        &self.strips
    }

    /// Display order (every strip except master).
    pub fn order(&self) -> &Vector<StripId> {
        &self.order
    }

    /// The master strip's ID.
    pub fn master(&self) -> StripId {
        self.master
    }

    /// A strip by ID.
    pub fn strip(&self, id: StripId) -> Result<&Strip> {
        self.strips
            .get(&id)
            .ok_or(ModelError::UnknownId(AnyId::Strip(id)))
    }

    /// The first strip of `kind`, by ID.
    pub fn find_kind(&self, kind: StripKind) -> Option<StripId> {
        self.strips.values().find(|s| s.kind == kind).map(|s| s.id)
    }

    pub(crate) fn strip_mut(&mut self, id: StripId) -> Result<&mut Strip> {
        self.strips
            .get_mut(&id)
            .ok_or(ModelError::UnknownId(AnyId::Strip(id)))
    }

    /// Fader groups by ID.
    pub fn groups(&self) -> &OrdMap<GroupId, Group> {
        &self.groups
    }

    /// A group by ID.
    pub fn group(&self, id: GroupId) -> Result<&Group> {
        self.groups
            .get(&id)
            .ok_or(ModelError::UnknownId(AnyId::Group(id)))
    }

    pub(crate) fn group_mut(&mut self, id: GroupId) -> Result<&mut Group> {
        self.groups
            .get_mut(&id)
            .ok_or(ModelError::UnknownId(AnyId::Group(id)))
    }

    /// Adds or replaces a group.
    pub(crate) fn insert_group(&mut self, g: Group) {
        self.groups.insert(g.id, g);
    }

    /// Removes a group; its members are left as they are.
    pub(crate) fn remove_group(&mut self, id: GroupId) -> Option<Group> {
        self.groups.remove(&id)
    }

    /// VCAs by ID.
    pub fn vcas(&self) -> &OrdMap<VcaId, Vca> {
        &self.vcas
    }

    /// A VCA by ID.
    pub fn vca(&self, id: VcaId) -> Result<&Vca> {
        self.vcas
            .get(&id)
            .ok_or(ModelError::UnknownId(AnyId::Vca(id)))
    }

    pub(crate) fn vca_mut(&mut self, id: VcaId) -> Result<&mut Vca> {
        self.vcas
            .get_mut(&id)
            .ok_or(ModelError::UnknownId(AnyId::Vca(id)))
    }

    /// Adds or replaces a VCA.
    pub(crate) fn insert_vca(&mut self, v: Vca) {
        self.vcas.insert(v.id, v);
    }

    /// Removes a VCA; its members are left as they are.
    pub(crate) fn remove_vca(&mut self, id: VcaId) -> Option<Vca> {
        self.vcas.remove(&id)
    }

    /// Keeps the first `n` VCAs by ID and drops the rest (a loaded file
    /// past [`crate::groups::MAX_VCAS`]); returns how many it dropped.
    pub(crate) fn keep_first_vcas(&mut self, n: usize) -> usize {
        let extra: Vec<VcaId> = self.vcas.keys().skip(n).copied().collect();
        for id in &extra {
            self.vcas.remove(id);
        }
        extra.len()
    }

    /// Every insert as `(strip, position, slot)`, by strip ID then position.
    pub fn inserts(&self) -> impl Iterator<Item = (StripId, usize, &PluginSlot)> + '_ {
        self.strips
            .values()
            .flat_map(|s| s.inserts.iter().enumerate().map(move |(i, p)| (s.id, i, p)))
    }

    /// Every plugin slot of every strip's chain (its EQ, then its
    /// inserts) as `(strip, slot)`, by strip ID.
    pub fn slots(&self) -> impl Iterator<Item = (StripId, &PluginSlot)> + '_ {
        self.strips
            .values()
            .flat_map(|s| s.chain().map(move |p| (s.id, p)))
    }

    /// Adds `strip` at display position `index` (default: the end).
    pub(crate) fn add(&mut self, strip: Strip, index: Option<usize>) {
        let id = strip.id;
        self.strips.insert(id, strip);
        let i = index.unwrap_or(self.order.len()).min(self.order.len());
        self.order.insert(i, id);
    }

    /// Moves a strip to display position `index` (clamped).
    pub(crate) fn move_to(&mut self, id: StripId, index: usize) {
        self.order.retain(|x| *x != id);
        let i = index.min(self.order.len());
        self.order.insert(i, id);
    }

    /// Removes a strip (never master): outputs to it go to master, sends to
    /// it are dropped, sidechains from it are cleared, loops to it go back to
    /// their looper's channel and it leaves its group and its VCAs (an
    /// emptied group or VCA stays, spec §2a). Returns those loops, each as
    /// its strip and 0 for Loop 1; none if there is no such strip.
    pub(crate) fn remove(&mut self, id: StripId) -> Option<Vec<(StripId, u8)>> {
        if id == self.master {
            return None;
        }
        self.strips.remove(&id)?;
        let mut loops = Vec::new();
        self.order.retain(|x| *x != id);
        let ids: Vec<StripId> = self.strips.keys().copied().collect();
        for k in ids {
            if let Some(st) = self.strips.get_mut(&k) {
                if st.output == Output::Bus(id) {
                    st.output = Output::Master;
                }
                st.sends.retain(|x| x.target != id);
                for slot in st.chain_mut() {
                    if slot.sidechain == Some(id) {
                        slot.sidechain = None;
                    }
                    let to = |l: &LoopRow| l.output == Some(Output::Bus(id));
                    if let Some(set) = slot.looper.as_mut().filter(|s| s.loops.iter().any(to)) {
                        let rows = Arc::make_mut(set).loops.iter_mut();
                        for (i, l) in (0u8..).zip(rows).filter(|(_, l)| to(l)) {
                            l.output = None;
                            loops.push((k, i));
                        }
                    }
                }
            }
        }
        let held: Vec<GroupId> = self
            .groups
            .values()
            .filter(|g| g.members.contains(&id))
            .map(|g| g.id)
            .collect();
        for g in held {
            if let Some(g) = self.groups.get_mut(&g) {
                g.members.retain(|x| *x != id);
            }
        }
        let held: Vec<VcaId> = self
            .vcas
            .values()
            .filter(|v| v.members.contains(&id))
            .map(|v| v.id)
            .collect();
        for v in held {
            if let Some(v) = self.vcas.get_mut(&v) {
                v.members.retain(|x| *x != id);
            }
        }
        Some(loops)
    }
}

/// Linear gain of a level in dB; at or below [`GAIN_FLOOR_DB`] it is 0.
pub fn db_to_gain(db: f64) -> f64 {
    if db <= GAIN_FLOOR_DB {
        0.0
    } else {
        10f64.powf(db / 20.0)
    }
}

/// Constant-power pan gains `(left, right)`: `θ = (pan + 1)·π/4`, gains
/// `cos θ`, `sin θ` (−3 dB each at centre). `pan` is clamped to ±1.
pub fn pan_gains(pan: f64) -> (f64, f64) {
    let t = (pan.clamp(-1.0, 1.0) + 1.0) * std::f64::consts::FRAC_PI_4;
    (t.cos(), t.sin())
}

/// The mixer a document without one gets (Plan Ruling 6): master; then,
/// in destination order, an `Instrument` strip per plugin instrument and
/// the built-in synth strip at the first `builtin:synth` destination; then
/// an `AudioPath` strip per output path. Everything routes to master.
pub fn derive_mixer<'a>(
    instruments: impl IntoIterator<Item = &'a Destination>,
    outputs: impl IntoIterator<Item = &'a OutputPath>,
    counters: &mut Counters,
) -> Mixer {
    let mut m = Mixer::new(counters.alloc_strip());
    let mut builtin = false;
    for d in instruments {
        match &d.kind {
            DestKind::PluginInstrument { .. } => m.add(
                Strip::new(
                    counters.alloc_strip(),
                    d.name.clone(),
                    StripKind::Instrument(d.id),
                ),
                None,
            ),
            DestKind::MidiEndpoint { endpoint_ref, .. }
                if endpoint_ref == BUILTIN_SYNTH_REF && !builtin =>
            {
                builtin = true;
                m.add(
                    Strip::new(
                        counters.alloc_strip(),
                        BUILTIN_SYNTH_STRIP,
                        StripKind::BuiltinSynth,
                    ),
                    None,
                );
            }
            DestKind::MidiEndpoint { .. } => {}
        }
    }
    for o in outputs {
        m.add(
            Strip::new(
                counters.alloc_strip(),
                o.name.clone(),
                StripKind::AudioPath(o.id),
            ),
            None,
        );
    }
    m
}
