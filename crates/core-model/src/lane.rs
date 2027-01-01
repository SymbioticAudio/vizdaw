//! Lanes (untyped tracks), takes and drum layouts.

use crate::arc_map::ArcMap;
use crate::error::ModelError;
use crate::event::Event;
use crate::ids::{DestId, DrumRowId, EventId, LaneId, OutputPathId, TakeId};
use crate::time::Tick;
use im::Vector;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A timeline lane holding MIDI events, audio regions or both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lane {
    /// Lane ID.
    pub id: LaneId,
    /// Display name.
    pub name: String,
    /// Default MIDI destination for the lane's events.
    pub midi_dest: Option<DestId>,
    /// Audio output path for the lane's regions.
    pub audio_out: Option<OutputPathId>,
    /// Lane mute.
    pub mute: bool,
    /// Lane solo (within its sequence).
    pub solo: bool,
    /// Record arm.
    pub arm: bool,
    /// Own length; playback of the lane stops there (events at or after
    /// it do not play, and longer notes and references are cut).
    pub length: Option<Tick>,
    /// Repeat `[0, length)` to fill the sequence.
    pub looped: bool,
    /// Recording may not change the length.
    pub length_locked: bool,
    /// Non-destructive play quantize for notes.
    pub play_quantize: Option<QuantizeSpec>,
    /// Non-destructive time shift.
    pub play_shift: Tick,
    /// Present when this is a drum lane.
    pub drum: Option<DrumLayout>,
    /// Alternate takes; never empty.
    pub takes: Vector<Take>,
    /// The take that plays.
    pub active_take: TakeId,
    /// What the lane records (sub-project 5 spec §4.5): audio from device
    /// input channels or MIDI from a port. `None` records nothing; absent
    /// in files, so lanes without one read and write as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<LaneInput>,
    /// When the lane's input is heard (spec §6.6); `Auto` is absent in
    /// files.
    #[serde(default, skip_serializing_if = "MonitorMode::is_auto")]
    pub monitor: MonitorMode,
    /// The MIDI input effect chain (spec §4.5, §6.8): at most
    /// [`crate::input_fx::MAX_INPUT_FX`] effects, run on live input while
    /// the lane is armed or monitoring. Absent in files when empty (plan
    /// 5g-1).
    #[serde(default, skip_serializing_if = "Vector::is_empty")]
    pub input_fx: Vector<crate::input_fx::InputFx>,
    /// Whether the chain runs on live input or on what plays back; `Input`
    /// is absent in files (format 15).
    #[serde(default, skip_serializing_if = "FxActsOn::is_input")]
    pub acts_on: FxActsOn,
    /// MPE decoding of the lane's MIDI input (plan 5g-2 Rulings 2-4);
    /// absent in files when off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mpe: Option<crate::mpe::MpeConfig>,
    /// Co-Producer made it and the composer has not taken it over (plan
    /// 8b Ruling 1); absent in files when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub co_producer: bool,
    /// Left out of the arrangement; it plays all the same. Never armed by
    /// a command: arming it shows it. Absent in files when not (format 20).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Its content is locked against changes. Absent in files when not
    /// (format 20).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

impl Lane {
    /// A new lane with one empty take.
    pub fn new(id: LaneId, take: TakeId, name: impl Into<String>) -> Lane {
        Lane {
            id,
            name: name.into(),
            midi_dest: None,
            audio_out: None,
            mute: false,
            solo: false,
            arm: false,
            length: None,
            looped: false,
            length_locked: false,
            play_quantize: None,
            play_shift: Tick::ZERO,
            drum: None,
            takes: Vector::unit(Take::new(take, "Take 1")),
            active_take: take,
            input: None,
            monitor: MonitorMode::Auto,
            input_fx: Vector::new(),
            acts_on: FxActsOn::Input,
            mpe: None,
            co_producer: false,
            hidden: false,
            locked: false,
        }
    }

    /// Arms or disarms the lane. A lane that records is seen, so arming a
    /// hidden one shows it.
    pub(crate) fn set_arm(&mut self, arm: bool) {
        self.arm = arm;
        self.hidden &= !arm;
    }

    /// The take that plays, if it exists.
    pub fn active(&self) -> Option<&Take> {
        self.take(self.active_take)
    }

    /// A take by ID.
    pub fn take(&self, id: TakeId) -> Option<&Take> {
        self.takes.iter().find(|t| t.id == id)
    }

    /// Index of a take by ID.
    pub fn take_index(&self, id: TakeId) -> Option<usize> {
        self.takes.iter().position(|t| t.id == id)
    }
}

/// The highest device input channel a lane may name (0-based): a stereo
/// pair's second channel is at most this.
pub const MAX_INPUT_CHANNEL: u16 = 255;
/// The longest MIDI port name a lane input may name, in bytes.
pub const MAX_PORT_NAME: usize = 255;

/// The one rule for a MIDI port name (lane inputs, learn sources, surface
/// ports, injections): not empty, at most [`MAX_PORT_NAME`] bytes, no
/// control characters. True when `name` keeps it.
pub fn check_port_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_PORT_NAME && !name.chars().any(char::is_control)
}

/// The one rule for a track name: trimmed, it is not empty and holds no
/// control or zero-width characters (U+200B to U+200D, U+2060, U+FEFF).
/// Returns the trimmed name when it keeps the rule.
pub fn valid_name(name: &str) -> Option<&str> {
    let n = name.trim();
    let bad =
        |c: char| c.is_control() || matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}');
    (!n.is_empty() && !n.chars().any(bad)).then_some(n)
}

/// The device input channels an audio lane records (spec §4.5), 0-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputChannels {
    /// One channel.
    Mono(u16),
    /// This channel and the next, as left and right.
    Stereo(u16),
}

impl InputChannels {
    /// 1 or 2.
    pub fn count(self) -> u16 {
        match self {
            InputChannels::Mono(_) => 1,
            InputChannels::Stereo(_) => 2,
        }
    }

    /// The first (left) channel.
    pub fn first(self) -> u16 {
        match self {
            InputChannels::Mono(c) | InputChannels::Stereo(c) => c,
        }
    }

    /// The last channel (the right one of a pair), or `None` past
    /// `u16::MAX`.
    pub fn last(self) -> Option<u16> {
        self.first().checked_add(self.count() - 1)
    }
}

/// What a lane records (spec §4.5). A lane records audio only with an
/// `Audio` input and MIDI only with a `Midi` one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum LaneInput {
    /// Audio from device input channels.
    Audio {
        /// Which channels.
        channels: InputChannels,
        /// The external MIDI destination whose audio return this lane
        /// records (spec §4.5, §6.7: Track Synth): its recordings land
        /// earlier by that destination's return latency. Absent in files
        /// when none (plan 5c-2 Ruling 1).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        return_of: Option<DestId>,
    },
    /// MIDI from a port.
    Midi {
        /// The source's name; `None`: every source.
        port: Option<String>,
        /// The MIDI channel 0–15; `None`: every channel.
        channel: Option<u8>,
    },
}

impl LaneInput {
    /// Checks the channels (at most [`MAX_INPUT_CHANNEL`]), the port name
    /// (not empty, at most [`MAX_PORT_NAME`] bytes, no control characters)
    /// and the MIDI channel (0–15).
    pub fn check(&self) -> crate::error::Result<()> {
        match self {
            LaneInput::Audio { channels, .. } => {
                if channels.last().is_none_or(|c| c > MAX_INPUT_CHANNEL) {
                    // The channel out of range: the last one, or the one
                    // past `u16::MAX` (final review T2).
                    let bad = channels
                        .last()
                        .map_or(u32::from(channels.first()) + 1, u32::from);
                    return Err(ModelError::range("input.channels", bad));
                }
            }
            LaneInput::Midi { port, channel } => {
                if let Some(p) = port {
                    if !check_port_name(p) {
                        return Err(ModelError::range("input.port", p.len()));
                    }
                }
                if channel.is_some_and(|c| c > 15) {
                    return Err(ModelError::range("input.channel", channel.unwrap_or(0)));
                }
            }
        }
        Ok(())
    }

    /// True for an audio input.
    pub fn is_audio(&self) -> bool {
        matches!(self, LaneInput::Audio { .. })
    }

    /// The destination whose return an audio input records, if any.
    pub fn return_of(&self) -> Option<DestId> {
        match self {
            LaneInput::Audio { return_of, .. } => *return_of,
            LaneInput::Midi { .. } => None,
        }
    }
}

/// When a lane's input is heard (spec §6.6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorMode {
    /// While the lane is armed and the transport is stopped, or while it
    /// records inside the record range (auto-input).
    #[default]
    Auto,
    /// Always.
    Input,
    /// Never.
    Off,
}

impl MonitorMode {
    /// True for [`MonitorMode::Auto`] (the default, absent in files).
    pub fn is_auto(&self) -> bool {
        *self == MonitorMode::Auto
    }
}

/// What a lane's MIDI effect chain acts on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FxActsOn {
    /// Live input, as it is played or recorded.
    #[default]
    Input,
    /// The notes the lane plays back.
    Playback,
}

impl FxActsOn {
    /// True for [`FxActsOn::Input`] (the default, absent in files).
    pub fn is_input(&self) -> bool {
        *self == FxActsOn::Input
    }
}

/// One version of a lane's content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Take {
    /// Take ID.
    pub id: TakeId,
    /// Display name.
    pub name: String,
    /// Events ordered by `(tick, id)`. Serialized as an array in that order.
    /// Mutate only through `Document` so the event index stays correct.
    #[serde(with = "events_as_array")]
    pub events: ArcMap<(Tick, EventId), Event>,
}

impl Take {
    /// An empty take.
    pub fn new(id: TakeId, name: impl Into<String>) -> Take {
        Take {
            id,
            name: name.into(),
            events: ArcMap::new(),
        }
    }
}

mod events_as_array {
    use super::*;

    pub fn serialize<S: Serializer>(
        m: &ArcMap<(Tick, EventId), Event>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_seq(m.values())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<ArcMap<(Tick, EventId), Event>, D::Error> {
        let v: Vec<Event> = Vec::deserialize(d)?;
        let mut m = ArcMap::new();
        for e in v {
            if m.insert(e.key(), e.clone()).is_some() {
                return Err(serde::de::Error::custom(format!(
                    "duplicate event {}",
                    e.id
                )));
            }
        }
        Ok(m)
    }
}

/// The most offsets a play-quantize groove may have.
pub const MAX_GROOVE: usize = 64;

/// Non-destructive quantize: snap note starts toward a grid, or a groove
/// (a grid whose lines are moved by a repeating list of offsets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuantizeSpec {
    /// Grid size in ticks (> 0).
    pub grid: Tick,
    /// Strength 0–100 percent.
    pub strength: u8,
    /// Groove: grid line `k` (counted from tick 0) moves by
    /// `groove[k % len]` before the strength applies; each offset is
    /// shorter than the grid. Empty: a plain grid (and absent in files,
    /// so projects without a groove read and write as before).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groove: Vec<Tick>,
}

impl QuantizeSpec {
    /// A plain grid.
    pub fn grid(grid: Tick, strength: u8) -> QuantizeSpec {
        QuantizeSpec {
            grid,
            strength,
            groove: Vec::new(),
        }
    }

    /// Swing: every second line of `grid` moves late so that the pair
    /// splits `percent : 100 − percent` (50 is straight, 66 a triplet
    /// feel); `percent` is clamped to 50–75; full strength. Lines are
    /// counted from tick 0 of the lane, not from a loop start: a lane that
    /// loops over an odd number of grid lines swings the other lines on
    /// its next pass (4e Ruling 10, kept; parked T2 M1).
    pub fn swing(grid: Tick, percent: u8) -> QuantizeSpec {
        let p = i64::from(percent.clamp(50, 75));
        let late = grid.0.saturating_mul(2).saturating_mul(p - 50) / 100;
        QuantizeSpec {
            grid,
            strength: 100,
            groove: vec![Tick::ZERO, Tick(late)],
        }
    }

    /// Checks the grid (> 0, within ±2^40 ticks), the strength (≤ 100)
    /// and the groove (at most [`MAX_GROOVE`] offsets, each shorter than
    /// the grid).
    pub fn check(&self) -> crate::error::Result<()> {
        crate::rules::check_positive("play_quantize.grid", self.grid)?;
        crate::rules::check_ticks("play_quantize.grid", self.grid.0)?;
        if self.strength > 100 {
            return Err(ModelError::range("play_quantize.strength", self.strength));
        }
        if self.groove.len() > MAX_GROOVE {
            return Err(ModelError::range("play_quantize.groove", self.groove.len()));
        }
        if let Some(o) = self
            .groove
            .iter()
            .find(|o| o.0.unsigned_abs() >= self.grid.0.unsigned_abs())
        {
            return Err(ModelError::range("play_quantize.groove", o.0));
        }
        Ok(())
    }

    /// Applies the quantize to a tick.
    pub fn apply(&self, t: Tick) -> Tick {
        if self.grid.0 <= 0 {
            return t;
        }
        let g = self.grid.0;
        let k = t.0.saturating_add(g / 2).div_euclid(g);
        let mut target = k.saturating_mul(g);
        if !self.groove.is_empty() {
            let len = i64::try_from(self.groove.len()).unwrap_or(1);
            let i = usize::try_from(k.rem_euclid(len)).unwrap_or(0);
            target = target.saturating_add(self.groove.get(i).map_or(0, |o| o.0));
        }
        let delta =
            (i128::from(target) - i128::from(t.0)) * i128::from(self.strength.min(100)) / 100;
        Tick(t.0.saturating_add(i64::try_from(delta).unwrap_or(0)))
    }
}

/// The rows of a drum lane.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrumLayout {
    /// Rows in display order.
    pub rows: Vector<DrumRow>,
}

/// A drum row: a view over the lane's notes with this pitch and destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrumRow {
    /// Row ID.
    pub id: DrumRowId,
    /// Display name.
    pub name: String,
    /// Note number 0–127.
    pub note: u8,
    /// Destination the row's notes carry as their override (None = lane).
    pub dest: Option<DestId>,
    /// Show velocity in the drum grid.
    pub show_velocity: bool,
}

impl DrumRow {
    /// Whether an event with this pitch and destination override belongs to
    /// the row.
    pub fn matches(&self, pitch: u8, dest: Option<DestId>) -> bool {
        self.note == pitch && self.dest == dest
    }
}
