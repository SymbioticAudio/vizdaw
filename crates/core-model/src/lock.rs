//! Locked tracks: a command that would change one is refused whole.
//!
//! [`check`] runs once for every command, on the song before and after it,
//! so it does not depend on what a command says it touches. Undo and redo
//! restore whole versions and never meet it. What a lock leaves free is
//! what [`same_lane`] does not compare, the mixer, and the settling of
//! crossfades, which runs after the check.

use crate::automation::{AutomationTarget, strip_of};
use crate::command::{
    AudioCmd, Command, DrumCmd, EventCmd, GroupCmd, LaneCmd, LooperCmd, MediaCmd, MixerCmd,
    ReferenceCmd, RegionCmd, RoutingCmd, SequenceCmd, SettingsCmd,
};
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::EventBody;
use crate::ids::{LaneId, SeqId};
use crate::lane::{Lane, Take};
use crate::mixer::StripKind;

/// What a locked track means to a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockRule {
    /// It may reach a track: refused if a locked one changed.
    Checked,
    /// It never reaches a track's content.
    Free,
    /// It rewrites regions so that they sound the same, on locked tracks
    /// too.
    Rescales,
}

/// The rule of `cmd`. No match here has a wildcard arm: a new command does
/// not compile until somebody decides.
pub fn rule(cmd: &Command) -> LockRule {
    use LockRule::{Checked, Free, Rescales};
    match cmd {
        Command::Sequence(c) => match c {
            SequenceCmd::Delete { .. } => Checked,
            SequenceCmd::New { .. }
            | SequenceCmd::Duplicate { .. }
            | SequenceCmd::Rename { .. }
            | SequenceCmd::SetKind { .. }
            | SequenceCmd::SetKeyboardSlot { .. }
            | SequenceCmd::SetTempo { .. }
            | SequenceCmd::SetMeter { .. }
            | SequenceCmd::SetMarkers { .. }
            | SequenceCmd::SetStartOffset { .. }
            | SequenceCmd::SetLength { .. }
            | SequenceCmd::SetComment { .. }
            | SequenceCmd::SetLoopRange { .. } => Free,
        },
        Command::Lane(c) => match c {
            LaneCmd::Remove { .. }
            | LaneCmd::Rename { .. }
            | LaneCmd::SetDest { .. }
            | LaneCmd::SetOutput { .. }
            | LaneCmd::SetFlags {
                arm: Some(true), ..
            }
            | LaneCmd::SetLength { .. }
            | LaneCmd::SetPlayQuantize { .. }
            | LaneCmd::SetPlayShift { .. }
            | LaneCmd::AddTake { .. }
            | LaneCmd::SetActiveTake { .. }
            | LaneCmd::RenameTake { .. }
            | LaneCmd::RemoveTake { .. }
            | LaneCmd::SetInput { .. }
            | LaneCmd::SetInputFx { .. }
            | LaneCmd::SetMpe { .. }
            | LaneCmd::SetMonitor { .. }
            | LaneCmd::SetFxActsOn { .. }
            | LaneCmd::TrackSynth { .. }
            | LaneCmd::MakeMine { .. } => Checked,
            LaneCmd::SetFlags {
                arm: Some(false) | None,
                ..
            }
            | LaneCmd::Add { .. }
            | LaneCmd::Reorder { .. }
            | LaneCmd::Duplicate { .. }
            | LaneCmd::SetHidden { .. }
            | LaneCmd::SetLocked { .. } => Free,
        },
        Command::Event(c) => match c {
            EventCmd::Insert { .. }
            | EventCmd::Delete { .. }
            | EventCmd::Move { .. }
            | EventCmd::SetPitch { .. }
            | EventCmd::SetVelocity { .. }
            | EventCmd::SetDuration { .. }
            | EventCmd::SetValue { .. }
            | EventCmd::SetDest { .. }
            | EventCmd::SetGroupChannel { .. }
            | EventCmd::SetMute { .. }
            | EventCmd::Nudge { .. }
            | EventCmd::Duplicate { .. }
            | EventCmd::Resize { .. }
            | EventCmd::TransposeInScale { .. }
            | EventCmd::SetPerNote { .. }
            | EventCmd::SetShape { .. }
            | EventCmd::ThinAutomation { .. }
            | EventCmd::Replace { .. }
            | EventCmd::Paste { .. } => Checked,
        },
        Command::Drum(c) => match c {
            DrumCmd::MarkDrumLane { .. }
            | DrumCmd::AddRow { .. }
            | DrumCmd::RenameRow { .. }
            | DrumCmd::SetRowNote { .. }
            | DrumCmd::SetRowShowVelocity { .. }
            | DrumCmd::ReorderRow { .. }
            | DrumCmd::RemoveRow { .. }
            | DrumCmd::MoveRowToLane { .. }
            | DrumCmd::SplitRowToLane { .. }
            | DrumCmd::Paint { .. } => Checked,
        },
        Command::Reference(c) => match c {
            ReferenceCmd::Insert { .. }
            | ReferenceCmd::FromSelection { .. }
            | ReferenceCmd::FromRange { .. }
            | ReferenceCmd::RePoint { .. }
            | ReferenceCmd::MakePrivateCopy { .. }
            | ReferenceCmd::Flatten { .. }
            | ReferenceCmd::SetParams { .. } => Checked,
        },
        Command::Audio(c) => match c {
            AudioCmd::Insert { .. }
            | AudioCmd::Trim { .. }
            | AudioCmd::Split { .. }
            | AudioCmd::SetName { .. }
            | AudioCmd::SetGain { .. }
            | AudioCmd::SetFades { .. }
            | AudioCmd::Normalize { .. }
            | AudioCmd::FadeTo { .. }
            | AudioCmd::RemoveFades { .. }
            | AudioCmd::SetSource { .. }
            | AudioCmd::Crossfade { .. }
            | AudioCmd::RemoveCrossfade { .. } => Checked,
        },
        Command::Region(c) => match c {
            RegionCmd::Move { .. }
            | RegionCmd::Copy { .. }
            | RegionCmd::Trim { .. }
            | RegionCmd::Split { .. }
            | RegionCmd::SplitEvery { .. }
            | RegionCmd::Insert { .. }
            | RegionCmd::SetName { .. }
            | RegionCmd::SetLoop { .. }
            | RegionCmd::Join { .. } => Checked,
        },
        Command::Routing(c) => match c {
            RoutingCmd::EditDestination { .. }
            | RoutingCmd::RemoveDestination { .. }
            | RoutingCmd::RemoveOutput { .. } => Checked,
            RoutingCmd::AddDestination { .. }
            | RoutingCmd::RenameDestination { .. }
            | RoutingCmd::AddOutput { .. }
            | RoutingCmd::RenameOutput { .. }
            | RoutingCmd::EditOutput { .. }
            | RoutingCmd::SetMpe { .. }
            | RoutingCmd::SetReturnLatency { .. }
            | RoutingCmd::SetMidiMix { .. } => Free,
        },
        Command::Media(c) => match c {
            MediaCmd::Remove { .. } => Checked,
            MediaCmd::Relink { .. } | MediaCmd::Convert { .. } => Rescales,
            MediaCmd::Add { .. } | MediaCmd::Rename { .. } | MediaCmd::Compact => Free,
        },
        // A locked track's mixer channel stays free.
        Command::Mixer(c) => match c {
            MixerCmd::AddBus { .. }
            | MixerCmd::RemoveBus { .. }
            | MixerCmd::RenameStrip { .. }
            | MixerCmd::MoveStrip { .. }
            | MixerCmd::SetGain { .. }
            | MixerCmd::SetPan { .. }
            | MixerCmd::SetMute { .. }
            | MixerCmd::SetSolo { .. }
            | MixerCmd::SetOutput { .. }
            | MixerCmd::AddSend { .. }
            | MixerCmd::EditSend { .. }
            | MixerCmd::RemoveSend { .. }
            | MixerCmd::AddInsert { .. }
            | MixerCmd::RemoveInsert { .. }
            | MixerCmd::MoveInsert { .. }
            | MixerCmd::SetBypass { .. }
            | MixerCmd::SetSidechain { .. }
            | MixerCmd::SetPluginParams { .. }
            | MixerCmd::AddInstrumentOutput { .. }
            | MixerCmd::SetAutomationMode { .. }
            | MixerCmd::SetEq { .. }
            | MixerCmd::SetPluginState { .. }
            | MixerCmd::SetColour { .. }
            | MixerCmd::MakeMine { .. } => Free,
        },
        Command::Looper(c) => match c {
            LooperCmd::AddLayer { .. }
            | LooperCmd::ShowLayers { .. }
            | LooperCmd::Clear { .. }
            | LooperCmd::Set { .. }
            | LooperCmd::SetOptions { .. } => Free,
        },
        Command::Groups(c) => match c {
            GroupCmd::NewGroup { .. }
            | GroupCmd::RenameGroup { .. }
            | GroupCmd::SetGroupColour { .. }
            | GroupCmd::AddToGroup { .. }
            | GroupCmd::RemoveFromGroup { .. }
            | GroupCmd::SetGroupLinks { .. }
            | GroupCmd::DeleteGroup { .. }
            | GroupCmd::NewVca { .. }
            | GroupCmd::RenameVca { .. }
            | GroupCmd::SetVcaColour { .. }
            | GroupCmd::AssignVca { .. }
            | GroupCmd::UnassignVca { .. }
            | GroupCmd::SetVcaLevel { .. }
            | GroupCmd::SetVcaMute { .. }
            | GroupCmd::SetVcaSolo { .. }
            | GroupCmd::SetVcaMode { .. }
            | GroupCmd::DeleteVca { .. } => Free,
        },
        Command::Settings(c) => match c {
            SettingsCmd::SetFormat { .. } => Rescales,
            SettingsCmd::SetTemplate { .. }
            | SettingsCmd::SetHistoryDepth { .. }
            | SettingsCmd::SetAutosaveKeep { .. }
            | SettingsCmd::SetLearn { .. }
            | SettingsCmd::RemoveLearn { .. }
            | SettingsCmd::SetInfo { .. }
            | SettingsCmd::SetClick { .. } => Free,
        },
        Command::Record(_) | Command::WriteAutomation(_) | Command::ModifyNotes { .. } => Checked,
        Command::SelectAndModify {
            modify: Some(_), ..
        } => Checked,
        Command::SelectAndModify { modify: None, .. } => Free,
    }
}

fn locked(name: &str) -> ModelError {
    ModelError::TrackLocked { name: name.into() }
}

/// Refuses `cmd` if a track locked in `before` differs in `after`, or is
/// gone. Every command is compared, whatever its [`rule`]: a wrong "free"
/// refuses, it never lets a change through.
pub(crate) fn check(before: &Document, after: &Document, cmd: &Command) -> Result<()> {
    let rescales = rule(cmd) == LockRule::Rescales;
    for id in before.sequences().changed_keys(after.sequences()) {
        // A new sequence holds no track that was locked.
        let Some(old) = before.sequences().get(id) else {
            continue;
        };
        let new = after.sequences().get(id);
        for (i, lane) in old.lanes.iter().enumerate().filter(|(_, l)| l.locked) {
            let now = new.and_then(|s| {
                // Most commands leave the order of the tracks alone.
                let here = s.lanes.get(i).filter(|l| l.id == lane.id);
                here.or_else(|| s.lane(lane.id))
            });
            if !now.is_some_and(|now| same_lane(lane, now, rescales)) {
                return Err(locked(&lane.name));
            }
        }
    }
    Ok(())
}

/// Whether nothing that a lock protects differs. It names every field: a
/// new one does not compile until somebody decides.
fn same_lane(old: &Lane, new: &Lane, rescales: bool) -> bool {
    let Lane {
        id,
        name,
        midi_dest,
        audio_out,
        // Free.
        mute: _,
        solo: _,
        arm,
        length,
        looped,
        length_locked,
        play_quantize,
        play_shift,
        drum,
        takes,
        active_take,
        input,
        monitor,
        input_fx,
        acts_on,
        mpe,
        // Free.
        co_producer: _,
        hidden: _,
        locked: _,
    } = old;
    *id == new.id
        && *name == new.name
        && *midi_dest == new.midi_dest
        && *audio_out == new.audio_out
        // Disarming is free.
        && (*arm || !new.arm)
        && *length == new.length
        && *looped == new.looped
        && *length_locked == new.length_locked
        && *play_quantize == new.play_quantize
        && *play_shift == new.play_shift
        && *drum == new.drum
        && *active_take == new.active_take
        && *input == new.input
        && *monitor == new.monitor
        && *input_fx == new.input_fx
        && *acts_on == new.acts_on
        && *mpe == new.mpe
        && takes.len() == new.takes.len()
        && takes
            .iter()
            .zip(&new.takes)
            .all(|(a, b)| same_take(a, b, rescales))
}

/// Whether two takes hold the same events; with `rescales`, the same IDs
/// at the same ticks.
fn same_take(old: &Take, new: &Take, rescales: bool) -> bool {
    let Take { id, name, events } = old;
    *id == new.id
        && *name == new.name
        && if rescales {
            events.ptr_eq(&new.events) || events.keys().eq(new.events.keys())
        } else {
            *events == new.events
        }
}

/// Refuses a command that names track `lane` when it is locked, for one
/// that may leave the track as it was and still must not use it.
pub(crate) fn refuse_locked(doc: &Document, seq: SeqId, lane: LaneId) -> Result<()> {
    let l = doc.lane(seq, lane)?;
    if l.locked {
        return Err(locked(&l.name));
    }
    Ok(())
}

/// The locked track that keeps automation of `target` in `seq` from being
/// written, by name: one whose active take holds points for it, else the
/// first of the tracks that play its channel when all of them are locked.
/// A bus, the master and a VCA are played by no track. An unknown sequence
/// blocks nothing.
pub fn blocks_automation(doc: &Document, seq: SeqId, target: AutomationTarget) -> Option<String> {
    let seq = doc.sequence(seq).ok()?;
    if !seq.lanes.iter().any(|l| l.locked) {
        return None;
    }
    let holds = |l: &&Lane| {
        l.locked
            && l.active().is_some_and(|t| {
                t.events.values().any(
                    |e| matches!(e.body, EventBody::Automation { target: t, .. } if t == target),
                )
            })
    };
    if let Some(l) = seq.lanes.iter().find(holds) {
        return Some(l.name.clone());
    }
    let mut playing = seq.lanes.iter().filter(|l| plays(doc, l, target));
    let first = playing.next()?;
    (first.locked && playing.all(|l| l.locked)).then(|| first.name.clone())
}

/// Whether `lane` plays through the channel `target` belongs to, or the
/// destination whose velocities it scales.
fn plays(doc: &Document, lane: &Lane, target: AutomationTarget) -> bool {
    if let AutomationTarget::VelocityScale(d) = target {
        return lane.midi_dest == Some(d);
    }
    let strip = strip_of(doc, target).and_then(|s| doc.mixer().strip(s).ok());
    match strip.map(|s| s.kind) {
        Some(StripKind::AudioPath(o)) => lane.audio_out == Some(o),
        Some(StripKind::Instrument(d) | StripKind::InstrumentOutput(d, _)) => {
            lane.midi_dest == Some(d)
        }
        Some(StripKind::BuiltinSynth) => lane
            .midi_dest
            .and_then(|d| doc.instruments().get(&d))
            .is_some_and(|d| d.kind.is_builtin_synth()),
        Some(StripKind::Bus | StripKind::Master) | None => false,
    }
}
