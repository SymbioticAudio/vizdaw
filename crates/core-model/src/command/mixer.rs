//! Mixer edits (spec §4). Every command re-checks routing; on error the
//! document is unchanged (commands work on a copy).

use super::Report;
use crate::automation::AutomationMode;
use crate::document::{DestKind, Document, SlotOwner};
use crate::error::{ModelError, Result};
use crate::ids::{AnyId, DestId, PluginInstanceId, StripId};
use crate::looper::LoopSet;
use crate::mixer::{AuxSend, Output, ParamId, PluginRef, PluginSlot, Strip, StripKind, Swatch};
use crate::mixer_rules::{check_routing, check_strip_values, loop_outputs};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Mixer edits.
#[derive(Debug, Clone, PartialEq)]
pub enum MixerCmd {
    /// Add an aux bus at display position `index` (default: the end).
    AddBus {
        /// Name.
        name: String,
        /// Display position.
        index: Option<usize>,
    },
    /// Remove a bus: outputs to it go to master, sends to it are dropped,
    /// sidechains from it are cleared, loops to it go back to their channel.
    RemoveBus {
        /// The bus.
        strip: StripId,
    },
    /// Rename a strip.
    RenameStrip {
        /// Target.
        strip: StripId,
        /// New name.
        name: String,
    },
    /// Move a strip (not master) in the display order.
    MoveStrip {
        /// Target.
        strip: StripId,
        /// New position (clamped).
        index: usize,
    },
    /// Set the fader.
    SetGain {
        /// Target.
        strip: StripId,
        /// dB, −144 (−∞) … +12.
        gain_db: f64,
    },
    /// Set the pan.
    SetPan {
        /// Target.
        strip: StripId,
        /// −1 … +1.
        pan: f64,
    },
    /// Mute or unmute.
    SetMute {
        /// Target.
        strip: StripId,
        /// Muted.
        mute: bool,
    },
    /// Solo or unsolo.
    SetSolo {
        /// Target.
        strip: StripId,
        /// Soloed.
        solo: bool,
    },
    /// Route a strip's main output.
    SetOutput {
        /// Target.
        strip: StripId,
        /// Master or a bus.
        output: Output,
    },
    /// Append a send.
    AddSend {
        /// Source strip.
        strip: StripId,
        /// The send.
        send: AuxSend,
    },
    /// Replace send `index`.
    EditSend {
        /// Source strip.
        strip: StripId,
        /// Send position.
        index: usize,
        /// The new send.
        send: AuxSend,
    },
    /// Remove send `index`.
    RemoveSend {
        /// Source strip.
        strip: StripId,
        /// Send position.
        index: usize,
    },
    /// Insert a plugin at `index` (default: the end) with a new instance ID.
    AddInsert {
        /// Strip.
        strip: StripId,
        /// Position.
        index: Option<usize>,
        /// The plugin.
        plugin: PluginRef,
    },
    /// Remove an insert.
    RemoveInsert {
        /// The instance.
        slot: PluginInstanceId,
    },
    /// Move an insert to `strip` at `index` (clamped); it keeps its ID. A
    /// loop that cannot go on to its output from there goes back to its
    /// channel.
    MoveInsert {
        /// The instance.
        slot: PluginInstanceId,
        /// Destination strip.
        strip: StripId,
        /// Destination position.
        index: usize,
    },
    /// Move an insert into its strip's EQ slot (refused when that is
    /// filled); it keeps its ID and all it has.
    InsertToEq {
        /// The instance.
        slot: PluginInstanceId,
    },
    /// Move a strip's EQ to its inserts at `index` (clamped); it keeps its
    /// ID and all it has (refused when the EQ slot is empty).
    EqToInsert {
        /// The strip.
        strip: StripId,
        /// Destination position.
        index: usize,
    },
    /// Bypass or activate a plugin.
    SetBypass {
        /// The instance.
        slot: PluginInstanceId,
        /// Bypassed.
        bypass: bool,
    },
    /// Route a strip's post-fader output to an insert's sidechain input.
    SetSidechain {
        /// The insert.
        slot: PluginInstanceId,
        /// Source strip, or none.
        source: Option<StripId>,
    },
    /// One parameter gesture: values go into the slot's overlay.
    SetPluginParams {
        /// The instance.
        slot: PluginInstanceId,
        /// `(parameter, value)` in gesture order (later wins).
        params: Vec<(ParamId, f64)>,
    },
    /// Add a strip for extra output `index` (≥ 1) of a plugin instrument.
    AddInstrumentOutput {
        /// The plugin instrument destination.
        dest: DestId,
        /// Output index (0 is the main output's `Instrument` strip).
        index: u16,
        /// Strip name.
        name: String,
    },
    /// Set the automation mode of `strips` (spec §4.6), one undo step.
    SetAutomationMode {
        /// The strips (at least one).
        strips: Vec<StripId>,
        /// The mode.
        mode: AutomationMode,
    },
    /// Load a plugin into a strip's EQ slot with a new instance ID,
    /// replacing any EQ there, or empty the slot (plan 7b Ruling 7).
    SetEq {
        /// The strip (any kind, master included).
        strip: StripId,
        /// The plugin, or none to empty the slot (refused when empty).
        plugin: Option<PluginRef>,
    },
    /// Set a plug-in instance's saved settings, with undo (plan 6e Ruling 10): the blob
    /// `state::blob_id(bytes)` is stored, the slot points at it, and its parameter overlay is
    /// cleared. Refused for an unknown slot or empty bytes; placeholder slots are allowed.
    /// Also refused over `state::MAX_STATE_BYTES`, or when another blob already has that
    /// ID with other bytes (a hash collision; nothing is overwritten).
    SetPluginState {
        /// The instance (an insert, an EQ or an instrument's own slot).
        slot: PluginInstanceId,
        /// The plug-in's saved settings (not empty).
        bytes: Arc<[u8]>,
    },
    /// Set or clear a strip's own colour (plan 7b Ruling 12).
    SetColour {
        /// The strip.
        strip: StripId,
        /// The swatch, or none for the kind's colour.
        colour: Option<Swatch>,
    },
    /// Make Mine (plan 8b Ruling 1): the strip, its sends and its plug-in
    /// slots become the composer's; its name loses its " (Co-Producer)".
    MakeMine {
        /// The strip.
        strip: StripId,
    },
}

impl MixerCmd {
    /// Stable command name (undo label).
    pub fn name(&self) -> &'static str {
        match self {
            MixerCmd::AddBus { .. } => "Add Bus",
            MixerCmd::RemoveBus { .. } => "Remove Bus",
            MixerCmd::RenameStrip { .. } => "Rename Strip",
            MixerCmd::MoveStrip { .. } => "Move Strip",
            MixerCmd::SetGain { .. } => "Set Fader",
            MixerCmd::SetPan { .. } => "Set Pan",
            MixerCmd::SetMute { .. } => "Mute",
            MixerCmd::SetSolo { .. } => "Solo",
            MixerCmd::SetOutput { .. } => "Set Output",
            MixerCmd::AddSend { .. } => "Add Send",
            MixerCmd::EditSend { .. } => "Edit Send",
            MixerCmd::RemoveSend { .. } => "Remove Send",
            MixerCmd::AddInsert { .. } => "Add Plugin",
            MixerCmd::RemoveInsert { .. } => "Remove Plugin",
            MixerCmd::MoveInsert { .. }
            | MixerCmd::InsertToEq { .. }
            | MixerCmd::EqToInsert { .. } => "Move Plugin",
            MixerCmd::SetBypass { .. } => "Bypass Plugin",
            MixerCmd::SetSidechain { .. } => "Set Sidechain",
            MixerCmd::SetPluginParams { .. } => "Change Plugin Parameter",
            MixerCmd::AddInstrumentOutput { .. } => "Add Instrument Output",
            MixerCmd::SetAutomationMode { .. } => "Set Automation Mode",
            MixerCmd::SetEq {
                plugin: Some(_), ..
            } => "Load EQ",
            MixerCmd::SetEq { plugin: None, .. } => "Remove EQ",
            MixerCmd::SetPluginState { .. } => "Set Plugin Settings",
            MixerCmd::SetColour { .. } => "Set Strip Colour",
            MixerCmd::MakeMine { .. } => "Make Mine",
        }
    }
}

fn insert_owner(d: &Document, slot: PluginInstanceId) -> Result<(StripId, usize)> {
    match d.find_slot(slot) {
        Some(SlotOwner::Insert(s, i)) => Ok((s, i)),
        Some(SlotOwner::Instrument(_)) => Err(ModelError::invalid(
            "an instrument's own slot is not an insert",
        )),
        Some(SlotOwner::Eq(_)) => Err(ModelError::invalid("the EQ slot is not an insert")),
        None => Err(ModelError::UnknownId(AnyId::Plugin(slot))),
    }
}

/// The strip whose chain (an insert or the EQ) holds `slot`, for the
/// commands that work on either (plan 7b Ruling 7).
fn chain_owner(d: &Document, slot: PluginInstanceId) -> Result<StripId> {
    match d.find_slot(slot) {
        Some(SlotOwner::Insert(s, _) | SlotOwner::Eq(s)) => Ok(s),
        Some(SlotOwner::Instrument(_)) => Err(ModelError::invalid(
            "an instrument's own slot is not in a strip's chain",
        )),
        None => Err(ModelError::UnknownId(AnyId::Plugin(slot))),
    }
}

/// Looper `slot` has moved to `strip`: a loop that cannot go to its output
/// from there goes back to its channel, with a line in `r`.
fn settle_loop_outputs(
    d: &mut Document,
    slot: PluginInstanceId,
    strip: StripId,
    r: &mut Report,
) -> Result<()> {
    let Some(set) = d.plugin_slot(slot).and_then(|p| p.looper.clone()) else {
        return Ok(());
    };
    let outputs = set.loops.each_ref().map(|l| l.output);
    if outputs == [None; 2] {
        return Ok(());
    }
    let mut set = LoopSet::clone(&set);
    let m = d.mixer();
    if strip == m.master() {
        set.loops.iter_mut().for_each(|l| l.output = None);
        r.warnings
            .push("On Master, a loop has no other output.".into());
    } else {
        // Its own loops leave `strip`, so they do not change what feeds it.
        let allowed = loop_outputs(m, strip);
        for (i, l) in set.loops.iter_mut().enumerate() {
            let Some(Output::Bus(bus)) = l.output else {
                continue;
            };
            if allowed.contains(&(Output::Bus(bus), true)) {
                continue;
            }
            l.output = None;
            let own = &m.strip(strip)?.name;
            r.warnings.push(if bus == strip {
                format!("Loop {} is back on its channel, which is {own} now.", i + 1)
            } else {
                let bus = &m.strip(bus)?.name;
                format!("Loop {} is back on its channel: {bus} feeds {own}.", i + 1)
            });
        }
    }
    d.slot_mut(slot)?.looper = Some(Arc::new(set));
    Ok(())
}

pub(crate) fn apply(d: &mut Document, cmd: &MixerCmd, r: &mut Report) -> Result<()> {
    match cmd {
        MixerCmd::AddBus { name, index } => {
            let id = d.counters_mut().alloc_strip();
            d.mixer_mut()
                .add(Strip::new(id, name.clone(), StripKind::Bus), *index);
            r.created.push(AnyId::Strip(id));
        }
        MixerCmd::RemoveBus { strip } => {
            if d.mixer().strip(*strip)?.kind != StripKind::Bus {
                return Err(ModelError::invalid("only buses are removed directly"));
            }
            let name = d.mixer().strip(*strip)?.name.clone();
            for (from, i) in d.mixer_mut().remove(*strip).unwrap_or_default() {
                let line = format!(
                    "Loop {} on {} is back on its channel: {name} was deleted.",
                    i + 1,
                    d.mixer().strip(from)?.name
                );
                // Two loopers on one channel say it once.
                if !r.warnings.contains(&line) {
                    r.warnings.push(line);
                }
            }
            r.removed.push(AnyId::Strip(*strip));
        }
        MixerCmd::RenameStrip { strip, name } => {
            d.mixer_mut().strip_mut(*strip)?.name = name.clone();
        }
        MixerCmd::MoveStrip { strip, index } => {
            d.mixer().strip(*strip)?;
            if *strip == d.mixer().master() {
                return Err(ModelError::invalid("master is not in the display order"));
            }
            d.mixer_mut().move_to(*strip, *index);
        }
        MixerCmd::SetGain { strip, gain_db } => {
            let s = d.mixer_mut().strip_mut(*strip)?;
            s.gain_db = *gain_db;
            check_strip_values(s)?;
        }
        MixerCmd::SetPan { strip, pan } => {
            let s = d.mixer_mut().strip_mut(*strip)?;
            s.pan = *pan;
            check_strip_values(s)?;
        }
        MixerCmd::SetMute { strip, mute } => d.mixer_mut().strip_mut(*strip)?.mute = *mute,
        MixerCmd::SetSolo { strip, solo } => d.mixer_mut().strip_mut(*strip)?.solo = *solo,
        MixerCmd::SetOutput { strip, output } => {
            d.mixer_mut().strip_mut(*strip)?.output = *output;
        }
        MixerCmd::AddSend { strip, send } => {
            let s = d.mixer_mut().strip_mut(*strip)?;
            s.sends.push_back(*send);
            check_strip_values(s)?;
        }
        MixerCmd::EditSend { strip, index, send } => {
            let s = d.mixer_mut().strip_mut(*strip)?;
            let old = s
                .sends
                .get_mut(*index)
                .ok_or(ModelError::range("send", index))?;
            // The edit keeps the send's mark (Ruling 1).
            *old = AuxSend {
                co_producer: old.co_producer,
                ..*send
            };
            check_strip_values(s)?;
        }
        MixerCmd::RemoveSend { strip, index } => {
            let s = d.mixer_mut().strip_mut(*strip)?;
            if *index >= s.sends.len() {
                return Err(ModelError::range("send", index));
            }
            s.sends.remove(*index);
        }
        MixerCmd::AddInsert {
            strip,
            index,
            plugin,
        } => {
            d.mixer().strip(*strip)?;
            let id = d.counters_mut().alloc_plugin();
            let s = d.mixer_mut().strip_mut(*strip)?;
            let i = index.unwrap_or(s.inserts.len()).min(s.inserts.len());
            s.inserts.insert(i, PluginSlot::new(id, plugin.clone()));
            r.created.push(AnyId::Plugin(id));
        }
        MixerCmd::RemoveInsert { slot } => {
            let (s, i) = insert_owner(d, *slot)?;
            d.mixer_mut().strip_mut(s)?.inserts.remove(i);
            r.removed.push(AnyId::Plugin(*slot));
        }
        MixerCmd::MoveInsert { slot, strip, index } => {
            d.mixer().strip(*strip)?;
            let (s, i) = insert_owner(d, *slot)?;
            let p = d.mixer_mut().strip_mut(s)?.inserts.remove(i);
            let t = d.mixer_mut().strip_mut(*strip)?;
            let at = (*index).min(t.inserts.len());
            t.inserts.insert(at, p);
            if s != *strip {
                settle_loop_outputs(d, *slot, *strip, r)?;
            }
        }
        MixerCmd::InsertToEq { slot } => {
            let (strip, i) = insert_owner(d, *slot)?;
            let s = d.mixer_mut().strip_mut(strip)?;
            if s.eq.is_some() {
                return Err(ModelError::invalid("the EQ slot is filled"));
            }
            s.eq = Some(s.inserts.remove(i));
        }
        MixerCmd::EqToInsert { strip, index } => {
            d.mixer().strip(*strip)?;
            let s = d.mixer_mut().strip_mut(*strip)?;
            let eq = s.eq.take();
            let eq = eq.ok_or_else(|| ModelError::invalid("the EQ slot is empty"))?;
            s.inserts.insert((*index).min(s.inserts.len()), eq);
        }
        MixerCmd::SetBypass { slot, bypass } => d.slot_mut(*slot)?.bypass = *bypass,
        MixerCmd::SetSidechain { slot, source } => {
            chain_owner(d, *slot)?;
            d.slot_mut(*slot)?.sidechain = *source;
        }
        MixerCmd::SetPluginParams { slot, params } => {
            if params.iter().any(|(_, v)| !v.is_finite()) {
                return Err(ModelError::range("params", "non-finite value"));
            }
            let s = d.slot_mut(*slot)?;
            for (p, v) in params {
                s.params.insert(*p, *v);
            }
        }
        MixerCmd::SetAutomationMode { strips, mode } => {
            if strips.is_empty() {
                return Err(ModelError::invalid(
                    "set the automation mode of at least one strip",
                ));
            }
            // A strip listed twice is set once, at its first occurrence
            // (pre-flight M21); an unknown strip fails the whole command,
            // which works on a copy.
            for (i, s) in strips.iter().enumerate() {
                if strips.iter().take(i).any(|x| x == s) {
                    continue;
                }
                d.mixer_mut().strip_mut(*s)?.automation = *mode;
            }
        }
        MixerCmd::SetEq { strip, plugin } => {
            d.mixer().strip(*strip)?;
            let old = match plugin {
                Some(p) => {
                    let id = d.counters_mut().alloc_plugin();
                    r.created.push(AnyId::Plugin(id));
                    d.mixer_mut()
                        .strip_mut(*strip)?
                        .eq
                        .replace(PluginSlot::new(id, p.clone()))
                }
                None => Some(
                    d.mixer_mut()
                        .strip_mut(*strip)?
                        .eq
                        .take()
                        .ok_or_else(|| ModelError::invalid("the EQ slot is empty"))?,
                ),
            };
            if let Some(o) = old {
                r.removed.push(AnyId::Plugin(o.id));
            }
        }
        MixerCmd::SetPluginState { slot, bytes } => {
            if bytes.is_empty() {
                return Err(ModelError::invalid("plugin settings are empty"));
            }
            let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            if len > crate::state::MAX_STATE_BYTES {
                return Err(ModelError::range("plugin settings bytes", len));
            }
            crate::state::store(d, *slot, bytes.clone(), &BTreeMap::new())?;
        }
        MixerCmd::SetColour { strip, colour } => {
            d.mixer_mut().strip_mut(*strip)?.colour = *colour;
        }
        MixerCmd::MakeMine { strip } => crate::marks::make_strip_mine(d, *strip)?,
        MixerCmd::AddInstrumentOutput { dest, index, name } => {
            let plugin = matches!(
                d.instruments().get(dest).map(|x| &x.kind),
                Some(DestKind::PluginInstrument { .. })
            );
            if !plugin {
                return Err(ModelError::invalid(format!(
                    "{dest} is not a plugin instrument"
                )));
            }
            if *index == 0 {
                return Err(ModelError::range("instrument_output", index));
            }
            let kind = StripKind::InstrumentOutput(*dest, *index);
            if d.mixer().find_kind(kind).is_some() {
                return Err(ModelError::invalid("that output already has a strip"));
            }
            let id = d.counters_mut().alloc_strip();
            d.mixer_mut().add(Strip::new(id, name.clone(), kind), None);
            r.created.push(AnyId::Strip(id));
        }
    }
    check_routing(d.mixer())
}
