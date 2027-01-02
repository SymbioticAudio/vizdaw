//! Locked tracks: a command that would change one is refused whole.
//!
//! [`check`] runs once for every command, on the song before and after it,
//! so it does not depend on what a command says it touches. Undo and redo
//! restore whole versions and never meet it. What a lock leaves free is
//! what [`same_lane`] does not compare, the mixer, and the settling of
//! crossfades, which runs after the check.

use crate::automation::{AutomationTarget, strip_of};
use crate::command::{
    AudioCmd, BounceCmd, Command, DrumCmd, EventCmd, GroupCmd, LaneCmd, LooperCmd, MediaCmd,
    MixerCmd, PatternCmd, ReferenceCmd, RegionCmd, RoutingCmd, SequenceCmd, SettingsCmd,
};
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody};
use crate::ids::{DestId, LaneId, SeqId};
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
        Command::Pattern(c) => match c {
            PatternCmd::Create { .. }
            | PatternCmd::SetSteps { .. }
            | PatternCmd::SetRow { .. }
            | PatternCmd::AddRow { .. }
            | PatternCmd::RemoveRow { .. }
            | PatternCmd::MoveRow { .. }
            | PatternCmd::Spread { .. }
            | PatternCmd::Turn { .. }
            | PatternCmd::SetSwing { .. }
            | PatternCmd::ToNotes { .. }
            | PatternCmd::FromNotes { .. } => Checked,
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
            | MixerCmd::InsertToEq { .. }
            | MixerCmd::EqToInsert { .. }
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
            | LooperCmd::SetOptions { .. }
            // On tracks of its own.
            | LooperCmd::ToTrack { .. } => Free,
        },
        Command::Bounce(c) => match c {
            // Muting a whole track is free, muting its regions is not.
            BounceCmd::InPlace { .. } => Checked,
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
    compare(before, after, rescales.then_some(same_but_frames))
}

/// [`check`] for `after` made from `before` by many commands, a merge: what
/// the settling of crossfades after each one may do to a locked track is no
/// reason to refuse.
pub fn check_locked(before: &Document, after: &Document) -> Result<()> {
    compare(before, after, Some(same_but_settled))
}

/// Whether two events that differ count as the same.
type SameEvent = fn(&Event, &Event) -> bool;

fn compare(before: &Document, after: &Document, same: Option<SameEvent>) -> Result<()> {
    match changed_lanes(before, after, same).next() {
        Some((_, lane)) => Err(locked(&lane.name)),
        None => Ok(()),
    }
}

/// The tracks locked in `before` that differ in `after` in anything a lock
/// protects, or are gone: what an Undo or a Redo, which never meets
/// [`check`], does to them. A crossfade that only settled counts, and so do
/// frame numbers that a new song format rescaled: nothing here tells either
/// from an edit.
pub fn changed_locked(before: &Document, after: &Document) -> Vec<(SeqId, LaneId)> {
    changed_lanes(before, after, None)
        .map(|(seq, lane)| (seq, lane.id))
        .collect()
}

/// The tracks locked in `before` that `after` lacks, or holds with
/// differences beyond `same`.
fn changed_lanes<'a>(
    before: &'a Document,
    after: &'a Document,
    same: Option<SameEvent>,
) -> impl Iterator<Item = (SeqId, &'a Lane)> {
    let changed = before.sequences().changed_keys(after.sequences());
    changed
        .into_iter()
        // A new sequence holds no track that was locked.
        .filter_map(|id| Some((*id, before.sequences().get(id)?, after.sequences().get(id))))
        .flat_map(|(id, old, new)| {
            let lanes = old.lanes.iter().enumerate();
            lanes.map(move |(i, lane)| (id, i, lane, new))
        })
        .filter(move |(_, i, lane, new)| {
            let now = || {
                let new = (*new)?;
                // Most commands leave the order of the tracks alone.
                let here = new.lanes.get(*i).filter(|l| l.id == lane.id);
                here.or_else(|| new.lane(lane.id))
            };
            lane.locked && !now().is_some_and(|now| same_lane(lane, now, same))
        })
        .map(|(id, _, lane, _)| (id, lane))
}

/// Whether nothing that a lock protects differs. It names every field: a
/// new one does not compile until somebody decides.
fn same_lane(old: &Lane, new: &Lane, same: Option<SameEvent>) -> bool {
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
            .all(|(a, b)| same_take(a, b, same))
}

/// Whether two takes hold the same events, or with `same`, events it counts
/// as the same.
fn same_take(old: &Take, new: &Take, same: Option<SameEvent>) -> bool {
    let Take { id, name, events } = old;
    *id == new.id
        && *name == new.name
        && if let Some(same) = same {
            events.ptr_eq(&new.events)
                || (events.len() == new.events.len()
                    && events
                        .values()
                        .zip(new.events.values())
                        .all(|(a, b)| same(a, b)))
        } else {
            *events == new.events
        }
}

/// Whether two events differ in nothing but the frame numbers of an audio
/// region.
fn same_but_frames(old: &Event, new: &Event) -> bool {
    if old == new {
        return true;
    }
    let mut old = old.clone();
    if let (
        EventBody::AudioRegion {
            source_offset,
            length,
            fade_in,
            fade_out,
            ..
        },
        EventBody::AudioRegion {
            source_offset: new_offset,
            length: new_length,
            fade_in: new_in,
            fade_out: new_out,
            ..
        },
    ) = (&mut old.body, &new.body)
    {
        (*source_offset, *length) = (*new_offset, *new_length);
        fade_in.length_frames = new_in.length_frames;
        fade_out.length_frames = new_out.length_frames;
    }
    old == *new
}

/// Whether two events differ in nothing but a crossfade that was shortened
/// or removed ([`crate::crossfade`]).
fn same_but_settled(old: &Event, new: &Event) -> bool {
    if old == new {
        return true;
    }
    let mut old = old.clone();
    if let (
        EventBody::AudioRegion {
            crossfade, fade_in, ..
        },
        EventBody::AudioRegion {
            crossfade: new_crossfade,
            fade_in: new_in,
            ..
        },
    ) = (&mut old.body, &new.body)
        && *crossfade
    {
        *crossfade = *new_crossfade;
        fade_in.length_frames = fade_in.length_frames.min(new_in.length_frames);
    }
    old == *new
}

/// Refuses a command that names track `lane` when it is locked, for one
/// that may leave the track as it was and still must not use it.
pub fn refuse_locked(doc: &Document, seq: SeqId, lane: LaneId) -> Result<()> {
    let l = doc.lane(seq, lane)?;
    if l.locked {
        return Err(locked(&l.name));
    }
    Ok(())
}

/// The locked track that keeps automation of `target` in `seq` from being
/// written, by name: one whose active take holds points for it, else the
/// first one heard through its channel when no unlocked track plays that.
/// A bus, the master and a VCA are played by no track. An unknown sequence
/// blocks nothing.
///
/// The two sides count differently, so that a doubt refuses. An unlocked
/// track plays one channel, the one the app shows for it
/// ([`crate::marks::lane_strip`]): its output path's, else its
/// destination's (with an instrument's further outputs). A locked track is heard through both, and through every
/// destination its single notes, drum rows and pattern rows name.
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
    let kind = strip_of(doc, target)
        .and_then(|s| doc.mixer().strip(s).ok())
        .map(|s| s.kind);
    let velocity = match target {
        AutomationTarget::VelocityScale(d) => Some(d),
        _ => None,
    };
    // Whether what is sent to `d` comes through the channel, or has its
    // velocities scaled.
    let through = |d: DestId| match kind {
        _ if velocity.is_some() => velocity == Some(d),
        Some(StripKind::Instrument(x) | StripKind::InstrumentOutput(x, _)) => x == d,
        Some(StripKind::BuiltinSynth) => doc
            .instruments()
            .get(&d)
            .is_some_and(|d| d.kind.is_builtin_synth()),
        Some(StripKind::AudioPath(_) | StripKind::Bus | StripKind::Master) | None => false,
    };
    let on_path = |l: &Lane| {
        l.audio_out
            .is_some_and(|o| kind == Some(StripKind::AudioPath(o)))
    };
    let on_dest = |l: &Lane| l.midi_dest.is_some_and(through);
    let plays = |l: &Lane| {
        // A destination's velocities are no channel's.
        on_path(l) || ((l.audio_out.is_none() || velocity.is_some()) && on_dest(l))
    };
    if seq.lanes.iter().any(|l| !l.locked && plays(l)) {
        return None;
    }
    let heard = |l: &&Lane| l.locked && (on_path(l) || on_dest(l) || single_dests(l).any(through));
    seq.lanes.iter().find(heard).map(|l| l.name.clone())
}

/// The destinations that parts of `lane` name for themselves: its drum
/// rows, and the events and pattern rows of its active take.
fn single_dests(lane: &Lane) -> impl Iterator<Item = DestId> + '_ {
    let rows = lane.drum.iter().flat_map(|d| d.rows.iter());
    let events = lane.active().into_iter().flat_map(|t| t.events.values());
    rows.filter_map(|r| r.dest).chain(events.flat_map(|e| {
        let rows = e.pattern().into_iter().flat_map(|p| p.rows.iter());
        e.dest.into_iter().chain(rows.filter_map(|r| r.dest))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::apply;
    use crate::event::{Fade, FadeShape};
    use crate::time::Tick;

    /// No command changes more than frame numbers when it rescales, so the
    /// track after it is made here.
    #[test]
    fn rescaling_changes_only_frame_numbers() {
        let seq = SeqId(0);
        let run = |d: &Document, c: Command| apply(d, &c).unwrap().doc;
        let new = SequenceCmd::New { name: "S".into() };
        let d = run(&Document::new(), Command::Sequence(new));
        let mut d = run(
            &d,
            Command::Media(MediaCmd::Add {
                path: "Media/a.caf".into(),
                sample_rate: 44_100,
                channels: 2,
                length_frames: 441_000,
                content_hash: None,
                name: None,
                origin: None,
            }),
        );
        let media = *d.media().keys().next().unwrap();
        let lane = d.sequence(seq).unwrap().lanes[0].id;
        d = run(
            &d,
            Command::Audio(AudioCmd::Insert {
                seq,
                lane,
                tick: Tick(0),
                media,
                source_offset: 100,
                length: 1_000,
                gain_db: 0.0,
                fade_in: Fade::default(),
                fade_out: Fade::default(),
            }),
        );
        let old = d.lane(seq, lane).unwrap();
        let checked = |f: &dyn Fn(&mut Event)| {
            let mut new = old.clone();
            for t in new.takes.iter_mut() {
                let mut e = t.events.values().next().unwrap().clone();
                f(&mut e);
                t.events.insert(e.key(), e);
            }
            same_lane(old, &new, Some(same_but_frames))
        };
        assert!(checked(&|e| {
            if let EventBody::AudioRegion {
                source_offset,
                length,
                fade_in,
                fade_out,
                ..
            } = &mut e.body
            {
                (*source_offset, *length) = (200, 2_000);
                (fade_in.length_frames, fade_out.length_frames) = (5, 6);
            }
        }));
        for field in ["media", "gain", "name", "crossfade", "shape"] {
            let changed = checked(&|e| {
                let EventBody::AudioRegion {
                    media,
                    gain_db,
                    name,
                    crossfade,
                    fade_in,
                    ..
                } = &mut e.body
                else {
                    panic!("no region")
                };
                match field {
                    "media" => media.0 += 1,
                    "gain" => *gain_db = 1.0,
                    "name" => *name = Some("N".into()),
                    "crossfade" => *crossfade = true,
                    _ => fade_in.shape = FadeShape::EqualPower,
                }
            });
            assert!(!changed, "{field}");
        }
        assert!(!checked(&|e| e.mute = true));
    }

    /// Settling lets a crossfade shrink or go, and nothing else.
    #[test]
    fn settling_only_takes_crossfades_away() {
        let region = |crossfade: bool, length_frames: u64, gain_db: f32| {
            let fade_in = Fade {
                length_frames,
                shape: FadeShape::EqualPower,
            };
            EventBody::AudioRegion {
                media: crate::ids::MediaId(1),
                source_offset: 0,
                length: 1_000,
                gain_db,
                fade_in,
                fade_out: Fade::default(),
                name: None,
                crossfade,
            }
        };
        let event = |crossfade, length_frames, gain_db| {
            crate::event::EventSpec::new(Tick(0), region(crossfade, length_frames, gain_db))
                .with_id(crate::ids::EventId(900))
        };
        let old = event(true, 500, 0.0);
        assert!(same_but_settled(&old, &old));
        assert!(same_but_settled(&old, &event(true, 200, 0.0)));
        assert!(same_but_settled(&old, &event(false, 500, 0.0)));
        assert!(!same_but_settled(&old, &event(true, 600, 0.0)));
        assert!(!same_but_settled(&old, &event(true, 200, 1.0)));
        let plain = event(false, 500, 0.0);
        assert!(!same_but_settled(&plain, &old));
        assert!(!same_but_settled(&plain, &event(false, 200, 0.0)));
    }

    /// Many commands can change a track that was locked before them all, by
    /// unlocking it first.
    #[test]
    fn a_track_locked_at_the_start_is_compared_at_the_end() {
        let seq = SeqId(0);
        let run = |d: &Document, c: Command| apply(d, &c).unwrap().doc;
        let new = SequenceCmd::New { name: "S".into() };
        let d = run(&Document::new(), Command::Sequence(new));
        let lane = d.sequence(seq).unwrap().lanes[0].id;
        let set = |d: &Document, locked| {
            let lanes = vec![lane];
            run(d, Command::Lane(LaneCmd::SetLocked { seq, lanes, locked }))
        };
        let before = set(&d, true);
        let open = set(&before, false);
        assert!(check_locked(&before, &open).is_ok());
        let name = "Other".into();
        let after = run(&open, Command::Lane(LaneCmd::Rename { seq, lane, name }));
        assert!(check_locked(&before, &after).is_err());
        assert!(check_locked(&open, &after).is_ok());
        assert!(check_locked(&before, &Document::new()).is_err());
    }
}
