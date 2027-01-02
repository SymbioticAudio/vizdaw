//! Events: MIDI 2.0 channel-voice data, text, references and audio regions.

use crate::automation::AutomationTarget;
use crate::ids::{DestId, EventId, MediaId, SeqId};
use crate::pattern::StepPattern;
use crate::shape::SegmentShape;
use crate::time::Tick;
use im::Vector;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// One event on a lane's take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// Document-unique ID.
    pub id: EventId,
    /// Start position.
    pub tick: Tick,
    /// Destination override (else the lane's MIDI destination).
    pub dest: Option<DestId>,
    /// `(group, channel)` override, each 0–15.
    pub group_channel: Option<(u8, u8)>,
    /// Per-event mute; on a reference it mutes that use.
    pub mute: bool,
    /// What the event is.
    pub body: EventBody,
    /// The MIDI region that owns this event (MIDI regions spec): set only on
    /// ownable events ([`ownable`](crate::midi_region::ownable)). Absent in
    /// files when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<EventId>,
}

/// An event without an ID, as passed to insert commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventSpec {
    /// Start position.
    pub tick: Tick,
    /// Destination override.
    pub dest: Option<DestId>,
    /// `(group, channel)` override.
    pub group_channel: Option<(u8, u8)>,
    /// Mute flag.
    pub mute: bool,
    /// What the event is.
    pub body: EventBody,
}

impl EventSpec {
    /// A spec with no overrides and no mute.
    pub fn new(tick: Tick, body: EventBody) -> EventSpec {
        EventSpec {
            tick,
            dest: None,
            group_channel: None,
            mute: false,
            body,
        }
    }

    /// Gives the spec an ID.
    pub fn with_id(self, id: EventId) -> Event {
        Event {
            id,
            tick: self.tick,
            dest: self.dest,
            group_channel: self.group_channel,
            mute: self.mute,
            body: self.body,
            region: None,
        }
    }
}

impl Event {
    /// The event without its ID (and without its owner).
    pub fn spec(&self) -> EventSpec {
        EventSpec {
            tick: self.tick,
            dest: self.dest,
            group_channel: self.group_channel,
            mute: self.mute,
            body: self.body.clone(),
        }
    }

    /// The take key `(tick, id)` this event is stored under.
    pub fn key(&self) -> (Tick, EventId) {
        (self.tick, self.id)
    }

    /// The pattern of a MIDI region that has one.
    pub fn pattern(&self) -> Option<&Arc<StepPattern>> {
        match &self.body {
            EventBody::MidiRegion { pattern, .. } => pattern.as_ref(),
            _ => None,
        }
    }
}

/// The payload of an event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "type", rename_all = "snake_case")]
pub enum EventBody {
    /// A note with MIDI 2.0 velocities.
    Note {
        /// Note number 0–127.
        pitch: u8,
        /// 16-bit attack velocity.
        velocity: u16,
        /// 16-bit release velocity.
        release_velocity: u16,
        /// Length in ticks (>= 0).
        duration: Tick,
        /// Optional MIDI 2.0 note attribute.
        attribute: Option<NoteAttribute>,
        /// Per-note controllers and pitch bend.
        per_note: Vector<PerNoteCtl>,
    },
    /// Control change with a 32-bit value.
    Cc {
        /// Controller number 0–127.
        index: u8,
        /// 32-bit value.
        value: u32,
    },
    /// 32-bit pitch bend (0x8000_0000 is centre).
    PitchBend {
        /// 32-bit value.
        value: u32,
    },
    /// 32-bit channel pressure.
    ChannelPressure {
        /// 32-bit value.
        value: u32,
    },
    /// 32-bit polyphonic pressure.
    PolyPressure {
        /// Note number 0–127.
        pitch: u8,
        /// 32-bit value.
        value: u32,
    },
    /// Program change with optional bank select.
    Program {
        /// Program 0–127.
        program: u8,
        /// `(msb, lsb)`, each 0–127.
        bank: Option<(u8, u8)>,
    },
    /// System exclusive data (without F0/F7).
    SysEx {
        /// The payload bytes.
        data: Arc<[u8]>,
        /// 8-bit data allowed; otherwise every byte must be < 0x80.
        eight_bit: bool,
    },
    /// A text-type meta event.
    Text {
        /// Which kind of text.
        kind: TextKind,
        /// The text.
        text: String,
    },
    /// A live reference to another sequence.
    Reference {
        /// The referenced sequence.
        seq: SeqId,
        /// Per-use length (defaults to the sequence's length).
        length: Option<Tick>,
        /// How many times the use repeats.
        loop_count: LoopCount,
        /// Transpose in semitones, applied to notes and poly pressure outside
        /// drum lanes.
        transpose: i8,
    },
    /// An audio region on the lane's audio output path.
    AudioRegion {
        /// The media item.
        media: MediaId,
        /// Start within the media, in sample frames.
        source_offset: u64,
        /// Length in sample frames (>= 1).
        length: u64,
        /// Gain in dB, finite, -144..=24.
        gain_db: f32,
        /// Fade in.
        fade_in: Fade,
        /// Fade out.
        fade_out: Fade,
        /// Display name (plan 6a): trimmed, 1..=[`MAX_INFO_BYTES`](crate::document::MAX_INFO_BYTES)
        /// bytes, no control or zero-width characters. Absent in files when
        /// unset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The fade in is a crossfade with the region this one starts inside
        /// (plan 6c).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        crossfade: bool,
    },
    /// A MIDI region: a window `[tick, tick + length)` on the take that
    /// plays the events it owns (their `region` field).
    MidiRegion {
        /// Length in ticks (>= 1).
        length: Tick,
        /// Display name: the audio region name rules. Absent in files when
        /// unset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// How the region repeats; `Count(1)` is off.
        loop_count: LoopCount,
        /// A region Replace made from an "Until next region" loop's passes
        /// (MIDI regions Task 18): how far past its own start it counts
        /// when another such loop takes its end from the other events, as
        /// far as the loop it came from counted (its first pass), so a
        /// Replace never moves another loop's end. `None`: its whole end.
        /// Absent in files when unset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill_cap: Option<Tick>,
        /// The steps it plays. A region with a pattern owns no events.
        /// Absent in files when unset.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<Arc<StepPattern>>,
    },
    /// An automation point: drives `target` to `value` from here (editors
    /// spec §4d); values between points ramp unless the target is stepped.
    Automation {
        /// What it drives.
        target: AutomationTarget,
        /// Normalised value, finite, 0–1.
        value: f64,
        /// How the line moves from this point to the next. Straight is not
        /// written to the file.
        #[serde(default, skip_serializing_if = "SegmentShape::is_straight")]
        shape: SegmentShape,
    },
}

impl EventBody {
    /// An automation point with a straight segment after it.
    pub fn automation(target: AutomationTarget, value: f64) -> EventBody {
        EventBody::automation_shaped(target, value, SegmentShape::Straight)
    }

    /// An automation point with `shape` for the segment after it.
    pub fn automation_shaped(
        target: AutomationTarget,
        value: f64,
        shape: SegmentShape,
    ) -> EventBody {
        EventBody::Automation {
            target,
            value,
            shape,
        }
    }
}

/// Event kinds, for rules and view filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// [`EventBody::Note`].
    Note,
    /// [`EventBody::Cc`].
    Cc,
    /// [`EventBody::PitchBend`].
    PitchBend,
    /// [`EventBody::ChannelPressure`].
    ChannelPressure,
    /// [`EventBody::PolyPressure`].
    PolyPressure,
    /// [`EventBody::Program`].
    Program,
    /// [`EventBody::SysEx`].
    SysEx,
    /// [`EventBody::Text`].
    Text,
    /// [`EventBody::Reference`].
    Reference,
    /// [`EventBody::AudioRegion`].
    AudioRegion,
    /// [`EventBody::Automation`].
    Automation,
    /// [`EventBody::MidiRegion`].
    MidiRegion,
}

impl EventBody {
    /// The kind of this body.
    pub fn kind(&self) -> EventKind {
        match self {
            EventBody::Note { .. } => EventKind::Note,
            EventBody::Cc { .. } => EventKind::Cc,
            EventBody::PitchBend { .. } => EventKind::PitchBend,
            EventBody::ChannelPressure { .. } => EventKind::ChannelPressure,
            EventBody::PolyPressure { .. } => EventKind::PolyPressure,
            EventBody::Program { .. } => EventKind::Program,
            EventBody::SysEx { .. } => EventKind::SysEx,
            EventBody::Text { .. } => EventKind::Text,
            EventBody::Reference { .. } => EventKind::Reference,
            EventBody::AudioRegion { .. } => EventKind::AudioRegion,
            EventBody::Automation { .. } => EventKind::Automation,
            EventBody::MidiRegion { .. } => EventKind::MidiRegion,
        }
    }

    /// A plain note with no attribute or per-note controllers.
    pub fn note(pitch: u8, velocity: u16, duration: Tick) -> EventBody {
        EventBody::Note {
            pitch,
            velocity,
            release_velocity: 0,
            duration,
            attribute: None,
            per_note: Vector::new(),
        }
    }

    /// A reference used once at the sequence's own length.
    pub fn reference(seq: SeqId) -> EventBody {
        EventBody::Reference {
            seq,
            length: None,
            loop_count: LoopCount::Count(1),
            transpose: 0,
        }
    }

    /// A MIDI region of `length` with no name and no loop.
    pub fn midi_region(length: Tick) -> EventBody {
        EventBody::MidiRegion {
            length,
            name: None,
            loop_count: LoopCount::Count(1),
            fill_cap: None,
            pattern: None,
        }
    }

    /// Whether this body is a point: it has no length (everything except
    /// notes, references, audio regions and MIDI regions). A point on the song's end
    /// still plays (`query::flatten`).
    pub fn is_point(&self) -> bool {
        !matches!(
            self,
            EventBody::Note { .. }
                | EventBody::Reference { .. }
                | EventBody::AudioRegion { .. }
                | EventBody::MidiRegion { .. }
        )
    }

    /// Whether this body is routed to a MIDI destination (everything except
    /// references, audio regions, MIDI regions, text meta-events and
    /// automation, which the engine does not route).
    pub fn is_midi(&self) -> bool {
        !matches!(
            self,
            EventBody::Reference { .. }
                | EventBody::AudioRegion { .. }
                | EventBody::Text { .. }
                | EventBody::Automation { .. }
                | EventBody::MidiRegion { .. }
        )
    }
}

/// A MIDI 2.0 note attribute (type and 16-bit data).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteAttribute {
    /// Attribute type (e.g. 3 = pitch 7.9).
    pub kind: u8,
    /// Attribute data.
    pub data: u16,
}

/// A per-note controller value at an offset within the note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerNoteCtl {
    /// Which controller.
    pub kind: PerNoteKind,
    /// Offset from the note start.
    pub offset: Tick,
    /// 32-bit value.
    pub value: u32,
}

impl EventBody {
    /// Drops a note's per-note points at or past its end, where they have
    /// no effect. The values at its start stay, whatever its length.
    pub(crate) fn trim_per_note(&mut self) {
        if let EventBody::Note {
            duration, per_note, ..
        } = self
        {
            let end = (*duration).max(Tick(1));
            if per_note.iter().any(|p| p.offset >= end) {
                per_note.retain(|p| p.offset < end);
            }
        }
    }
}

/// Moves per-note points to `to(offset)`, in time order. Where points of
/// one kind land on the same tick the last of them stays: it is the one
/// heard from there on.
pub(crate) fn map_offsets(points: &mut Vector<PerNoteCtl>, to: impl Fn(Tick) -> Tick) {
    let mut moved: Vec<PerNoteCtl> = points
        .iter()
        .map(|p| PerNoteCtl {
            offset: to(p.offset),
            ..*p
        })
        .collect();
    moved.sort_by_key(|p| p.offset);
    let mut out: Vec<PerNoteCtl> = Vec::with_capacity(moved.len());
    for p in moved {
        let same = out
            .iter_mut()
            .rev()
            .take_while(|o| o.offset == p.offset)
            .find(|o| o.kind == p.kind);
        match same {
            Some(o) => o.value = p.value,
            None => out.push(p),
        }
    }
    *points = out.into_iter().collect();
}

/// Per-note controller kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerNoteKind {
    /// Registered per-note controller number.
    Registered(u8),
    /// Assignable per-note controller number.
    Assignable(u8),
    /// Per-note pitch bend.
    PitchBend,
}

/// Text meta-event kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    /// Generic text.
    Text,
    /// Lyric.
    Lyric,
    /// Cue point.
    Cue,
    /// Marker.
    Marker,
    /// Copyright notice.
    Copyright,
}

/// How a reference or a MIDI region repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopCount {
    /// Play the per-use length this many times (>= 1).
    Count(u32),
    /// A reference: repeat the sequence's own length until the per-use
    /// length is filled. A MIDI region: repeat until the next region.
    Fill,
}

/// A re-editable fade. Its length is in sample frames of the region's
/// media, so a tempo change never changes it (sub-project 5 spec §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fade {
    /// Fade length in frames; a region's fades together are at most its
    /// length.
    pub length_frames: u64,
    /// Curve shape.
    pub shape: FadeShape,
}

impl Default for Fade {
    fn default() -> Self {
        Fade {
            length_frames: 0,
            shape: FadeShape::Linear,
        }
    }
}

/// Fade curve shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FadeShape {
    /// Linear gain.
    Linear,
    /// Equal-power (sine) curve.
    EqualPower,
    /// Exponential curve.
    Exponential,
    /// S-curve.
    SCurve,
}
