//! Commands: every edit is a `Command` applied by the pure [`apply`].

pub mod audio;
pub mod bounce;
pub mod drum;
pub mod event;
pub mod groups;
pub mod lane;
pub mod looper;
pub mod media;
pub mod mixer;
pub(crate) mod new_audio_track;
pub mod pattern;
pub mod record;
pub mod reference;
pub mod region;
pub mod routing;
mod select;
pub mod sequence;
pub mod settings;
pub(crate) mod strips;

pub use audio::{AudioCmd, CrossfadeLength, FadeEdge};
pub use bounce::{BounceCmd, BouncedTrack};
pub use drum::DrumCmd;
pub use event::{
    EVENTS_ON_AUDIO, EventCmd, NOTES_HIDDEN, NOTHING_TO_PASTE, PasteEvent, PasteTrack,
};
pub use groups::GroupCmd;
pub use lane::LaneCmd;
pub use looper::{LoopChange, LoopCopy, LoopTrack, LooperCmd, NewLoop};
pub use media::{MediaCmd, MediaSwap, NewMedia};
pub use mixer::MixerCmd;
pub use pattern::{PatternCmd, RowChange};
pub use record::{
    AutomationWrite, LaneRecord, MAX_WRITE_POINTS, RecordPass, RecordedContent, RecordedMedia,
    RecordedRegion, window_over_loop,
};
pub use reference::ReferenceCmd;
pub use region::RegionCmd;
pub use routing::RoutingCmd;
pub use sequence::SequenceCmd;
pub use settings::SettingsCmd;

use crate::document::Document;
use crate::error::Result;
use crate::ids::{AnyId, LaneId, SeqId};
use crate::modify::Modify;
use crate::rule::{Rule, SelectMode};
use crate::selection::{Selection, ViewFilter};
use crate::time::Tick;

/// What a command did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// IDs created, in creation order.
    pub created: Vec<AnyId>,
    /// IDs removed.
    pub removed: Vec<AnyId>,
    /// IDs that kept their identity but moved (to another lane or
    /// sequence).
    pub moved: Vec<AnyId>,
    /// (source, copy) for each lane and strip a command copies: the copy
    /// keeps its source's `co_producer` flag ([`crate::marks::settle`]).
    pub copied: Vec<(AnyId, AnyId)>,
    /// Non-fatal notes for the user.
    pub warnings: Vec<String>,
    /// The warnings that are about one event (a crossfade settled), each
    /// with that event: a later line about the same event replaces an
    /// earlier one when notes are merged. The lines are also in `warnings`.
    pub settled: Vec<(crate::ids::EventId, String)>,
    /// How many notes a growing MIDI region removed because its old window
    /// hid them; one line in `warnings` says so.
    pub hidden_removed: usize,
}

/// The result of applying a command.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The new document.
    pub doc: Document,
    /// What changed.
    pub report: Report,
    /// The new selection, for commands that change it.
    pub selection: Option<Selection>,
}

/// The current selection and view filter, for commands that act on them.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// The document's selection.
    pub selection: &'a Selection,
    /// The view filter of the view issuing the command.
    pub filter: &'a ViewFilter,
}

/// Every edit the model supports.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Sequence-level edits.
    Sequence(SequenceCmd),
    /// Lane and take edits.
    Lane(LaneCmd),
    /// Event edits.
    Event(EventCmd),
    /// Drum-lane edits.
    Drum(DrumCmd),
    /// Reference edits.
    Reference(ReferenceCmd),
    /// Audio-region edits.
    Audio(AudioCmd),
    /// Region edits: MIDI regions with their owned events, and audio
    /// regions.
    Region(RegionCmd),
    /// Step-pattern edits.
    Pattern(PatternCmd),
    /// Destination and output edits.
    Routing(RoutingCmd),
    /// Media-pool edits.
    Media(MediaCmd),
    /// Mixer edits.
    Mixer(MixerCmd),
    /// Looper edits.
    Looper(LooperCmd),
    /// Bounce in Place.
    Bounce(BounceCmd),
    /// Fader-group edits.
    Groups(GroupCmd),
    /// Document-settings edits.
    Settings(SettingsCmd),
    /// A finished recording pass, applied whole (sub-project 5 spec §4.7).
    Record(RecordPass),
    /// Writes points over a range of one target, as a Write pass does
    /// (plan 8e Ruling 2): the target's points in `start..=end` go and the
    /// new ones take their place. Name "Write Automation".
    WriteAutomation(AutomationWrite),
    /// Select events by rule, then optionally modify them (or copies).
    SelectAndModify {
        /// Rule; `None` uses the current selection as is.
        rule: Option<Rule>,
        /// How the rule combines with the selection.
        mode: SelectMode,
        /// Modification; `None` only changes the selection.
        modify: Option<Modify>,
        /// Modify copies inserted beside the originals.
        to_copy: bool,
    },
    /// Modify the notes of named tracks (plan 8c Ruling 2): the notes of
    /// each lane's active take that start in `range` (`[start, end)`, or
    /// the whole track), whatever the selection. The selection and Modify
    /// Again's memory stay as they were.
    ModifyNotes {
        /// The sequence.
        seq: SeqId,
        /// Its tracks, each needing a note in range.
        lanes: Vec<LaneId>,
        /// `[start, end)`; `None` is the whole track.
        range: Option<(Tick, Tick)>,
        /// What to do to the notes.
        modify: Modify,
    },
}

impl Command {
    /// The stable name, used for key bindings and undo labels.
    pub fn name(&self) -> &'static str {
        match self {
            Command::Sequence(c) => c.name(),
            Command::Lane(c) => c.name(),
            Command::Event(c) => c.name(),
            Command::Drum(c) => c.name(),
            Command::Reference(c) => c.name(),
            Command::Audio(c) => c.name(),
            Command::Region(c) => c.name(),
            Command::Pattern(c) => c.name(),
            Command::Routing(c) => c.name(),
            Command::Media(c) => c.name(),
            Command::Mixer(c) => c.name(),
            Command::Looper(c) => c.name(),
            Command::Bounce(c) => c.name(),
            Command::Groups(c) => c.name(),
            Command::Settings(c) => c.name(),
            Command::Record(p) => p.name(),
            Command::WriteAutomation(_) => "Write Automation",
            Command::SelectAndModify { modify, .. } => {
                modify.as_ref().map_or("Select", Modify::name)
            }
            Command::ModifyNotes { modify, .. } => modify.name(),
        }
    }

    /// The undo label of this command applied to `before`: its
    /// [`Command::name`], except where the label names what changed
    /// ([`SettingsCmd::label`], [`LooperCmd::label`]).
    pub fn label(&self, before: &Document) -> &'static str {
        match self {
            Command::Settings(c) => c.label(before),
            Command::Looper(c) => c.label(before),
            _ => self.name(),
        }
    }
}

/// Applies a command with an empty selection and no view filter.
pub fn apply(doc: &Document, cmd: &Command) -> Result<Applied> {
    let selection = Selection::default();
    let filter = ViewFilter::default();
    apply_in(
        doc,
        Context {
            selection: &selection,
            filter: &filter,
        },
        cmd,
    )
}

/// Applies a command in the context of a selection and view filter. Pure:
/// `doc` is never changed; on error nothing is returned but the error.
/// Refused with [`crate::ModelError::TrackLocked`] when it would change a
/// locked track ([`crate::lock`]).
pub fn apply_in(doc: &Document, ctx: Context<'_>, cmd: &Command) -> Result<Applied> {
    let mut d = doc.clone();
    let mut report = Report::default();
    let selection = match cmd {
        Command::Sequence(c) => {
            sequence::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Lane(c) => {
            lane::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Event(EventCmd::Paste { seq, tracks }) => {
            Some(event::paste(&mut d, *seq, tracks, &mut report)?)
        }
        Command::Event(c) => {
            event::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Drum(c) => {
            drum::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Reference(c) => {
            reference::apply(&mut d, ctx, c, &mut report)?;
            None
        }
        Command::Audio(c) => {
            audio::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Region(c) => {
            region::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Pattern(c) => {
            pattern::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Routing(c) => {
            routing::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Media(c) => {
            media::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Mixer(c) => {
            mixer::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Looper(c) => {
            looper::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Bounce(c) => {
            bounce::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Groups(c) => {
            groups::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Settings(c) => {
            settings::apply(&mut d, c, &mut report)?;
            None
        }
        Command::Record(p) => {
            record::apply(&mut d, p, &mut report)?;
            None
        }
        Command::WriteAutomation(w) => {
            record::write_automation(&mut d, w, &mut report)?;
            None
        }
        Command::SelectAndModify {
            rule,
            mode,
            modify,
            to_copy,
        } => Some(select::apply(
            &mut d,
            ctx,
            rule.as_ref(),
            *mode,
            modify.as_ref(),
            *to_copy,
            &mut report,
        )?),
        Command::ModifyNotes {
            seq,
            lanes,
            range,
            modify,
        } => {
            let selection = select::notes_of(&d, *seq, lanes, *range)?;
            let filter = ViewFilter::default();
            let ctx = Context {
                selection: &selection,
                filter: &filter,
            };
            // The selection it makes is dropped: the document's stays.
            select::apply(
                &mut d,
                ctx,
                None,
                SelectMode::Select,
                Some(modify),
                false,
                &mut report,
            )?;
            None
        }
    };
    // Before the crossfades settle: a crossfade fixed on a locked track is
    // no reason to refuse, nor may it hide one.
    crate::lock::check(doc, &d, cmd)?;
    match report.hidden_removed {
        0 => {}
        1 => report
            .warnings
            .push("1 note hidden by the trim was removed.".to_owned()),
        n => report
            .warnings
            .push(format!("{n} notes hidden by the trim were removed.")),
    }
    crate::crossfade::settle(doc, &mut d, &mut report)?;
    Ok(Applied {
        doc: d,
        report,
        selection,
    })
}
