//! Control surfaces and MIDI learn in the core (plan 5f-1 Tasks 7–8; spec
//! §8.1–§8.3): the process-wide registry of units, their ports,
//! `surfaces.json`, adding and removing units, their connection, the
//! service's registry half, the claims and MIDI learn.
//!
//! - The registry ([`Registry`], behind [`lock`]) holds the units, the bank
//!   groups (Ruling 4), the focused session (Ruling 11), the releases each
//!   session is owed, the port transport (Ruling 10), the 2 s check, the
//!   focused session's [`Mapper`], the learned commands and the waiting
//!   learn.
//! - The input queue ([`input`]) has its own lock and never waits: the MIDI
//!   thread pushes into it.
//! - The claims ([`takes`], Ruling 17) are a `RwLock` the registry rewrites
//!   on every surface, map, learn or focus change; the lanes and note input
//!   only `try_read` them.
//! - Lock order (Global Constraints): `Session.inner` → the registry → the
//!   input queue; the registry also rewrites the claims under its own lock.
//!   The session's half of the service (`Session::service_surfaces`) copies
//!   actions out of the registry, drops it, then applies them under `inner`.

pub(crate) mod ports;

use crate::automation::{SurfaceId, TouchHolder};
use crate::error::VizError;
use crate::events::{AutomationTargetRow, automation_target_row};
use crate::guard::{ffi_guard, lock as lock_mutex};
use core_engine::backend::MidiPortInfo;
use core_engine::input::SourceKey;
use core_engine::ports::{PortMatch, match_port, short_name};
use core_model::automation::AutomationTarget;
use core_model::ids::StripId;
use core_model::learn::{LearnKind, LearnMap, LearnMode, LearnSource};
pub use core_surface::kontrol::is_other_keyboard_port;
use core_surface::learn::{CommandMap, Learner, Mapper};
use core_surface::{Bank, Held, MixerView, Surface, SurfaceAction, SurfaceKind, new_surface};
use ports::Ports;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, TryLockError};
use std::time::{Duration, Instant};

/// The file's name in the support folder (Ruling 9).
const FILE: &str = "surfaces.json";

/// The file format this build reads and writes (Ruling 9).
const VERSION: u32 = 1;

/// The most surfaces (Ruling 4).
const MAX_SURFACES: usize = SurfaceId::COUNT as usize;

/// The most MCU XT units in the group (Ruling 4).
const MAX_EXTENDERS: usize = 3;

/// Positions in the MCU group: 0–3 (Ruling 4).
const POSITIONS: u8 = 4;

/// The longest port name (`core_model::lane::check_port_name`'s).
const MAX_PORT: usize = core_model::lane::MAX_PORT_NAME;

/// How often the ports are looked at again while any surface exists
/// (Ruling 10).
pub const PORT_CHECK: Duration = Duration::from_secs(2);

/// The input queue's bound (Ruling 10).
pub const INPUT_LIMIT: usize = 4096;

/// Feedback goes to a unit at most this often, unless it shows a target
/// another hand moved (Ruling 13).
pub const FEEDBACK_EVERY: Duration = Duration::from_millis(20);

/// The non-meter messages kept per unit for `state.get surfaces`.
const LOG_LIMIT: usize = 64;

/// The problem lines kept (Task 7 review M5).
const PROBLEM_LIMIT: usize = 16;

/// "VizDAW drives one MCU-compatible main unit and up to three extenders".
const GROUP_LIMIT: &str = "VizDAW drives one MCU-compatible main unit and up to three extenders";

/// Learning a command needs an open project (Ruling 11).
const NO_PROJECT: &str = "Open a project to learn MIDI";

/// A unit's type, over the FFI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SurfaceKindRow {
    /// An MCU-compatible main unit.
    Mcu,
    /// An MCU XT-compatible extender.
    McuXt,
    /// A HUI-compatible unit.
    Hui,
    /// A Kontrol S-Series MK3 keyboard's DAW port (plan 5f-4).
    KontrolMk3,
}

impl From<SurfaceKindRow> for SurfaceKind {
    fn from(k: SurfaceKindRow) -> SurfaceKind {
        match k {
            SurfaceKindRow::Mcu => SurfaceKind::Mcu,
            SurfaceKindRow::McuXt => SurfaceKind::McuXt,
            SurfaceKindRow::Hui => SurfaceKind::Hui,
            SurfaceKindRow::KontrolMk3 => SurfaceKind::KontrolMk3,
        }
    }
}

impl From<SurfaceKind> for SurfaceKindRow {
    fn from(k: SurfaceKind) -> SurfaceKindRow {
        match k {
            SurfaceKind::Mcu => SurfaceKindRow::Mcu,
            SurfaceKind::McuXt => SurfaceKindRow::McuXt,
            SurfaceKind::Hui => SurfaceKindRow::Hui,
            SurfaceKind::KontrolMk3 => SurfaceKindRow::KontrolMk3,
        }
    }
}

/// One configured surface (Settings › Surfaces, `state.get surfaces`).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SurfaceRow {
    /// 0–15 (Ruling 4).
    pub id: u32,
    /// The unit's type.
    pub kind: SurfaceKindRow,
    /// The MIDI source it is heard on.
    pub input: String,
    /// The MIDI destination it is sent to.
    pub output: String,
    /// Its place in the MCU bank group (0–3; 0 for a HUI-compatible unit
    /// or a Kontrol S-Series MK3 keyboard, each a bank of its own).
    pub position: u8,
    /// Both ports present.
    pub connected: bool,
    /// Answered (MCU handshake or any valid message; HUI ping).
    pub online: bool,
    /// Malformed or unknown messages so far, and actions that did nothing
    /// (spec §12.2).
    pub ignored: u64,
    /// VizDAW drives it. A keyboard saved on its Main port is not: it is
    /// listed and keeps its ID, but claims, hears and sends nothing.
    pub driven: bool,
}

/// The MIDI ports the surfaces' transport sees.
#[derive(Debug, Clone, PartialEq, Default, uniffi::Record)]
pub struct SurfacePortsRow {
    /// Source names.
    pub sources: Vec<String>,
    /// Destination names.
    pub destinations: Vec<String>,
}

/// What a surface or a learned command asks the app for (Ruling 12).
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum SurfaceEventRow {
    /// A registry command. `programmatic`: caused by `surface.inject` or
    /// `midi.inject` (Ruling 12).
    Command {
        /// The registry ID.
        id: String,
        /// Caused by the control channel: never opens a dialog.
        programmatic: bool,
        /// The host time of the message that asked for it, if it is known.
        host_time_ns: Option<u64>,
    },
    /// Select this strip.
    Select {
        /// Strip ID.
        strip: u64,
    },
    /// Toggle the arm of this strip's input lane.
    Arm {
        /// Strip ID.
        strip: u64,
        /// The strip's output path when it is an AudioPath, else None.
        path: Option<u64>,
    },
    /// The jog wheel turned.
    Jog {
        /// Detents (negative: back).
        detents: i32,
    },
    /// Toggle the document's record count-in (plan 5f-4 Ruling 16).
    CountIn,
    /// A Kontrol's bank moved while the app's mixer shows: scroll it so
    /// this strip is the first one (slice s88 Task 6b).
    ScrollMixer {
        /// Strip ID.
        strip: u64,
    },
}

/// What was last sent to one unit.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SurfaceFeedbackRow {
    /// The surface's ID.
    pub surface: u32,
    /// Hex, the last 64, meters left out.
    pub messages: Vec<String>,
    /// How many meter messages were sent.
    pub meters_sent: u64,
}

/// `state.get surfaces`.
#[derive(Debug, Clone, PartialEq, Default, uniffi::Record)]
pub struct SurfaceStateRow {
    /// The configured surfaces.
    pub surfaces: Vec<SurfaceRow>,
    /// Per surface, what feedback sent (empty without a document).
    pub feedback: Vec<SurfaceFeedbackRow>,
    /// What a waiting learn is for.
    pub learning: Option<String>,
    /// Problem lines: the file, saving, dropped input (Ruling 10).
    pub problems: Vec<String>,
}

/// What a learned control sends (spec §4.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LearnKindRow {
    /// A 7-bit controller (`number`: the CC).
    Cc7,
    /// A 14-bit pair (`number`: the MSB's CC, 0–31).
    Cc14,
    /// Pitch bend (`number` unused, 0).
    PitchBend,
    /// A note (`number`: the note).
    Note,
}

/// How a learned CC's values move the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LearnModeRow {
    /// The value is the position.
    Absolute,
    /// Relative detents, 2's complement.
    Relative2sComplement,
    /// Relative detents around 64.
    RelativeBinOffset,
}

impl From<LearnMode> for LearnModeRow {
    fn from(m: LearnMode) -> LearnModeRow {
        match m {
            LearnMode::Absolute => LearnModeRow::Absolute,
            LearnMode::Relative2sComplement => LearnModeRow::Relative2sComplement,
            LearnMode::RelativeBinOffset => LearnModeRow::RelativeBinOffset,
        }
    }
}

impl From<LearnModeRow> for LearnMode {
    fn from(m: LearnModeRow) -> LearnMode {
        match m {
            LearnModeRow::Absolute => LearnMode::Absolute,
            LearnModeRow::Relative2sComplement => LearnMode::Relative2sComplement,
            LearnModeRow::RelativeBinOffset => LearnMode::RelativeBinOffset,
        }
    }
}

/// A port and what arrives on it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LearnSourceRow {
    /// The MIDI source port's name.
    pub port: String,
    /// The message.
    pub kind: LearnKindRow,
    /// MIDI channel 0–15.
    pub channel: u8,
    /// The CC or note (0 for pitch bend).
    pub number: u8,
}

impl LearnSourceRow {
    /// The model's source, checked (Ruling 6).
    pub(crate) fn source(&self) -> Result<LearnSource, VizError> {
        let (channel, number) = (self.channel, self.number);
        let kind = match self.kind {
            LearnKindRow::Cc7 => LearnKind::Cc7 {
                channel,
                cc: number,
            },
            LearnKindRow::Cc14 => LearnKind::Cc14 {
                channel,
                cc: number,
            },
            LearnKindRow::PitchBend => LearnKind::PitchBend { channel },
            LearnKindRow::Note => LearnKind::Note {
                channel,
                note: number,
            },
        };
        let s = LearnSource {
            port: self.port.clone(),
            kind,
        };
        s.check()?;
        Ok(s)
    }
}

impl From<&LearnSource> for LearnSourceRow {
    fn from(s: &LearnSource) -> LearnSourceRow {
        let (kind, channel, number) = match s.kind {
            LearnKind::Cc7 { channel, cc } => (LearnKindRow::Cc7, channel, cc),
            LearnKind::Cc14 { channel, cc } => (LearnKindRow::Cc14, channel, cc),
            LearnKind::PitchBend { channel } => (LearnKindRow::PitchBend, channel, 0),
            LearnKind::Note { channel, note } => (LearnKindRow::Note, channel, note),
        };
        LearnSourceRow {
            port: s.port.clone(),
            kind,
            channel,
            number,
        }
    }
}

/// One learned control of the project (MIDI Learn Maps sheet).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LearnMapRow {
    /// Where its messages come from.
    pub source: LearnSourceRow,
    /// "Knobs · CC 7 ch 1".
    pub text: String,
    /// What it drives.
    pub target: AutomationTargetRow,
    /// The target no longer exists: the map does nothing ("(missing)").
    pub missing: bool,
    /// How its values move the target.
    pub mode: LearnModeRow,
    /// Ruling 18: pick-up on.
    pub pickup: bool,
    /// Whether the map's kind and mode use pick-up.
    pub picks_up: bool,
}

impl From<(&LearnMap, bool)> for LearnMapRow {
    fn from((m, missing): (&LearnMap, bool)) -> LearnMapRow {
        LearnMapRow {
            source: (&m.source).into(),
            text: m.source.describe(),
            target: automation_target_row(m.target),
            missing,
            mode: m.mode.into(),
            pickup: m.pickup,
            picks_up: m.picks_up(),
        }
    }
}

/// One learned command (app preferences, `surfaces.json`).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CommandMapRow {
    /// Where its messages come from.
    pub source: LearnSourceRow,
    /// "Pads · Note C2 ch 10".
    pub text: String,
    /// The registry ID it runs.
    pub command: String,
}

/// What a learn is for.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LearnForRow {
    /// An automatable control of the project.
    Target {
        /// The target.
        target: AutomationTargetRow,
    },
    /// A key-bindable registry command.
    Command {
        /// The registry ID.
        id: String,
    },
}

/// The learn's state.
#[derive(Debug, Clone, PartialEq, Default, uniffi::Record)]
pub struct LearnStateRow {
    /// What a waiting learn is for.
    pub waiting: Option<String>,
    /// What the last learn learnt.
    pub last: Option<String>,
}

/// A bank group (Ruling 4): the MCU group, or one HUI unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Group {
    /// Every MCU and MCU XT unit.
    Mcu,
    /// One HUI-compatible unit.
    Hui(SurfaceId),
    /// One Kontrol S-Series MK3 keyboard (plan 5f-4 Ruling 2).
    Kontrol(SurfaceId),
}

/// A release a session is owed (Ruling 11): whose hand, the target, and
/// whether it was an idle hold, released at its last value's time, rather
/// than a touch, released now (final review T8 m6).
pub(crate) type Owed = (TouchHolder, AutomationTarget, bool);

/// One configured unit.
struct Unit {
    id: SurfaceId,
    kind: SurfaceKind,
    input: String,
    output: String,
    position: u8,
    /// Both ports were present at the last check.
    connected: bool,
    surface: Box<dyn Surface>,
    /// Actions of this unit that did nothing (a vanished target, a Busy
    /// first value, a skip while recording), counted in `ignored`.
    refused: u64,
    /// The last non-meter messages sent, in hex.
    log: VecDeque<String>,
    /// Meter messages sent.
    meters_sent: u64,
    /// When feedback last went to it.
    fed: Option<Instant>,
    /// Not driven: a keyboard saved on its Main port (slice s88 Task 2,
    /// owner). It keeps its ID and ports and is saved as written, but its
    /// input is not claimed, it is routed nothing, greeted never and never
    /// due feedback, so the keyboard's keys reach the tracks.
    disabled: bool,
}

impl Unit {
    fn new(id: SurfaceId, kind: SurfaceKind, input: String, output: String, position: u8) -> Unit {
        Unit {
            id,
            kind,
            input,
            output,
            position,
            connected: false,
            surface: new_surface(kind),
            refused: 0,
            log: VecDeque::new(),
            meters_sent: 0,
            fed: None,
            disabled: false,
        }
    }

    fn row(&self) -> SurfaceRow {
        SurfaceRow {
            id: self.id.get(),
            kind: self.kind.into(),
            input: self.input.clone(),
            output: self.output.clone(),
            position: self.position,
            connected: self.connected,
            online: self.surface.online(),
            ignored: self.surface.ignored().saturating_add(self.refused),
            driven: !self.disabled,
        }
    }

    fn feedback_row(&self) -> SurfaceFeedbackRow {
        SurfaceFeedbackRow {
            surface: self.id.get(),
            messages: self.log.iter().cloned().collect(),
            meters_sent: self.meters_sent,
        }
    }

    fn group(&self) -> Group {
        match self.kind {
            SurfaceKind::Mcu | SurfaceKind::McuXt => Group::Mcu,
            SurfaceKind::Hui => Group::Hui(self.id),
            SurfaceKind::KontrolMk3 => Group::Kontrol(self.id),
        }
    }

    /// Notes a message sent: meters are counted, the rest kept in hex.
    fn sent(&mut self, m: &[u8]) {
        // MCU meters are channel pressure, HUI's polyphonic pressure.
        if m.first().is_some_and(|b| matches!(b & 0xF0, 0xD0 | 0xA0))
            || core_surface::kontrol::is_meter(m)
        {
            self.meters_sent = self.meters_sent.saturating_add(1);
            return;
        }
        if self.log.len() >= LOG_LIMIT {
            self.log.pop_front();
        }
        self.log.push_back(core_surface::midi::hex(m));
    }
}

/// One surface in `surfaces.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: u32,
    kind: SurfaceKind,
    input: String,
    output: String,
    position: u8,
}

/// An entry of a kind this build does not know, kept verbatim (controller
/// ruling K-0, pre-flight C1; Ruling 9). A known entry that shares a port
/// with one is kept the same way (fold check M-6). Not driven, not listed.
struct Kept {
    id: SurfaceId,
    /// The kind as written (named in its problem line).
    #[allow(dead_code)]
    kind: String,
    /// Its `input` and `output`, when it has them.
    ports: Vec<String>,
    /// The entry as written.
    raw: serde_json::Value,
    /// The line each load adds for it.
    problem: String,
    /// A known entry kept for a shared port (M-6): its kind and position,
    /// which still hold its group slot (review I1).
    known: Option<(SurfaceKind, u8)>,
}

/// One learned command in `surfaces.json` (Ruling 9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CommandEntry {
    /// Where its messages come from.
    pub source: LearnSource,
    /// How its values are read.
    #[serde(default)]
    pub mode: LearnMode,
    /// The registry ID it runs.
    pub command: String,
}

/// `surfaces.json` (Ruling 9).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SurfacesFile {
    version: u32,
    /// Each entry as written: a known kind is read as an [`Entry`], any
    /// other kind is kept verbatim (plan 5f-4, controller ruling K-0).
    #[serde(default)]
    surfaces: Vec<serde_json::Value>,
    #[serde(default)]
    commands: Vec<CommandEntry>,
}

/// What a learn is for (Ruling 7).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LearnFor {
    /// A project's control.
    Target(AutomationTarget),
    /// A registry command.
    Command(String),
}

/// The waiting learn: the session that asked, what for, and its detector.
struct Learning {
    session: u64,
    what: LearnFor,
    /// What `learn_state` shows.
    text: String,
    learner: Learner,
}

/// A target learn the asking session decided (Ruling 7): it executes
/// `SetLearn` itself.
pub(crate) struct Learnt {
    /// The control.
    pub source: LearnSource,
    /// Its detected mode.
    pub mode: LearnMode,
    /// What it drives.
    pub target: AutomationTarget,
}

/// One action for the session to apply, copied out of the registry.
#[derive(Debug, Clone)]
pub(crate) struct Act {
    /// Whose hand: the unit's or learn's.
    pub holder: TouchHolder,
    /// The unit it came from (for its `ignored`), `None` for learn.
    pub unit: Option<SurfaceId>,
    /// The input message (or tick) it came from: one refusal per message.
    pub tag: u64,
    /// The action.
    pub action: SurfaceAction,
    /// The message's host time (`None`: now).
    pub host_ns: Option<u64>,
    /// Caused by `surface.inject` or `midi.inject` (Ruling 12).
    pub programmatic: bool,
}

/// Where a unit's actions came from: their input message (or tick).
#[derive(Debug, Clone, Copy)]
struct Origin {
    /// One refusal is counted per tag.
    tag: u64,
    /// The message's host time (`None`: now).
    host_ns: Option<u64>,
    /// Caused by `surface.inject` or `midi.inject`.
    programmatic: bool,
}

/// A target a hand moved in this pass, for the partners' feedback.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Moved {
    /// The hand.
    pub holder: TouchHolder,
    /// The target.
    pub target: AutomationTarget,
    /// The strip it belongs to.
    pub strip: Option<StripId>,
}

/// Which units are due feedback this pass (Ruling 13).
pub(crate) struct Due {
    /// The due units and the first strip each shows.
    units: Vec<(SurfaceId, usize)>,
    /// The strip indices the due units show (heard values needed).
    pub visible: BTreeSet<usize>,
    /// A due main MCU in Plug-in shows the plugin's parameters.
    pub plugin: bool,
    /// A due Kontrol in Plug-in mode shows the plug-in page (plan 5f-4 Ruling 9).
    pub page: bool,
    /// The learn maps' feedback is due.
    mapper: bool,
}

/// The claims (Ruling 17): what surfaces and learn take out of the lanes.
#[derive(Default)]
struct Claims {
    /// The port keys of configured surfaces' inputs.
    inputs: BTreeSet<u32>,
    /// Their names (for [`input`]).
    names: BTreeSet<String>,
    /// A learn waits: every channel message of other ports is taken.
    learning: bool,
    /// The ports of the command maps and the focused session's maps, by key.
    keys: BTreeMap<u32, String>,
    /// Those maps, for `Mapper::takes`.
    mapper: Mapper,
    /// A session is focused: only then is input queued (final review I1).
    focused: bool,
    /// Every open session's maps, by session, with their ports by key:
    /// the engine holder's take its learned messages out of its own lanes
    /// even while it is not focused (ruling F-1; they do not drive then).
    sessions: BTreeMap<u64, (BTreeMap<u32, String>, Mapper)>,
}

impl Claims {
    /// Whether `bytes` from the port with key `key` are taken.
    fn takes(&self, key: SourceKey, bytes: &[u8]) -> bool {
        // Also by a short name several ports have: what is saved so drives
        // nothing, but its messages stay out of the lanes, as they did when
        // ports went by their short names.
        let keys = || {
            let short = key.short.into_iter().chain(key.shared);
            std::iter::once(key.port).chain(short)
        };
        if keys().any(|k| self.inputs.contains(&k)) {
            return true;
        }
        if self.learning && learnable_message(bytes) {
            return true;
        }
        let learned = |ports: &BTreeMap<u32, String>, m: &Mapper| {
            keys()
                .filter_map(|k| ports.get(&k))
                .any(|name| m.takes(name, bytes))
        };
        if learned(&self.keys, &self.mapper) {
            return true;
        }
        // The lanes that hear input are the engine holder's: its own maps
        // keep their messages out of them, focused or not (ruling F-1).
        self.sessions
            .get(&crate::host::holder_now())
            .is_some_and(|(ports, m)| learned(ports, m))
    }

    /// Whether a surface, a learn or a map listens to `port`, by either of
    /// its names: never while
    /// no session is focused, since nothing routes the queue then and a
    /// backlog would replay into the next project (final review I1).
    fn listens(&self, port: &str, short: Option<&str>) -> bool {
        let mut names = std::iter::once(port).chain(short);
        self.focused
            && (self.learning || names.any(|p| self.names.contains(p) || self.mapper.listens(p)))
    }
}

/// One whole channel message a learn takes: a CC, a pitch bend or a note
/// on (Ruling 17). Not a note-off: the learner ignores it, and taking it
/// would hang a note played thru (final review T8 m8).
fn learnable_message(bytes: &[u8]) -> bool {
    match *bytes {
        [s, d1, d2] if d1 < 0x80 && d2 < 0x80 => match s & 0xF0 {
            0x90 => d2 > 0,
            0xB0 | 0xE0 => true,
            _ => false,
        },
        _ => false,
    }
}

/// The claims. A rewrite builds the new set first and only swaps the
/// `Arc` under the write lock, which is held for that swap alone; readers
/// clone the `Arc` under `try_read` (final review T8 m1).
static CLAIMS: LazyLock<RwLock<Arc<Claims>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Claims::default())));

/// How often a reader tries the claims' lock before giving up.
const CLAIMS_TRIES: usize = 3;

/// The claims now, or `None` while a swap holds the lock through every
/// try (never waits).
fn claims() -> Option<Arc<Claims>> {
    for _ in 0..CLAIMS_TRIES {
        match CLAIMS.try_read() {
            Ok(c) => return Some(Arc::clone(&c)),
            Err(TryLockError::Poisoned(p)) => return Some(Arc::clone(&p.into_inner())),
            Err(TryLockError::WouldBlock) => std::hint::spin_loop(),
        }
    }
    None
}

/// The set the last swap replaced, kept until the next one (final
/// re-review N-a): a reader on the MIDI thread that still holds a clone
/// then only lets go of a count, and the set is freed here, by the thread
/// that publishes.
static RETIRED: Mutex<Option<Arc<Claims>>> = Mutex::new(None);

/// Serializes the lib tests that set the process's claims or use its
/// input queue. A `Session` does both (`focus`, `close`, `idle`), so a lib
/// test that makes one holds it too: a session closed in another test
/// while a queue test ran replaced its claims and failed it at random.
#[cfg(test)]
pub(crate) static CLAIMS_TESTS: Mutex<()> = Mutex::new(());

/// Swaps in `claims`; the set it replaces is retired, and the one retired
/// before is dropped, after the lock is released.
fn set_claims(claims: Claims) {
    let new = Arc::new(claims);
    let old = {
        let mut g = CLAIMS.write().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *g, new)
    };
    let gone = lock_mutex(&RETIRED).replace(old);
    drop(gone);
}

/// The process-wide surfaces state (`surfaces::lock()`).
pub(crate) struct Registry {
    /// The units, by ID.
    units: Vec<Unit>,
    /// The bank groups and their offsets (Ruling 4).
    banks: BTreeMap<Group, Bank>,
    /// The session the surfaces drive (Ruling 11).
    focus: Option<u64>,
    /// Releases each session is owed (Ruling 11).
    owed: BTreeMap<u64, Vec<Owed>>,
    /// The transport, made on the first surface, learn, learned command
    /// or learned control (Ruling 10).
    ports: Option<Box<dyn Ports>>,
    /// When the ports were last refreshed.
    checked: Option<Instant>,
    /// The learned commands of `surfaces.json`.
    commands: Vec<CommandEntry>,
    /// Problem lines for `state.get surfaces` (the last 16).
    problems: Vec<String>,
    /// `surfaces.json` was read (or found missing): saving cannot lose a
    /// file not yet read (Task 7 review M4).
    loaded: bool,
    /// Entries of kinds this build does not know, kept as written.
    kept: Vec<Kept>,
    /// The app is quitting: the units have been let go of and nothing more
    /// is sent (after `goodbye_all`).
    quit: bool,
    /// The focused session's maps and the command maps, driving targets.
    mapper: Mapper,
    /// The focused session's maps as `mapper` has them.
    maps: Vec<LearnMap>,
    /// When the maps' feedback last went out.
    mapper_fed: Option<Instant>,
    /// The waiting learn.
    learn: Option<Learning>,
    /// A decided target learn's control and the session it is for: claimed
    /// until that session's maps have it, or the learn fails (final review
    /// N4: the tail of the turn stays out of the lanes).
    claimed: Option<(u64, LearnSource)>,
    /// Every open session's maps, as its document has them (ruling F-1):
    /// claimed for the engine holder, driving only for the focused one.
    session_maps: BTreeMap<u64, Vec<LearnMap>>,
    /// What the last learn learnt.
    last: Option<String>,
    /// Input messages routed so far (tags for [`Act`]).
    tags: u64,
    /// The focused session's shown mixer sets the Kontrol banks (set by
    /// `follow_mixer`'s `Some`, cleared by its `None`): only then do the
    /// keyboard's own bank moves ask the mixer to scroll (slice s88 Task 6b).
    following: bool,
    /// The offsets Kontrol groups moved to by their own Bank and Channel
    /// actions while `following`, for the session to ask the mixer to
    /// scroll there (not a `SurfaceAction`: the codecs' API stays).
    scrolls: Vec<usize>,
}

impl Registry {
    fn new() -> Registry {
        Registry {
            units: Vec::new(),
            banks: BTreeMap::new(),
            focus: None,
            owed: BTreeMap::new(),
            ports: None,
            checked: None,
            commands: Vec::new(),
            problems: Vec::new(),
            loaded: false,
            kept: Vec::new(),
            quit: false,
            mapper: Mapper::default(),
            maps: Vec::new(),
            mapper_fed: None,
            learn: None,
            claimed: None,
            session_maps: BTreeMap::new(),
            last: None,
            tags: 0,
            following: false,
            scrolls: Vec::new(),
        }
    }

    /// The transport, made now if there is none.
    fn ports(&mut self) -> &mut dyn Ports {
        self.ports.get_or_insert_with(new_ports).as_mut()
    }

    /// Every port name the units use.
    fn names(&self) -> BTreeSet<String> {
        self.units
            .iter()
            .flat_map(|u| [u.input.clone(), u.output.clone()])
            .collect()
    }

    /// A problem line, kept with the last [`PROBLEM_LIMIT`] (a repeat of the
    /// last one is not added again).
    fn problem(&mut self, line: String) {
        if self.problems.last() == Some(&line) {
            return;
        }
        self.problems.push(line);
        if self.problems.len() > PROBLEM_LIMIT {
            self.problems.remove(0);
        }
    }

    /// Drops unit `id`'s problem lines (final review I2): it was removed, or
    /// it came online, so they no longer say anything true.
    fn forget_problems(&mut self, id: u32) {
        let prefix = format!("surface {id}: ");
        self.problems.retain(|l| !l.starts_with(&prefix));
    }

    /// Refreshes the transport, stamps the 2 s timer, then checks every unit.
    fn refresh_and_check(&mut self, now: Instant) {
        if self.quit {
            return;
        }
        let names = self.names();
        let ports = self.ports();
        ports.want(&names);
        ports.refresh();
        self.checked = Some(now);
        self.check();
    }

    /// Marks each unit connected or not from the transport's lists: a unit
    /// that lost a port releases what it holds; one that got both back is
    /// refreshed and greeted.
    fn check(&mut self) {
        if self.quit {
            return;
        }
        let ports = self.ports();
        let sources = ports.sources();
        let dests = ports.destinations();
        for i in 0..self.units.len() {
            let Some(u) = self.units.get(i) else { continue };
            let present = match_port(&u.input, &sources).index().is_some()
                && match_port(&u.output, &dests).index().is_some();
            match (u.connected, present) {
                (true, false) => self.disconnect(i),
                (false, true) => self.connect(i),
                _ => {}
            }
        }
    }

    /// Unit `i`'s ports are present: a full refresh and its `hello()`.
    fn connect(&mut self, i: usize) {
        let Some(u) = self.units.get_mut(i) else {
            return;
        };
        u.connected = true;
        if u.disabled {
            return;
        }
        u.surface.refresh();
        let hello = u.surface.hello();
        self.send(i, &hello);
    }

    /// Sends `messages` to unit `i`; a failed send disconnects it at once.
    fn send(&mut self, i: usize, messages: &[Vec<u8>]) -> bool {
        if self.quit {
            return true;
        }
        let Some(out) = self.units.get(i).map(|u| u.output.clone()) else {
            return false;
        };
        for m in messages {
            if !self.ports().send(&out, m) {
                self.disconnect(i);
                return false;
            }
            if let Some(u) = self.units.get_mut(i) {
                u.sent(m);
            }
        }
        true
    }

    /// Unit `i` lost a port: what it holds is owed to the focused session
    /// (which holds its touches), and it reads Disconnected.
    fn disconnect(&mut self, i: usize) {
        let Some(u) = self.units.get_mut(i) else {
            return;
        };
        if !u.connected {
            return;
        }
        u.connected = false;
        let id = u.id;
        let held = u.surface.release_all();
        self.owe(TouchHolder::Surface(id), held);
    }

    /// Records the releases of what `holder` held for the focused session
    /// (none focused: nobody holds them).
    fn owe(&mut self, holder: TouchHolder, held: Held) {
        if held.is_empty() {
            return;
        }
        if let Some(f) = self.focus {
            let touched = held.touched.into_iter().map(|t| (holder, t, false));
            let idle = held.idle.into_iter().map(|t| (holder, t, true));
            self.owed.entry(f).or_default().extend(touched.chain(idle));
        }
    }

    /// Recomputes the bank groups from the units, keeping their offsets.
    fn rebank(&mut self) {
        let mut groups: BTreeMap<Group, usize> = BTreeMap::new();
        for u in &self.units {
            *groups.entry(u.group()).or_default() += 1;
        }
        self.banks.retain(|g, _| groups.contains_key(g));
        for (g, n) in groups {
            self.banks.entry(g).or_default().units = n;
        }
    }

    /// The first strip unit `i` shows: its group's offset plus 8 per unit
    /// before it in position order (Ruling 4).
    fn first(&self, i: usize) -> usize {
        let Some(u) = self.units.get(i) else {
            return 0;
        };
        let g = u.group();
        let rank = self
            .units
            .iter()
            .filter(|o| o.group() == g && o.position < u.position)
            .count();
        self.banks.get(&g).map_or(0, |b| b.first(rank))
    }

    /// Every Kontrol group's offset goes to `first`, clamped to `strips`
    /// (slice s88 Task 5); the units of a group that moved get a full
    /// refresh. The MCU and HUI groups keep their banks.
    fn follow(&mut self, first: usize, strips: usize) {
        let mut moved = BTreeSet::new();
        for (g, b) in &mut self.banks {
            if !matches!(g, Group::Kontrol(_)) {
                continue;
            }
            let was = b.offset;
            b.offset = first;
            b.clamp(strips);
            if b.offset != was {
                moved.insert(*g);
            }
        }
        for u in &mut self.units {
            if moved.contains(&u.group()) {
                u.surface.refresh();
            }
        }
    }

    /// Clamps every group's offset to the strips there are (pre-flight
    /// M20: after a mixer change).
    fn clamp(&mut self, strips: usize) {
        for b in self.banks.values_mut() {
            b.clamp(strips);
        }
    }

    /// The lowest free ID (Ruling 4).
    fn free_id(&self) -> Option<SurfaceId> {
        (0..u32::from(SurfaceId::COUNT))
            .filter_map(SurfaceId::new)
            .find(|id| {
                self.units.iter().all(|u| u.id != *id) && self.kept.iter().all(|k| k.id != *id)
            })
    }

    /// Reads `path` once (Task 7 review M4), before anything is saved: a
    /// save before the load would replace the user's file.
    fn ensure_loaded_from(&mut self, path: &Path, now: Instant) {
        if self.loaded {
            return;
        }
        self.load_from(path, now);
    }

    /// Reads `path` (Ruling 9) into the registry, replacing the units and
    /// commands; a bad file is kept aside.
    fn load_from(&mut self, path: &Path, now: Instant) {
        let loaded = match std::fs::read_to_string(path) {
            Ok(text) => Some(parse_file(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                // The file may be fine (a transient EACCES or EIO): left
                // where it is and unloaded, so no save replaces it and the
                // next load tries again (final review N5).
                self.loaded = false;
                self.problem(format!("{FILE} could not be read now: {e}"));
                return;
            }
        };
        self.clear();
        self.commands.clear();
        self.kept.clear();
        self.loaded = true;
        match loaded {
            None => {}
            Some(Ok((units, kept, commands))) => {
                self.units = units;
                for k in &kept {
                    self.problem(k.problem.clone());
                }
                self.kept = kept;
                self.commands = commands;
            }
            Some(Err(why)) => {
                let bad = bad_file(path);
                let kept = match std::fs::rename(path, &bad) {
                    Ok(()) => format!("kept aside as {FILE}.bad"),
                    Err(e) => format!("could not be kept aside ({e})"),
                };
                self.problem(format!(
                    "{FILE} could not be read and was {kept}; VizDAW starts with no surfaces: {why}"
                ));
            }
        }
        self.rebank();
        self.reset_mapper_commands();
        self.publish();
        // A learned command with no surface is heard from launch.
        if self.hears_something() {
            self.refresh_and_check(now);
        }
    }

    /// Adds a unit (Ruling 4's checks), refreshes the ports and greets it
    /// if connected. The caller saves.
    fn add(
        &mut self,
        kind: SurfaceKind,
        input: String,
        output: String,
        position: Option<u8>,
        now: Instant,
    ) -> Result<SurfaceId, VizError> {
        let position = check_unit(&self.units, &self.kept, kind, &input, &output, position)?;
        self.check_other_names(&input, &output)?;
        let id = self
            .free_id()
            .ok_or_else(|| crate::events::bad("VizDAW drives at most 16 surfaces"))?;
        self.units
            .push(Unit::new(id, kind, input, output, position));
        self.units.sort_by_key(|u| u.id);
        self.rebank();
        self.refresh_and_check(now);
        Ok(id)
    }

    /// `check_unit`'s refusal of a port in use, for one a unit has saved by
    /// its other name.
    fn check_other_names(&self, input: &str, output: &str) -> Result<(), VizError> {
        let Some(ports) = self.ports.as_ref() else {
            return Ok(());
        };
        let same = |a: &str, b: &str, ports: &[MidiPortInfo]| {
            let at = match_port(a, ports).index();
            at.is_some() && at == match_port(b, ports).index()
        };
        let (sources, dests) = (ports.sources(), ports.destinations());
        for u in &self.units {
            let used = if same(&u.input, input, &sources) {
                input
            } else if same(&u.output, output, &dests) {
                output
            } else {
                continue;
            };
            return Err(crate::events::bad(&format!(
                "“{used}” is used by surface {}",
                u.id.get()
            )));
        }
        Ok(())
    }

    /// Removes unit `id`: what it holds is owed to the focused session. The
    /// caller saves.
    fn remove(&mut self, id: u32) -> Result<(), VizError> {
        let i = self
            .units
            .iter()
            .position(|u| u.id.get() == id)
            .ok_or_else(|| crate::events::bad(&format!("there is no surface {id}")))?;
        // Its holds are answered first; then it is told it is let go of,
        // while it is still there (plan 5f-4 Ruling 4, pre-flight I1): the
        // goodbye neither forgets nor answers holds.
        let mut bye = Vec::new();
        if let Some(u) = self.units.get_mut(i) {
            let online = u.surface.online();
            let held = u.surface.release_all();
            if u.connected && online {
                bye = u.surface.goodbye();
            }
            let id = u.id;
            self.owe(TouchHolder::Surface(id), held);
        }
        self.send(i, &bye);
        self.units.remove(i);
        self.forget_problems(id);
        self.rebank();
        Ok(())
    }

    /// Forgets every unit (each owes what it holds).
    fn clear(&mut self) {
        for mut u in std::mem::take(&mut self.units) {
            let held = u.surface.release_all();
            self.owe(TouchHolder::Surface(u.id), held);
        }
        self.rebank();
    }

    /// The file as it stands now.
    fn file(&self) -> SurfacesFile {
        let mut entries: Vec<(u32, serde_json::Value)> = self
            .units
            .iter()
            .map(|u| {
                let entry = Entry {
                    id: u.id.get(),
                    kind: u.kind,
                    input: u.input.clone(),
                    output: u.output.clone(),
                    position: u.position,
                };
                (
                    u.id.get(),
                    serde_json::to_value(entry).unwrap_or(serde_json::Value::Null),
                )
            })
            .chain(self.kept.iter().map(|k| (k.id.get(), k.raw.clone())))
            .collect();
        entries.sort_by_key(|(id, _)| *id);
        SurfacesFile {
            version: VERSION,
            surfaces: entries.into_iter().map(|(_, v)| v).collect(),
            commands: self.commands.clone(),
        }
    }

    /// Writes `surfaces.json` (atomically, fsynced; Task 7 review M2); a
    /// failure becomes a problem line.
    fn save(&mut self) {
        if let Err(e) = write_file(&support_file(), &self.file()) {
            self.problem(format!("Could not save the surfaces ({FILE}): {e}"));
        }
    }

    /// The command maps as the mapper takes them.
    fn command_maps(&self) -> Vec<CommandMap> {
        self.commands
            .iter()
            .map(|c| CommandMap {
                source: c.source.clone(),
                command: c.command.clone(),
            })
            .collect()
    }

    /// Gives the mapper the command maps now (the maps stay).
    fn reset_mapper_commands(&mut self) {
        let cmds = self.command_maps();
        self.mapper.set(self.maps.clone(), cmds);
    }

    /// Rewrites the claims (Ruling 17) from the units, the waiting learn,
    /// the command maps and the focused session's maps.
    fn publish(&self) {
        let names: BTreeSet<String> = self
            .units
            .iter()
            .filter(|u| !u.disabled)
            .map(|u| u.input.clone())
            .collect();
        let maps = if self.focus.is_some() {
            self.maps.clone()
        } else {
            Vec::new()
        };
        let keys: BTreeMap<u32, String> = maps
            .iter()
            .map(|m| &m.source.port)
            .chain(self.commands.iter().map(|c| &c.source.port))
            .map(|p| (core_engine::input::port_key(p), p.clone()))
            .collect();
        // A decided learn's control, for the session that is focused: a
        // command map with no command, as only `takes` reads this mapper.
        let claimed = self
            .claimed
            .as_ref()
            .filter(|(s, _)| self.focus == Some(*s))
            .map(|(_, source)| CommandMap {
                source: source.clone(),
                command: String::new(),
            });
        let mut keys = keys;
        if let Some(c) = &claimed {
            keys.insert(
                core_engine::input::port_key(&c.source.port),
                c.source.port.clone(),
            );
        }
        let mut cmds = self.command_maps();
        cmds.extend(claimed);
        let mut mapper = Mapper::default();
        mapper.set(maps, cmds);
        let claims = Claims {
            inputs: names
                .iter()
                .map(|n| core_engine::input::port_key(n))
                .collect(),
            names,
            learning: self.learn.is_some(),
            keys,
            mapper,
            focused: self.focus.is_some(),
            sessions: self
                .session_maps
                .iter()
                .filter(|(_, maps)| !maps.is_empty())
                .map(|(id, maps)| {
                    let keys = maps
                        .iter()
                        .map(|m| {
                            (
                                core_engine::input::port_key(&m.source.port),
                                m.source.port.clone(),
                            )
                        })
                        .collect();
                    let mut m = Mapper::default();
                    m.set(maps.clone(), Vec::new());
                    (*id, (keys, m))
                })
                .collect(),
        };
        set_claims(claims);
    }

    /// Whether anything listens to MIDI ports: a driven unit, a learned
    /// command, the focused session's maps or any open session's (the
    /// engine holder's are claimed while it is not focused, ruling F-1).
    /// The transport is made and refreshed only then. A unit that is not
    /// driven (slice s88 Task 2) hears nothing: its row says "Not driven"
    /// whatever its ports.
    fn hears_something(&self) -> bool {
        self.units.iter().any(|u| !u.disabled)
            || !self.commands.is_empty()
            || !self.maps.is_empty()
            || self.session_maps.values().any(|m| !m.is_empty())
    }

    /// The 2 s port check (Ruling 10), while anything listens
    /// ([`Registry::hears_something`]): learned commands and controls with
    /// no surface hear ports plugged in later too.
    fn service(&mut self, now: Instant) {
        if !self.hears_something() {
            return;
        }
        let due = self
            .checked
            .is_none_or(|c| now.saturating_duration_since(c) >= PORT_CHECK);
        if due {
            self.refresh_and_check(now);
        }
    }

    /// Focus moves to `id` with its document's `maps` (Ruling 11): the old
    /// session is owed every unit's holds and the mapper's (the units stay
    /// online; final review T8 m2); the units get a full refresh from the
    /// new one, due at once. True when the focus moved.
    fn focus(&mut self, id: u64, maps: Vec<LearnMap>) -> bool {
        self.session_maps.insert(id, maps.clone());
        if self.focus == Some(id) {
            self.set_maps(maps);
            return false;
        }
        for i in 0..self.units.len() {
            let Some(u) = self.units.get_mut(i) else {
                continue;
            };
            let held = u.surface.release_holds();
            u.surface.refresh();
            // Due at once: the new project's strips replace the old ones
            // before any input is routed (final review N1).
            u.fed = None;
            let holder = TouchHolder::Surface(u.id);
            self.owe(holder, held);
        }
        // The mapper holds only idle holds (a learned control has no touch).
        let mut learnt = Held::default();
        for a in self.mapper.release_all() {
            match a {
                SurfaceAction::IdleRelease(t, _) => learnt.idle.push(t),
                SurfaceAction::Gesture(t, _) => learnt.touched.push(t),
                _ => {}
            }
        }
        self.owe(TouchHolder::Learn, learnt);
        self.focus = Some(id);
        self.mapper = Mapper::default();
        self.maps = maps.clone();
        self.mapper.set(maps, self.command_maps());
        self.mapper_fed = None;
        self.publish();
        true
    }

    /// The focused session's maps are `maps` now (a learn, undo, redo,
    /// revert or open; Ruling 17): the mapper keeps the state of unchanged
    /// maps, and queues the releases of targets no map drives (Ruling
    /// T5-1); the claims are rewritten.
    fn set_maps(&mut self, maps: Vec<LearnMap>) {
        if self.focus.is_some_and(|f| self.took_claimed(f, &maps)) {
            self.publish();
        }
        if self.maps == maps {
            return;
        }
        self.maps = maps.clone();
        let cmds = self.command_maps();
        self.mapper.set(maps, cmds);
        self.publish();
    }

    /// The unit index of `id`.
    fn index(&self, id: SurfaceId) -> Option<usize> {
        self.units.iter().position(|u| u.id == id)
    }

    /// Unit `i`'s actions: Bank and Channel move its group (then a full
    /// refresh of the group); the main unit's V-pot assignment goes to the
    /// extenders (Ruling T1-M2); the rest are handed out.
    fn unit_actions(
        &mut self,
        i: usize,
        acts: Vec<SurfaceAction>,
        from: Origin,
        strips: usize,
        out: &mut Vec<Act>,
    ) {
        let Some(u) = self.units.get(i) else { return };
        let (id, group, kind) = (u.id, u.group(), u.kind);
        if kind == SurfaceKind::Mcu
            && let Some(a) = u.surface.assign()
        {
            for x in &mut self.units {
                if x.kind == SurfaceKind::McuXt {
                    x.surface.set_assign(a);
                }
            }
        }
        for a in acts {
            match a {
                SurfaceAction::Bank(_) | SurfaceAction::Channel(_) => {
                    if let Some(b) = self.banks.get_mut(&group) {
                        let was = b.offset;
                        b.shift(&a, strips);
                        if b.offset != was && self.following && matches!(group, Group::Kontrol(_)) {
                            self.scrolls.push(b.offset);
                        }
                    }
                    for x in &mut self.units {
                        if x.group() == group {
                            x.surface.refresh();
                        }
                    }
                }
                action => out.push(Act {
                    holder: TouchHolder::Surface(id),
                    unit: Some(id),
                    tag: from.tag,
                    action,
                    host_ns: from.host_ns,
                    programmatic: from.programmatic,
                }),
            }
        }
    }

    /// The next tag.
    fn tag(&mut self) -> u64 {
        self.tags = self.tags.wrapping_add(1);
        self.tags
    }

    /// Steps 2–3: the queue's messages, each routed to the surface whose
    /// input it came from; else to a waiting learn (ports no surface uses);
    /// else to the mapper.
    fn route(
        &mut self,
        strips: usize,
        current: &dyn Fn(AutomationTarget) -> Option<f64>,
    ) -> Vec<Act> {
        let items = take_input();
        let mut out = Vec::new();
        for item in items {
            let tag = self.tag();
            // Injected bytes and an unknown host time are stamped now.
            let host_ns = (item.host_ns != 0).then_some(item.host_ns);
            let unit = std::iter::once(&item.port)
                .chain(&item.short)
                .find_map(|p| self.units.iter().position(|u| !u.disabled && u.input == *p));
            if let Some(i) = unit {
                let (acts, problem, came_online) = match self.units.get_mut(i) {
                    Some(u) => {
                        let page = u.surface.shows_page();
                        let was_online = u.surface.online();
                        let acts = u.surface.input(&item.bytes, item.at);
                        let came_online = !was_online && u.surface.online();
                        if u.surface.shows_page() != page {
                            // A mode change shows at once (plan 5f-4 M15).
                            u.fed = None;
                        }
                        let problem = u
                            .surface
                            .take_problem()
                            .map(|p| format!("surface {}: {p}", u.id.get()));
                        (acts, problem, came_online.then_some(u.id.get()))
                    }
                    None => continue,
                };
                if let Some(id) = came_online {
                    self.forget_problems(id);
                }
                if let Some(p) = problem {
                    self.problem(p);
                }
                let from = Origin {
                    tag,
                    host_ns,
                    programmatic: item.programmatic,
                };
                self.unit_actions(i, acts, from, strips, &mut out);
            } else if let Some(l) = self.learn.as_mut() {
                l.learner.feed(&item.port, &item.bytes, item.at);
            } else {
                let mut acts = self.mapper.input(&item.port, &item.bytes, item.at, current);
                if let Some(short) = &item.short {
                    acts.extend(self.mapper.input(short, &item.bytes, item.at, current));
                }
                out.extend(acts.into_iter().map(|action| Act {
                    holder: TouchHolder::Learn,
                    unit: None,
                    tag,
                    action,
                    host_ns,
                    programmatic: item.programmatic,
                }));
            }
        }
        out
    }

    /// Step 5: every unit's and the mapper's timed actions.
    fn tick(&mut self, now: Instant, strips: usize) -> Vec<Act> {
        let mut out = Vec::new();
        for i in 0..self.units.len() {
            let acts = match self.units.get_mut(i) {
                Some(u) => u.surface.tick(now),
                None => continue,
            };
            let tag = self.tag();
            let from = Origin {
                tag,
                host_ns: None,
                programmatic: false,
            };
            self.unit_actions(i, acts, from, strips, &mut out);
        }
        for action in self.mapper.tick(now) {
            let tag = self.tag();
            out.push(Act {
                holder: TouchHolder::Learn,
                unit: None,
                tag,
                action,
                host_ns: None,
                programmatic: false,
            });
        }
        out
    }

    /// Step 8's choice (Ruling 13): connected units whose last feedback was
    /// at least 20 ms ago, and at once those showing a target another hand
    /// moved in this pass; the same for the maps' feedback.
    fn due(&mut self, now: Instant, order: &[StripId], moved: &[Moved]) -> Due {
        self.clamp(order.len());
        let index = |s: StripId| order.iter().position(|x| *x == s);
        let mut due = Due {
            units: Vec::new(),
            visible: BTreeSet::new(),
            plugin: false,
            page: false,
            mapper: false,
        };
        for i in 0..self.units.len() {
            let first = self.first(i);
            let Some(u) = self.units.get(i) else { continue };
            if !u.connected || u.disabled {
                continue;
            }
            let main = u.kind == SurfaceKind::Mcu;
            let shows = |m: &Moved| {
                if m.holder == TouchHolder::Surface(u.id) {
                    return false;
                }
                if matches!(m.target, AutomationTarget::PluginParam(..)) {
                    return main || u.surface.shows_page();
                }
                match m.strip.map(index) {
                    Some(Some(k)) => (first..first.saturating_add(8)).contains(&k),
                    // The master (not in the order) shows on the main unit.
                    Some(None) => main,
                    None => false,
                }
            };
            let timed = u
                .fed
                .is_none_or(|f| now.saturating_duration_since(f) >= FEEDBACK_EVERY);
            if timed || moved.iter().any(shows) {
                due.visible.extend(first..first.saturating_add(8));
                due.plugin |= main && u.surface.assign() == Some(core_surface::Assign::Plugin);
                due.page |= u.surface.shows_page();
                due.units.push((u.id, first));
            }
        }
        let timed = self
            .mapper_fed
            .is_none_or(|f| now.saturating_duration_since(f) >= FEEDBACK_EVERY);
        let partner = moved.iter().any(|m| {
            m.holder != TouchHolder::Learn && self.maps.iter().any(|x| x.target == m.target)
        });
        due.mapper = !self.maps.is_empty() && (timed || partner);
        due
    }

    /// Step 8: feedback to the due units from `view`, and the maps' with
    /// the heard values `current`.
    fn feedback(
        &mut self,
        now: Instant,
        due: &Due,
        view: &MixerView,
        current: &dyn Fn(AutomationTarget) -> Option<f64>,
    ) {
        for (id, first) in &due.units {
            let Some(i) = self.index(*id) else { continue };
            let msgs = match self.units.get_mut(i) {
                Some(u) if u.connected && !u.disabled => {
                    u.fed = Some(now);
                    u.surface.feedback(view, *first, now)
                }
                _ => continue,
            };
            self.send(i, &msgs);
        }
        if due.mapper && !self.quit {
            self.mapper_fed = Some(now);
            let dests = self.ports().destinations();
            for (port, msg) in self.mapper.feedback(current) {
                // Back to the output with the source's name, if there is one.
                if match_port(&port, &dests).index().is_some() {
                    let _ = self.ports().send(&port, &msg);
                }
            }
        }
    }

    /// The units go blank (Ruling 11): names cleared, faders down, LEDs
    /// off, displays blank; a fader the unit reports touched is left alone.
    fn blank(&mut self, now: Instant) {
        let empty = MixerView::default();
        for i in 0..self.units.len() {
            let msgs = match self.units.get_mut(i) {
                Some(u) if u.connected && !u.disabled => {
                    u.surface.refresh();
                    u.fed = Some(now);
                    u.surface.feedback(&empty, 0, now)
                }
                _ => continue,
            };
            self.send(i, &msgs);
            if let Some(u) = self.units.get_mut(i) {
                // The next session's feedback is complete.
                u.surface.refresh();
            }
        }
    }

    /// The app quits (plan 5f-4 Ruling 4, M2): every connected, online unit
    /// is let go of, then nothing more is sent. Their holds are not
    /// answered here: the sessions end with the app.
    fn goodbye_all(&mut self) {
        for i in 0..self.units.len() {
            let bye = match self.units.get_mut(i) {
                Some(u) if u.connected && u.surface.online() => u.surface.goodbye(),
                _ => continue,
            };
            self.send(i, &bye);
        }
        self.quit = true;
        // Dropping the system's transport joins its sender after its last
        // drain, so the goodbye leaves before the app exits. The fake one
        // stays, so `debug_sent` reads the goodbye.
        #[cfg(not(feature = "test-hooks"))]
        {
            self.ports = None;
        }
    }

    /// Session `id` closes (Ruling 11): its learn is cancelled, its owed
    /// releases are void (`release_touches` ended its touches); if it was
    /// focused, focus goes to none and the units go blank.
    fn session_closed(&mut self, id: u64, now: Instant) {
        if self.learn.as_ref().is_some_and(|l| l.session == id) {
            self.learn = None;
        }
        if self.claimed.as_ref().is_some_and(|(s, _)| *s == id) {
            self.claimed = None;
        }
        self.session_maps.remove(&id);
        self.owed.remove(&id);
        if self.focus == Some(id) {
            self.focus = None;
            // Its touches ended with the window: nothing is owed for them.
            let _ = self.mapper.release_all();
            self.mapper = Mapper::default();
            self.maps.clear();
            self.reset_mapper_commands();
            self.blank(now);
            // Nothing routes the queue until a session is focused again:
            // what waits in it must not replay into that one (final review
            // I1). Registry → input queue is the allowed order.
            let _ = take_input();
        }
        self.publish();
    }

    /// Step 6 for session `id`: its learn decides, if it waited long
    /// enough. A command map is stored and saved here; a target learn is
    /// handed to the session.
    fn decide(&mut self, id: u64, now: Instant) -> Option<Learnt> {
        let l = self.learn.as_mut().filter(|l| l.session == id)?;
        let held = l.learner.is_high();
        let (source, mode) = l.learner.decide(now)?;
        let l = self.learn.take()?;
        let source = self.saved_source(id, source);
        let what = format!("{} → {}", source.describe(), l.text);
        self.last = Some(what);
        let out = match l.what {
            LearnFor::Target(target) => {
                self.claimed = Some((id, source.clone()));
                Some(Learnt {
                    source,
                    mode,
                    target,
                })
            }
            LearnFor::Command(command) => {
                self.commands.retain(|c| c.source != source);
                self.commands.push(CommandEntry {
                    source: source.clone(),
                    mode,
                    command,
                });
                self.reset_mapper_commands();
                if held {
                    self.mapper.hold(&source);
                }
                self.save();
                None
            }
        };
        self.publish();
        out
    }

    /// `source` as session `id`'s maps or the commands already have it: a
    /// control saved by its port's short name is learned again as that one,
    /// so it is replaced, not doubled.
    fn saved_source(&self, id: u64, source: LearnSource) -> LearnSource {
        let sources = self.ports.as_ref().map_or_else(Vec::new, |p| p.sources());
        let short = sources
            .iter()
            .position(|p| p.name == source.port)
            .and_then(|i| short_name(i, &sources));
        let Some(short) = short else {
            return source;
        };
        let saved = LearnSource {
            port: short.to_string(),
            kind: source.kind,
        };
        let maps = self.session_maps.get(&id).into_iter().flatten();
        let known = maps
            .map(|m| &m.source)
            .chain(self.commands.iter().map(|c| &c.source))
            .any(|s| *s == saved);
        if known { saved } else { source }
    }

    /// Session `id`'s maps are `maps`: a claimed control they have now is
    /// theirs (final review N4). True when the claim ended.
    fn took_claimed(&mut self, id: u64, maps: &[LearnMap]) -> bool {
        let ends = self
            .claimed
            .as_ref()
            .is_some_and(|(s, src)| *s == id && maps.iter().any(|m| m.source == *src));
        if ends {
            self.claimed = None;
        }
        ends
    }

    /// Session `id`'s decided learn did not become a map: its control is
    /// no longer claimed (final review N4).
    fn learn_failed(&mut self, id: u64) {
        if self.claimed.as_ref().is_some_and(|(s, _)| *s == id) {
            self.claimed = None;
            self.publish();
        }
    }

    /// A learn for `what`, asked by `session`: the transport is made if
    /// there is none (Ruling 10), and every other learn is replaced.
    fn start_learn(&mut self, session: u64, what: LearnFor, text: String) {
        // After quit the transport is not made again: the learn hears
        // nothing (final review T1 m1).
        if !self.quit {
            let _ = self.ports();
        }
        self.learn = Some(Learning {
            session,
            what,
            text,
            learner: Learner::default(),
        });
        self.publish();
    }

    /// A line for each unit that is disconnected because the short name it
    /// has saved could be several ports, and for each such name learned
    /// controls (the focused project's) and commands have.
    fn shared_names(&self) -> Vec<String> {
        let Some(ports) = self.ports.as_ref() else {
            return Vec::new();
        };
        let (sources, dests) = (ports.sources(), ports.destinations());
        let learned: BTreeSet<&str> = self
            .maps
            .iter()
            .map(|m| &m.source)
            .chain(self.commands.iter().map(|c| &c.source))
            .map(|s| s.port.as_str())
            .filter(|p| match_port(p, &sources) == PortMatch::Several)
            .collect();
        let learned = learned.into_iter().map(|p| {
            format!(
                "learned controls: more than one MIDI port is named “{p}”; \
                 learn the controls of “{p}” again"
            )
        });
        self.units
            .iter()
            .filter(|u| !u.connected)
            .filter_map(|u| {
                let shared = |(name, ports)| match_port(name, ports) == PortMatch::Several;
                let name = [(&*u.input, &*sources), (&*u.output, &*dests)]
                    .into_iter()
                    .find(|p| shared(*p))?
                    .0;
                Some(format!(
                    "surface {}: more than one MIDI port is named “{name}”; \
                     remove the surface and add it again",
                    u.id.get()
                ))
            })
            .chain(learned)
            .collect()
    }

    /// A line for each keyboard saved on one of its other ports (slice s88
    /// Task 2): it is not driven until it is added again on its DAW port.
    fn wrong_keyboard_ports(&self) -> Vec<String> {
        self.units
            .iter()
            .filter(|u| u.disabled)
            .filter_map(|u| {
                let port = other_keyboard_port(u.kind, &u.input, &u.output)?;
                Some(format!(
                    "surface {}: “{port}” is not the keyboard’s “DAW” port, so its keys reach no \
                     track: remove this surface and add it again with its “DAW” port.",
                    u.id.get()
                ))
            })
            .collect()
    }

    /// `state.get surfaces`: with feedback rows for a document.
    fn state(&self, feedback: bool) -> SurfaceStateRow {
        let mut problems = self.problems.clone();
        problems.extend(self.shared_names());
        problems.extend(self.wrong_keyboard_ports());
        let dropped = dropped();
        if dropped > 0 {
            problems.push(format!(
                "{dropped} MIDI messages from surfaces were dropped"
            ));
        }
        SurfaceStateRow {
            surfaces: self.units.iter().map(Unit::row).collect(),
            feedback: if feedback {
                self.units.iter().map(Unit::feedback_row).collect()
            } else {
                Vec::new()
            },
            learning: self.learn.as_ref().map(|l| l.text.clone()),
            problems,
        }
    }
}

/// The transport for this build and mode (Ruling 10; Global Constraints).
fn new_ports() -> Box<dyn Ports> {
    #[cfg(feature = "test-hooks")]
    {
        Box::new(ports::FakePorts::default())
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        if crate::host::offline_mode() {
            return Box::new(ports::FakePorts::default());
        }
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        {
            Box::new(ports::SystemPorts::new())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        {
            Box::new(ports::NoPorts)
        }
    }
}

/// The surfaces' kind of a strip (plan 5f-4 Ruling 8).
pub(crate) fn track_kind(k: core_model::mixer::StripKind) -> core_surface::TrackKind {
    use core_model::mixer::StripKind as K;
    use core_surface::TrackKind as T;
    match k {
        K::Instrument(_) | K::InstrumentOutput(..) | K::BuiltinSynth => T::Instrument,
        K::AudioPath(_) => T::Audio,
        K::Bus => T::Bus,
        K::Master => T::Master,
    }
}

/// Which plug-in and page a Kontrol shows, per document (plan 5f-4 Ruling 6).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageFocus {
    /// The strip whose chain is shown (the first selected one).
    pub strip: Option<StripId>,
    /// The chain slot shown.
    pub slot: usize,
    /// The page shown (0-based).
    pub page: usize,
}

/// The chain of `strip`: its plug-in instrument, then its EQ and its
/// inserts (Ruling 6; plan 7b Ruling 7).
pub(crate) fn chain(
    doc: &core_model::document::Document,
    strip: StripId,
) -> Vec<(core_model::ids::PluginInstanceId, String)> {
    use core_model::mixer::StripKind as K;
    let Ok(s) = doc.mixer().strip(strip) else {
        return Vec::new();
    };
    let instrument = match s.kind {
        K::Instrument(d) | K::InstrumentOutput(d, _) => {
            doc.instruments().get(&d).and_then(|x| match &x.kind {
                core_model::document::DestKind::PluginInstrument { slot } => Some(slot),
                core_model::document::DestKind::MidiEndpoint { .. } => None,
            })
        }
        _ => None,
    };
    instrument
        .into_iter()
        .chain(s.chain())
        .map(|x| (x.id, x.plugin.name.clone()))
        .collect()
}

/// A port name is not empty, at most 255 bytes, without control characters
/// (`core_model::lane::check_port_name`, the one rule; final review N7).
fn check_port(what: &str, name: &str) -> Result<(), VizError> {
    if !core_model::lane::check_port_name(name) {
        return Err(crate::events::bad(&format!(
            "`{what}` must name a MIDI port (1 to {MAX_PORT} bytes, no control characters)"
        )));
    }
    Ok(())
}

/// The first of a keyboard's ports, input then output, that is one of its
/// other ports (Main and the rest), not its DAW port. Only the keyboard type
/// is checked.
fn other_keyboard_port<'a>(kind: SurfaceKind, input: &'a str, output: &'a str) -> Option<&'a str> {
    if kind != SurfaceKind::KontrolMk3 {
        return None;
    }
    [input, output]
        .into_iter()
        .find(|p| core_surface::kontrol::is_other_keyboard_port(p))
}

/// A new unit's checks: a keyboard on its Main port is refused (slice s88
/// Task 2: that port carries its keys), then [`check_layout`].
fn check_unit(
    units: &[Unit],
    kept: &[Kept],
    kind: SurfaceKind,
    input: &str,
    output: &str,
    position: Option<u8>,
) -> Result<u8, VizError> {
    if let Some(port) = other_keyboard_port(kind, input, output) {
        return Err(crate::events::bad(&format!(
            "“{port}” is not the keyboard’s “DAW” port: choose its “DAW” port for input and \
             output. Its “Main” port stays a MIDI keyboard for your tracks."
        )));
    }
    check_layout(units, kept, kind, input, output, position)
}

/// Ruling 4's checks for a unit beside `units`; the position it gets
/// (`None`: the next free one in its group).
fn check_layout(
    units: &[Unit],
    kept: &[Kept],
    kind: SurfaceKind,
    input: &str,
    output: &str,
    position: Option<u8>,
) -> Result<u8, VizError> {
    check_port("input", input)?;
    check_port("output", output)?;
    if units.len().saturating_add(kept.len()) >= MAX_SURFACES {
        return Err(crate::events::bad("VizDAW drives at most 16 surfaces"));
    }
    let held = |k: SurfaceKind| {
        kept.iter()
            .filter(|x| x.known.is_some_and(|(kk, _)| kk == k))
            .count()
    };
    let count = |k: SurfaceKind| units.iter().filter(|u| u.kind == k).count() + held(k);
    match kind {
        SurfaceKind::Mcu if count(SurfaceKind::Mcu) >= 1 => {
            return Err(crate::events::bad(GROUP_LIMIT));
        }
        SurfaceKind::McuXt if count(SurfaceKind::McuXt) >= MAX_EXTENDERS => {
            return Err(crate::events::bad(GROUP_LIMIT));
        }
        _ => {}
    }
    let position = match kind {
        SurfaceKind::KontrolMk3 => match position {
            None | Some(0) => 0,
            Some(_) => {
                return Err(crate::events::bad(
                    "a host-integration keyboard is a bank of its own: `position` must be 0",
                ));
            }
        },
        SurfaceKind::Hui => match position {
            None | Some(0) => 0,
            Some(_) => {
                return Err(crate::events::bad(
                    "a HUI-compatible unit is a bank of its own: `position` must be 0",
                ));
            }
        },
        SurfaceKind::Mcu | SurfaceKind::McuXt => {
            let taken = |p: u8| {
                units
                    .iter()
                    .any(|u| u.group() == Group::Mcu && u.position == p)
                    || kept.iter().any(|x| {
                        x.known.is_some_and(|(k, pos)| {
                            matches!(k, SurfaceKind::Mcu | SurfaceKind::McuXt) && pos == p
                        })
                    })
            };
            match position {
                Some(p) if p >= POSITIONS => {
                    return Err(crate::events::bad("`position` must be 0–3"));
                }
                Some(p) if taken(p) => {
                    return Err(crate::events::bad(&format!("position {p} is taken")));
                }
                Some(p) => p,
                None => (0..POSITIONS)
                    .find(|p| !taken(*p))
                    .ok_or_else(|| crate::events::bad(GROUP_LIMIT))?,
            }
        }
    };
    for k in kept {
        for port in [input, output] {
            if k.ports.iter().any(|p| p == port) {
                return Err(crate::events::bad(&format!(
                    "“{port}” is used by surface {}",
                    k.id.get()
                )));
            }
        }
    }
    for u in units {
        if u.input == input {
            return Err(crate::events::bad(&format!(
                "“{input}” is used by surface {}",
                u.id.get()
            )));
        }
        if u.output == output {
            return Err(crate::events::bad(&format!(
                "“{output}” is used by surface {}",
                u.id.get()
            )));
        }
    }
    Ok(position)
}

/// Whether Settings › Keys can bind command `id` (Ruling 8): it exists,
/// needs no parameter and never always opens a dialog; why not, if not.
/// The Surfaces group is the channel's: `surface.learn` and
/// `surface.unlearn` need no required parameter, but without one of
/// theirs they do nothing (Task 9 review M2).
pub(crate) fn bindable(id: &str) -> Result<(), String> {
    let Some(spec) = core_control::registry::find(id) else {
        return Err(format!("unknown command “{id}”"));
    };
    if spec.menu == "Surfaces"
        || spec.params.iter().any(|p| p.required)
        || spec.dialogs.iter().any(|d| d.always)
    {
        return Err(format!(
            "“{id}” cannot be learned: only commands a key can run (no required parameter, no dialog)"
        ));
    }
    Ok(())
}

/// Whether Settings › Keys can learn MIDI for command `id`: the Keys tab's
/// test of a row (`BindingRow.learnable`), for the app's Learn MIDI.
pub fn learnable(id: &str) -> bool {
    bindable(id).is_ok()
}

/// A learned command's checks, on load and in `learn_command` alike (Task
/// 7 review M6): its source's (Ruling 6) and a key-bindable registry ID.
fn check_command(c: &CommandEntry) -> Result<(), String> {
    c.source.check().map_err(|e| e.to_string())?;
    bindable(&c.command)
}

/// What a file holds: its driven units, kept entries and commands.
type Parsed = (Vec<Unit>, Vec<Kept>, Vec<CommandEntry>);

/// The units, kept entries and commands of a file's text, or why it is
/// refused (Ruling 9: it parses, has version 1, and every entry of a known
/// kind passes `surface_add`'s checks, with a unique ID below 16; an entry
/// of a kind this build does not know is kept as written, controller ruling
/// K-0).
fn parse_file(text: &str) -> Result<Parsed, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    match value.get("version").and_then(serde_json::Value::as_u64) {
        Some(v) if v == u64::from(VERSION) => {}
        Some(v) => return Err(format!("it has version {v}; this VizDAW reads {VERSION}")),
        None => return Err("it has no version".to_string()),
    }
    let file: SurfacesFile = serde_json::from_value(value).map_err(|e| e.to_string())?;
    let mut units: Vec<Unit> = Vec::new();
    // The known entries as written, by ID, in case one has to be kept.
    let mut raws: BTreeMap<u32, serde_json::Value> = BTreeMap::new();
    let mut kept: Vec<Kept> = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in file.surfaces {
        let n = raw
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "a surface has no ID (an integer 0–15)".to_string())?;
        let id = u32::try_from(n)
            .ok()
            .and_then(SurfaceId::new)
            .ok_or_else(|| format!("surface ID {n} is not 0–15"))?;
        if !seen.insert(id.get()) {
            return Err(format!("surface ID {n} appears twice"));
        }
        let kind = raw
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("surface {n} has no kind"))?
            .to_string();
        if serde_json::from_value::<SurfaceKind>(serde_json::Value::String(kind.clone())).is_ok() {
            let e: Entry =
                serde_json::from_value(raw.clone()).map_err(|err| format!("surface {n}: {err}"))?;
            let position = check_layout(&units, &[], e.kind, &e.input, &e.output, Some(e.position))
                .map_err(|err| format!("surface {n}: {err}"))?;
            // A keyboard on its Main port loads, not driven (owner, design
            // Ruling 3): `wrong_keyboard_ports` says why.
            let disabled = other_keyboard_port(e.kind, &e.input, &e.output).is_some();
            raws.insert(id.get(), raw);
            let mut unit = Unit::new(id, e.kind, e.input, e.output, position);
            unit.disabled = disabled;
            units.push(unit);
        } else {
            let ports = ["input", "output"]
                .iter()
                .filter_map(|f| raw.get(*f).and_then(serde_json::Value::as_str))
                .map(str::to_string)
                .collect();
            let problem = format!(
                "surface {n}: “{kind}” needs a newer VizDAW; it is kept in {FILE} and not driven"
            );
            kept.push(Kept {
                id,
                kind,
                ports,
                raw,
                problem,
                known: None,
            });
        }
    }
    if units.len().saturating_add(kept.len()) > MAX_SURFACES {
        return Err("VizDAW drives at most 16 surfaces".to_string());
    }
    kept.sort_by_key(|k| k.id);
    for (i, k) in kept.iter().enumerate() {
        for other in kept.iter().skip(i.saturating_add(1)) {
            if let Some(port) = other.ports.iter().find(|p| k.ports.contains(p)) {
                return Err(format!("“{port}” is used by surface {}", k.id.get()));
            }
        }
    }
    // A known unit on a port an unknown kind uses is kept as written, not
    // driven (fold check M-6).
    let unknown = kept.len();
    let mut driven = Vec::new();
    for u in units {
        let shared = kept.iter().take(unknown).find_map(|k| {
            [&u.input, &u.output]
                .into_iter()
                .find(|p| k.ports.contains(p))
                .map(|p| (k.id.get(), p.clone()))
        });
        match (shared, raws.remove(&u.id.get())) {
            (Some((k, port)), Some(raw)) => {
                let problem = format!(
                    "surface {}: “{port}” is also used by surface {k}, of a kind this build does not know; kept and not driven",
                    u.id.get()
                );
                kept.push(Kept {
                    id: u.id,
                    kind: serde_json::to_value(u.kind)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_default(),
                    ports: vec![u.input.clone(), u.output.clone()],
                    raw,
                    problem,
                    known: Some((u.kind, u.position)),
                });
            }
            _ => driven.push(u),
        }
    }
    let mut units = driven;
    units.sort_by_key(|u| u.id);
    kept.sort_by_key(|k| k.id);
    let mut sources = BTreeSet::new();
    for c in &file.commands {
        check_command(c)?;
        if !sources.insert(c.source.clone()) {
            return Err(format!("{} is learned twice", c.source.describe()));
        }
    }
    Ok((units, kept, file.commands))
}

/// Writes `file` to `path` with the codebase's atomic writer (temp file,
/// fsync, rename, directory fsync; Task 7 review M2).
fn write_file(path: &Path, file: &SurfacesFile) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(file).map_err(std::io::Error::other)?;
    core_model::file::write_atomic(path, text.as_bytes()).map_err(std::io::Error::other)
}

/// `support_dir()/surfaces.json`.
fn support_file() -> PathBuf {
    crate::recovery::support_dir().join(FILE)
}

/// `surfaces.json.bad`, beside the file.
fn bad_file(path: &Path) -> PathBuf {
    path.with_extension("json.bad")
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(|| Mutex::new(Registry::new()));

/// The registry (poison-tolerant). Never taken while holding the input
/// queue; a session's `inner` may be held (lock order).
pub(crate) fn lock() -> MutexGuard<'static, Registry> {
    lock_mutex(&REGISTRY)
}

// ---------------------------------------------------------------------
// The surfaces clock.

/// The clock's start, captured at first use.
static START: OnceLock<Instant> = OnceLock::new();

/// Added by `debug_advance` (milliseconds).
static ADVANCED_MS: AtomicU64 = AtomicU64::new(0);

/// The real time the clock stands at while frozen (`u64::MAX`: running).
static FROZEN_NS: AtomicU64 = AtomicU64::new(u64::MAX);

/// The surfaces clock: real time plus what `debug_advance` added (real
/// time stands still while `debug_freeze_clock` holds it).
pub(crate) fn now() -> Instant {
    let start = *START.get_or_init(Instant::now);
    let ahead = Duration::from_millis(ADVANCED_MS.load(Ordering::Relaxed));
    let real = match FROZEN_NS.load(Ordering::Relaxed) {
        u64::MAX => start.elapsed(),
        ns => Duration::from_nanos(ns),
    };
    start
        .checked_add(real)
        .and_then(|t| t.checked_add(ahead))
        .unwrap_or_else(Instant::now)
}

// ---------------------------------------------------------------------
// The input queue (Ruling 10) and the claims (Ruling 17).

/// One message from a port.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Input {
    /// The source's full name.
    pub port: String,
    /// Its short name, while a saved one means it (`core_engine::ports`).
    pub short: Option<String>,
    /// Its host time in nanoseconds (0: now).
    pub host_ns: u64,
    /// The surfaces clock at the push.
    pub at: Instant,
    /// The bytes.
    pub bytes: Vec<u8>,
    /// From `surface.inject` or `midi.inject` (Ruling 12).
    pub programmatic: bool,
}

/// The queue behind [`INPUT`].
#[derive(Debug)]
pub(crate) struct Queue {
    items: VecDeque<Input>,
    /// Pushes refused because the queue was full.
    dropped: u64,
}

/// The input queue, its own lock (Ruling 10): at most [`INPUT_LIMIT`]
/// messages, drops counted.
static INPUT: Mutex<Queue> = Mutex::new(Queue {
    items: VecDeque::new(),
    dropped: 0,
});

/// Messages lost because a lock was held: the queue being taken, the
/// claims or the system transport's name map being rewritten (Task 7 review M3).
pub(crate) static INPUT_BUSY: AtomicU64 = AtomicU64::new(0);

/// Whether surfaces or learn take `bytes` from the port with this key
/// (Ruling 17): a surface's input, a channel message while a learn waits,
/// or a message a command map or the focused session's learn map takes.
/// Never waits: while the claims are being rewritten the message is passed
/// on (false). It answers for one message (`surfaces::takes` is asked per
/// message on every path; a packet of several is never taken whole).
pub(crate) fn takes(port: SourceKey, bytes: &[u8]) -> bool {
    claims().is_some_and(|c| c.takes(port, bytes))
}

/// Raw input from a port (the system's surfaces listener), by its full name
/// and the short one that means it, if any: queued with its host time (0:
/// now) when a surface, a learn or a map listens to it; never waits. True when one listens.
#[cfg_attr(
    any(feature = "test-hooks", not(any(target_os = "macos", target_os = "linux", windows))),
    allow(dead_code) // Only the system's sink calls it; tests inject.
)]
pub(crate) fn input(port: &str, short: Option<&str>, bytes: &[u8], host_ns: u64) -> bool {
    push(port, short, bytes, host_ns, false)
}

/// Injected bytes (`midi.inject`, Ruling 16): as [`input`] at host time 0,
/// marked programmatic (Ruling 12).
pub(crate) fn inject(port: &str, bytes: &[u8]) -> bool {
    push(port, None, bytes, 0, true)
}

/// Queues `bytes` from `port` when something listens to it.
fn push(port: &str, short: Option<&str>, bytes: &[u8], host_ns: u64, programmatic: bool) -> bool {
    let Some(listens) = claims().map(|c| c.listens(port, short)) else {
        // Lost to a swap: counted, so `problems` explains it.
        INPUT_BUSY.fetch_add(1, Ordering::Relaxed);
        return false;
    };
    if !listens {
        return false;
    }
    // System Real-Time bytes alone (clock, Active Sensing): nothing routes
    // them (final review I1).
    if bytes.iter().all(|b| *b >= 0xF8) {
        return true;
    }
    enqueue(port, short, bytes, host_ns, programmatic);
    true
}

/// Pushes one item (`try_lock`, drop and count, never wait).
fn enqueue(
    port: &str,
    short: Option<&str>,
    bytes: &[u8],
    host_ns: u64,
    programmatic: bool,
) -> bool {
    let at = now();
    let mut q = match INPUT.try_lock() {
        Ok(q) => q,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => {
            INPUT_BUSY.fetch_add(1, Ordering::Relaxed);
            return false;
        }
    };
    if q.items.len() >= INPUT_LIMIT {
        q.dropped = q.dropped.saturating_add(1);
        return false;
    }
    q.items.push_back(Input {
        port: port.to_string(),
        short: short.map(str::to_string),
        host_ns,
        at,
        bytes: bytes.to_vec(),
        programmatic,
    });
    true
}

/// The surface whose saved input is the short name `key`'s source shares
/// with others: it is not connected, and the source's messages reach no
/// track ([`takes`]). Its ID and that name. A unit that is not driven
/// claims nothing, so it is never the one.
pub(crate) fn shared_input(key: SourceKey) -> Option<(u32, String)> {
    let shared = key.shared?;
    let r = lock();
    let is = |u: &&Unit| !u.disabled && core_engine::input::port_key(&u.input) == shared;
    let u = r.units.iter().find(is)?;
    Some((u.id.get(), u.input.clone()))
}

/// Takes the whole queue.
pub(crate) fn take_input() -> Vec<Input> {
    let mut q = lock_mutex(&INPUT);
    std::mem::take(&mut q.items).into()
}

/// How many messages were dropped so far (full queue or a busy lock).
fn dropped() -> u64 {
    lock_mutex(&INPUT)
        .dropped
        .saturating_add(INPUT_BUSY.load(Ordering::Relaxed))
}

// ---------------------------------------------------------------------
// The session's side (`Session::focus_surfaces`, `idle`, `close`).

/// Makes session `id`, whose document has learn maps `maps`, the one the
/// surfaces drive (Ruling 11). True when the focus moved: the units are
/// due their refresh from it (final review N1).
pub(crate) fn focus(id: u64, maps: Vec<LearnMap>) -> bool {
    lock().focus(id, maps)
}

/// While `id` has the focus: `Some(first)` sets every Kontrol group's
/// offset to `first` (clamped to `strips`) and refreshes the units of a
/// group that moved; `None` moves nothing (slice s88 Task 5). False: not
/// focused, so nothing changed.
pub(crate) fn follow_mixer(id: u64, first: Option<usize>, strips: usize) -> bool {
    let mut r = lock();
    if r.focus != Some(id) {
        return false;
    }
    r.following = first.is_some();
    if let Some(first) = first {
        r.follow(first, strips);
    }
    true
}

/// Steps 0–1 for session `id`: when focused, the 2 s port check; then the
/// releases it is owed. Answers them and whether it is focused.
pub(crate) fn begin(id: u64, now: Instant) -> (Vec<Owed>, bool) {
    let mut r = lock();
    let focused = r.focus == Some(id);
    if focused {
        r.service(now);
    }
    (r.owed.remove(&id).unwrap_or_default(), focused)
}

/// Step 3's map check: session `id`'s document has `maps` (only the
/// focused session's count).
pub(crate) fn sync_maps(id: u64, maps: &[LearnMap]) {
    let mut r = lock();
    // Every session's maps are kept: the engine holder's are claimed even
    // while it is not focused (ruling F-1).
    if r.session_maps.get(&id).map(Vec::as_slice) != Some(maps) {
        r.session_maps.insert(id, maps.to_vec());
        if r.focus != Some(id) {
            r.publish();
        }
    }
    if r.focus == Some(id) {
        if r.maps != maps || r.claimed.is_some() {
            r.set_maps(maps.to_vec());
        }
    } else if r.took_claimed(id, maps) {
        r.publish();
    }
}

/// Whether surfaces would hear `port` for session `id` were it focused: a
/// surface's input, a waiting learn, a command map or one of `id`'s own
/// maps (final re-review: `midi.inject` decides from its window's own
/// document, not from the focused one's claims).
pub(crate) fn would_listen(id: u64, port: &str) -> bool {
    let r = lock();
    r.units.iter().any(|u| !u.disabled && u.input == port)
        || r.learn.is_some()
        || r.commands.iter().any(|c| c.source.port == port)
        || r.session_maps
            .get(&id)
            .is_some_and(|maps| maps.iter().any(|m| m.source.port == port))
}

/// Session `id`'s decided learn did not become a map (final review N4).
pub(crate) fn learn_failed(id: u64) {
    lock().learn_failed(id);
}

/// Steps 2–5 for the focused session `id`: input routed, then every timed
/// action; `strips` is its mixer's strip count (banks), `current` its
/// heard values. Nothing for another session.
pub(crate) fn route_and_tick(
    id: u64,
    now: Instant,
    strips: usize,
    current: &dyn Fn(AutomationTarget) -> Option<f64>,
) -> (Vec<Act>, Vec<usize>) {
    let mut r = lock();
    if r.focus != Some(id) {
        return (Vec::new(), Vec::new());
    }
    let mut out = r.route(strips, current);
    out.extend(r.tick(now, strips));
    (out, std::mem::take(&mut r.scrolls))
}

/// Counts each refused message once in its unit's `ignored`.
pub(crate) fn refused(units: &[(SurfaceId, u64)]) {
    if units.is_empty() {
        return;
    }
    let mut r = lock();
    let mut seen = BTreeSet::new();
    for (id, tag) in units {
        if seen.insert((*id, *tag))
            && let Some(u) = r.units.iter_mut().find(|u| u.id == *id)
        {
            u.refused = u.refused.saturating_add(1);
        }
    }
}

/// Which units of the focused session `id` are due feedback.
pub(crate) fn due(id: u64, now: Instant, order: &[StripId], moved: &[Moved]) -> Option<Due> {
    let mut r = lock();
    if r.focus != Some(id) {
        return None;
    }
    let due = r.due(now, order, moved);
    (!due.units.is_empty() || due.mapper).then_some(due)
}

/// Sends the due feedback of session `id`.
pub(crate) fn feedback(
    id: u64,
    now: Instant,
    due: &Due,
    view: &MixerView,
    current: &dyn Fn(AutomationTarget) -> Option<f64>,
) {
    let mut r = lock();
    if r.focus == Some(id) {
        r.feedback(now, due, view, current);
    }
}

/// Step 6 for session `id` (focused or not).
pub(crate) fn decide(id: u64, now: Instant) -> Option<Learnt> {
    lock().decide(id, now)
}

/// Whether session `id` asked for the waiting learn.
pub(crate) fn learning_for(id: u64) -> bool {
    lock().learn.as_ref().is_some_and(|l| l.session == id)
}

/// Starts a target learn for session `id` (Ruling 7).
pub(crate) fn learn_target(id: u64, t: AutomationTarget, text: String) {
    lock().start_learn(id, LearnFor::Target(t), text);
}

/// Feeds `bytes` to surface `surface` as if from its input (programmatic).
/// True when the unit was never fed (it shows no strips yet). `Model` for
/// an unknown surface or one not driven, `Busy` when the queue is full.
pub(crate) fn inject_unit(surface: u32, bytes: &[u8]) -> Result<bool, VizError> {
    let (port, unfed, disabled) = lock()
        .units
        .iter()
        .find(|u| u.id.get() == surface)
        .map(|u| (u.input.clone(), u.fed.is_none(), u.disabled))
        .ok_or_else(|| crate::events::bad(&format!("there is no surface {surface}")))?;
    if disabled {
        return Err(crate::events::bad(&format!(
            "surface {surface} is not driven"
        )));
    }
    if !enqueue(&port, None, bytes, 0, true) {
        return Err(VizError::Busy {
            message: "the surfaces' input queue is full".into(),
        });
    }
    Ok(unfed)
}

/// The state with feedback rows (a document asked).
pub(crate) fn state_with_feedback() -> SurfaceStateRow {
    lock().state(true)
}

/// Every connected unit is let go of (`shutdown`).
pub(crate) fn goodbye_all() {
    lock().goodbye_all();
}

/// The session closes: cancel its learn; if it was focused, blank the
/// units (Ruling 11).
pub(crate) fn session_closed(id: u64) {
    lock().session_closed(id, now());
}

/// A mixer meter hold unread this long is stale (final review T8 m5).
const MIXER_STALE: Duration = Duration::from_millis(250);

/// The meters a session holds for its two readers (Ruling 13, pre-flight
/// I4): one take of the engine's read-and-clear peaks feeds both, and each
/// is cleared only by its own reader.
#[derive(Debug, Default)]
pub(crate) struct MeterHolds {
    /// What `Session::levels` hands the mixer window next.
    mixer: Option<crate::mixer::MixerLevels>,
    /// The surfaces' peaks per strip since their last view.
    surfaces: BTreeMap<u64, (f32, f32)>,
    /// When the mixer last read its hold (final review T8 m5).
    mixer_read: Option<Instant>,
}

impl MeterHolds {
    /// Folds one take into both holds as maxima (the DSP peak into the
    /// mixer's only; the rest of the mixer's is the latest).
    ///
    /// A mixer hold not read for [`MIXER_STALE`] (its window closed)
    /// starts again from this take (final review T8 m5).
    pub(crate) fn fold(&mut self, take: crate::mixer::MixerLevels, now: Instant) {
        if self
            .mixer_read
            .is_none_or(|r| now.saturating_duration_since(r) >= MIXER_STALE)
        {
            self.mixer = None;
        }
        for m in &take.meters {
            let e = self.surfaces.entry(m.strip).or_insert((0.0, 0.0));
            e.0 = e.0.max(m.peak_l);
            e.1 = e.1.max(m.peak_r);
        }
        match self.mixer.as_mut() {
            None => self.mixer = Some(take),
            Some(held) => {
                for m in take.meters {
                    match held.meters.iter_mut().find(|h| h.strip == m.strip) {
                        Some(h) => {
                            h.peak_l = h.peak_l.max(m.peak_l);
                            h.peak_r = h.peak_r.max(m.peak_r);
                        }
                        None => held.meters.push(m),
                    }
                }
                held.dsp_peak = held.dsp_peak.max(take.dsp_peak);
                held.dsp_load = take.dsp_load;
                held.latency_frames = take.latency_frames;
                held.faulted = take.faulted;
                for m in take.midi {
                    match held.midi.iter_mut().find(|h| h.dest == m.dest) {
                        Some(h) => h.velocity = h.velocity.max(m.velocity),
                        None => held.midi.push(m),
                    }
                }
            }
        }
    }

    /// The mixer's hold, cleared.
    pub(crate) fn take_mixer(&mut self, now: Instant) -> Option<crate::mixer::MixerLevels> {
        self.mixer_read = Some(now);
        self.mixer.take()
    }

    /// The surfaces' hold, cleared.
    pub(crate) fn take_surfaces(&mut self) -> BTreeMap<u64, (f32, f32)> {
        std::mem::take(&mut self.surfaces)
    }
}

/// A session's surface state (in its `inner`): the events for the app,
/// the app's selection, the last skip or wind, and the existing-automation
/// cache of the heard values (Ruling 13).
#[derive(Debug, Default)]
pub(crate) struct SessionSurfaces {
    /// Events for `take_surface_events`.
    pub events: Vec<SurfaceEventRow>,
    /// The app's selected strips (`set_surface_selection`).
    pub selection: Vec<StripId>,
    /// The first strip the app's shown mixer shows (`set_surface_mixer`;
    /// slice s88 Task 5): the Kontrols' banks start there while this
    /// session has the surfaces.
    pub mixer_first: Option<StripId>,
    /// Where the last skip or wind went, and when (surfaces clock).
    pub wind: Option<(Instant, i64)>,
    /// The existing automation, by (document version, sequence).
    pub existing: Option<(
        u64,
        core_model::ids::SeqId,
        std::sync::Arc<crate::automation::Existing>,
    )>,
    /// The host time of each surface or learn hand's last value, which
    /// its idle release is stamped at (Ruling 2).
    pub last_ns: BTreeMap<(TouchHolder, AutomationTarget), u64>,
    /// The plug-in page a Kontrol shows (plan 5f-4 Ruling 6).
    pub page: PageFocus,
    /// The keyboard and the serial of the undo step its tempo gesture
    /// lands in (plan 5f-4 Ruling 15; final review T7 m5: per keyboard).
    pub tempo_step: Option<(SurfaceId, u64)>,
    /// The document's record count-in is on, as the app said (Ruling 16).
    pub count_in: bool,
    /// The focused slot's presets as last read, and when (plan 5f-4 Ruling 7).
    pub presets: Option<(
        core_model::ids::PluginInstanceId,
        core_host::Presets,
        Instant,
    )>,
}

// ---------------------------------------------------------------------
// The exports.

/// Reads surfaces.json (Ruling 9); problems go to `state.get surfaces`.
/// A file that does not parse, is newer or fails a check is renamed
/// `surfaces.json.bad` and VizDAW starts with no surfaces; an entry of a
/// kind this build does not know is kept (plan 5f-4).
#[uniffi::export]
pub fn surfaces_load() -> Result<(), VizError> {
    ffi_guard(|| {
        let path = support_file();
        lock().load_from(&path, now());
        Ok(())
    })
}

/// The configured surfaces, by ID.
#[uniffi::export]
pub fn surface_list() -> Vec<SurfaceRow> {
    std::panic::catch_unwind(|| lock().units.iter().map(Unit::row).collect()).unwrap_or_default()
}

/// Adds a surface and saves (Ruling 4). `position` None: the next free one
/// in its group. The ID is the lowest free one (Ruling 4). Refused: a
/// second MCU, a fourth XT, a 17th surface, a taken position, a port
/// another surface uses, an empty or control-character or > 255-byte port.
/// `surfaces.json` is read first if it was not yet (Task 7 review M4).
#[uniffi::export]
pub fn surface_add(
    kind: SurfaceKindRow,
    input: String,
    output: String,
    position: Option<u8>,
) -> Result<u32, VizError> {
    ffi_guard(|| {
        let mut r = lock();
        r.ensure_loaded_from(&support_file(), now());
        let id = r.add(kind.into(), input, output, position, now())?;
        r.publish();
        r.save();
        Ok(id.get())
    })
}

/// Removes a surface and saves. Owes the unit's `release_all()` to the
/// session holding it.
#[uniffi::export]
pub fn surface_remove(id: u32) -> Result<(), VizError> {
    ffi_guard(|| {
        let mut r = lock();
        r.ensure_loaded_from(&support_file(), now());
        r.remove(id)?;
        r.publish();
        r.save();
        Ok(())
    })
}

/// The ports the transport sees (before any surface exists: the system's,
/// read without a client on macOS live builds).
#[uniffi::export]
pub fn surface_ports() -> SurfacePortsRow {
    std::panic::catch_unwind(|| {
        let r = lock();
        match r.ports.as_ref() {
            Some(p) => ports_row(p.sources(), p.destinations()),
            None => system_ports(),
        }
    })
    .unwrap_or_default()
}

/// The ports by their full names (a nameless one is not listed).
fn ports_row(sources: Vec<MidiPortInfo>, destinations: Vec<MidiPortInfo>) -> SurfacePortsRow {
    let names = |v: Vec<MidiPortInfo>| {
        let names = v.into_iter().map(|p| p.name);
        names.filter(|n| !n.is_empty()).collect()
    };
    SurfacePortsRow {
        sources: names(sources),
        destinations: names(destinations),
    }
}

/// The system's ports, before the transport exists.
fn system_ports() -> SurfacePortsRow {
    #[cfg(all(
        any(target_os = "macos", target_os = "linux", windows),
        not(feature = "test-hooks")
    ))]
    {
        if !crate::host::offline_mode() {
            return ports_row(
                crate::platform::midi::list_sources(),
                crate::platform::midi::list_destinations(),
            );
        }
    }
    SurfacePortsRow::default()
}

/// The MIDI ports whose names say KONTROL, MK3 and DAW (plan 5f-4 Ruling
/// 3), in the transport's order.
#[uniffi::export]
pub fn kontrol_ports() -> SurfacePortsRow {
    std::panic::catch_unwind(|| {
        let all = surface_ports();
        let keep = |v: Vec<String>| {
            v.into_iter()
                .filter(|n| core_surface::kontrol::is_daw_port(n))
                .collect::<Vec<_>>()
        };
        SurfacePortsRow {
            sources: keep(all.sources),
            destinations: keep(all.destinations),
        }
    })
    .unwrap_or_default()
}

/// The quarter notes a transport bar hold winds between `from_ms` and
/// `to_ms` after the press (plan 7d Ruling 3): the surfaces' shuttle
/// curve, so the bar and a keyboard's Rewind wind alike. 0 when `to_ms`
/// is not after `from_ms`, or on a panic.
#[uniffi::export]
pub fn shuttle_quarters(from_ms: u64, to_ms: u64) -> f64 {
    std::panic::catch_unwind(|| {
        if to_ms <= from_ms {
            return 0.0;
        }
        core_surface::shuttle::wound(Duration::from_millis(from_ms), Duration::from_millis(to_ms))
    })
    .unwrap_or(0.0)
}

/// `state.get surfaces` without a document (pre-flight M29): no feedback
/// rows.
#[uniffi::export]
pub fn surfaces_state() -> SurfaceStateRow {
    std::panic::catch_unwind(|| lock().state(false)).unwrap_or_default()
}

/// The learned commands, in the order they were learnt.
#[uniffi::export]
pub fn command_maps() -> Vec<CommandMapRow> {
    std::panic::catch_unwind(|| {
        lock()
            .commands
            .iter()
            .map(|c| CommandMapRow {
                source: (&c.source).into(),
                text: c.source.describe(),
                command: c.command.clone(),
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Removes every command map for `command` (pre-flight M14) and saves;
/// `Model` when there is none.
#[uniffi::export]
pub fn remove_command_map(command: String) -> Result<(), VizError> {
    ffi_guard(|| {
        let mut r = lock();
        r.ensure_loaded_from(&support_file(), now());
        let before = r.commands.len();
        r.commands.retain(|c| c.command != command);
        if r.commands.len() == before {
            return Err(crate::events::bad(&format!(
                "no MIDI control is learned for “{command}”"
            )));
        }
        r.reset_mapper_commands();
        r.publish();
        r.save();
        Ok(())
    })
}

/// Learns the next control for command `id` (Ruling 11): it needs a
/// focused session to complete; only key-bindable IDs (Ruling 8).
#[uniffi::export]
pub fn learn_command(id: String) -> Result<(), VizError> {
    ffi_guard(|| {
        bindable(&id).map_err(|e| crate::events::bad(&e))?;
        let mut r = lock();
        let Some(session) = r.focus else {
            return Err(crate::events::bad(NO_PROJECT));
        };
        r.ensure_loaded_from(&support_file(), now());
        r.start_learn(session, LearnFor::Command(id.clone()), id);
        Ok(())
    })
}

/// Cancels a waiting learn.
#[uniffi::export]
pub fn cancel_learn() {
    let _ = std::panic::catch_unwind(|| {
        let mut r = lock();
        if r.learn.take().is_some() {
            r.publish();
        }
    });
}

/// What a learn waits for and what the last one learnt.
#[uniffi::export]
pub fn learn_state() -> LearnStateRow {
    std::panic::catch_unwind(|| {
        let r = lock();
        LearnStateRow {
            waiting: r.learn.as_ref().map(|l| l.text.clone()),
            last: r.last.clone(),
        }
    })
    .unwrap_or_default()
}

// ---------------------------------------------------------------------
// Test hooks.

/// Forgets everything: no surfaces, fresh `FakePorts`, stale lists off, an
/// empty input queue, no focus, no learn. The file is left alone, and it
/// counts as loaded (tests call `surfaces_load` to read it).
#[cfg(feature = "test-hooks")]
pub fn debug_reset() {
    FROZEN_NS.store(u64::MAX, Ordering::Relaxed);
    let mut r = lock();
    *r = Registry::new();
    r.loaded = true;
    r.ports = Some(Box::new(ports::FakePorts::default()));
    r.publish();
    let mut q = lock_mutex(&INPUT);
    q.items.clear();
    q.dropped = 0;
    INPUT_BUSY.store(0, Ordering::Relaxed);
}

/// The fake transport (made if there is none).
#[cfg(feature = "test-hooks")]
fn with_fake<T>(f: impl FnOnce(&mut ports::FakePorts) -> T) -> T {
    let mut r = lock();
    let p = r
        .ports
        .get_or_insert_with(|| Box::new(ports::FakePorts::default()));
    f(p.as_fake())
}

/// Makes `ports` missing from the fake transport.
#[cfg(feature = "test-hooks")]
pub fn debug_set_missing(ports: Vec<String>) {
    with_fake(|f| f.set_missing(ports));
}

/// Adds ports no surface uses yet to the fake transport.
#[cfg(feature = "test-hooks")]
pub fn debug_add_ports(names: Vec<String>) {
    with_fake(|f| f.add_ports(names));
}

/// Makes `sources()` and `destinations()` answer the last `refresh()`.
#[cfg(feature = "test-hooks")]
pub fn debug_stale_sources(on: bool) {
    with_fake(|f| f.set_stale(on));
}

/// Drains what was sent to `port`.
#[cfg(feature = "test-hooks")]
pub fn debug_sent(port: &str) -> Vec<Vec<u8>> {
    with_fake(|f| f.take_sent(port))
}

/// Raw input from `port`, as the system's surfaces listener gives it (host
/// time 0): queued only when something listens (final re-review: the I1
/// test's hardware stand-in).
#[cfg(feature = "test-hooks")]
pub fn debug_input(port: &str, bytes: &[u8]) -> bool {
    input(port, None, bytes, 0)
}

/// Moves the surfaces clock on by `ms`.
#[cfg(feature = "test-hooks")]
pub fn debug_advance(ms: u64) {
    ADVANCED_MS.fetch_add(ms, Ordering::Relaxed);
}

/// `bytes` from source `port` as the system hands them over, played at host
/// time `host_ns`. True when a surface or a learned map listens.
#[cfg(feature = "test-hooks")]
pub fn debug_input_at(port: &str, bytes: &[u8], host_ns: u64) -> bool {
    input(port, None, bytes, host_ns)
}

/// Stops (`true`) or restarts the real-time part of the surfaces clock, so
/// only `debug_advance` moves it (a test that needs exact durations).
/// Restarting never moves the clock back.
#[cfg(feature = "test-hooks")]
pub fn debug_freeze_clock(on: bool) {
    let start = *START.get_or_init(Instant::now);
    let ns = if on {
        u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX - 1)
    } else {
        u64::MAX
    };
    FROZEN_NS.store(ns, Ordering::Relaxed);
}

/// Where `surfaces.json` lives in this process.
#[cfg(feature = "test-hooks")]
pub fn debug_support_file() -> PathBuf {
    support_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_model::automation::AutomationMode;
    use core_model::ids::StripId;
    use core_surface::{MixerView, StripView};

    fn view() -> MixerView {
        MixerView {
            strips: vec![StripView {
                id: StripId(1),
                name: "One".into(),
                fader: 0.5,
                pan: 0.5,
                send: None,
                mute: false,
                solo: false,
                arm: false,
                select: false,
                mode: AutomationMode::Read,
                meter: (0.0, 0.0),
                kind: core_surface::TrackKind::Audio,
                colour: None,
            }],
            ..MixerView::default()
        }
    }

    /// A registry of its own with the fake transport, focused on session 7.
    fn registry() -> Registry {
        let mut r = Registry::new();
        r.ports = Some(Box::new(ports::FakePorts::default()));
        r.focus = Some(7);
        r
    }

    /// Unit 0 shows strip 1 and has its fader touched.
    fn touch(r: &mut Registry) {
        let t = now();
        let u = r.units.first_mut().unwrap();
        u.surface.feedback(&view(), 0, t);
        u.surface.input(&[0x90, 0x68, 0x7F], t);
        assert_eq!(u.surface.touched().len(), 1);
    }

    fn fake(r: &mut Registry) -> &mut ports::FakePorts {
        r.ports.as_mut().unwrap().as_fake()
    }

    /// Slice s88 Task 2: a keyboard loaded on its Main port is connected
    /// but never greeted and never due feedback; the MCU beside it is.
    #[test]
    fn a_keyboard_on_its_main_port_is_never_due() {
        let main = "KONTROL S88 MK3 Main";
        let text = serde_json::json!({
            "version": 1,
            "surfaces": [
                {"id": 0, "kind": "mcu", "input": "I", "output": "O", "position": 0},
                {"id": 1, "kind": "kontrol_mk3", "input": main, "output": main, "position": 0},
            ],
            "commands": [],
        });
        let (units, _, _) = parse_file(&text.to_string()).unwrap();
        let mut r = registry();
        r.units = units;
        r.rebank();
        r.refresh_and_check(now());
        assert!(r.units.iter().all(|u| u.connected));
        let due = r.due(now(), &[StripId(1)], &[]);
        let ids: Vec<u32> = due.units.iter().map(|(id, _)| id.get()).collect();
        assert_eq!(ids, vec![0], "the keyboard is never due");
        assert!(!due.page);
        assert!(fake(&mut r).take_sent(main).is_empty(), "never greeted");
    }

    #[test]
    fn a_lost_port_and_a_removal_owe_what_the_unit_holds() {
        let mut r = registry();
        let id = r
            .add(SurfaceKind::Mcu, "I".into(), "O".into(), None, now())
            .unwrap();
        assert!(r.units.first().unwrap().connected);
        touch(&mut r);
        fake(&mut r).set_missing(vec!["O".into()]);
        r.refresh_and_check(now());
        let fader = (
            TouchHolder::Surface(id),
            AutomationTarget::StripFader(StripId(1)),
            false,
        );
        assert_eq!(r.owed.get(&7), Some(&vec![fader]));
        assert!(!r.units.first().unwrap().connected);
        fake(&mut r).set_missing(Vec::new());
        r.refresh_and_check(now());
        assert!(r.units.first().unwrap().connected, "back");
        assert_eq!(
            fake(&mut r).take_sent("O").len(),
            2,
            "greeted on connect and on reconnect"
        );
        touch(&mut r);
        r.remove(id.get()).unwrap();
        assert_eq!(r.owed.get(&7), Some(&vec![fader, fader]));
        assert!(r.banks.is_empty());
    }

    #[test]
    fn a_failed_send_disconnects_at_once() {
        let mut r = registry();
        r.add(SurfaceKind::Hui, "I".into(), "O".into(), None, now())
            .unwrap();
        assert!(r.units.first().unwrap().connected);
        // Gone since the last check: the send itself finds out.
        fake(&mut r).set_missing(vec!["O".into()]);
        assert!(!r.send(0, &[vec![0x90, 0, 0]]));
        assert!(!r.units.first().unwrap().connected);
    }

    #[test]
    fn groups_bank_the_mcu_units_together_and_each_hui_alone() {
        let mut r = registry();
        r.add(SurfaceKind::McuXt, "A".into(), "A".into(), Some(3), now())
            .unwrap();
        r.add(SurfaceKind::Mcu, "B".into(), "B".into(), None, now())
            .unwrap();
        let h = r
            .add(SurfaceKind::Hui, "C".into(), "C".into(), None, now())
            .unwrap();
        assert_eq!(
            r.units.iter().map(|u| u.position).collect::<Vec<_>>(),
            [3, 0, 0]
        );
        assert_eq!(r.banks.get(&Group::Mcu).map(|b| b.units), Some(2));
        assert_eq!(r.banks.get(&Group::Hui(h)).map(|b| b.units), Some(1));
        assert!(
            r.add(SurfaceKind::Hui, "D".into(), "D".into(), Some(1), now())
                .is_err(),
            "a HUI is its own bank"
        );
    }

    /// The claims with surface input "S", for the queue and claim tests
    /// (they share the process's claims and queue: see [`CLAIMS_TESTS`]).
    fn claim_s(learning: bool, maps: Vec<LearnMap>) {
        // Callers hold `CLAIMS_TESTS`.
        let mut mapper = Mapper::default();
        let keys = maps
            .iter()
            .map(|m| {
                (
                    core_engine::input::port_key(&m.source.port),
                    m.source.port.clone(),
                )
            })
            .collect();
        mapper.set(maps, Vec::new());
        set_claims(Claims {
            inputs: [core_engine::input::port_key("S")].into_iter().collect(),
            names: ["S".to_string()].into_iter().collect(),
            learning,
            keys,
            mapper,
            focused: true,
            sessions: BTreeMap::new(),
        });
    }

    #[test]
    fn input_is_queued_only_for_surface_ports_and_bounded() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        claim_s(false, Vec::new());
        let _ = take_input();
        let before = lock_mutex(&INPUT).dropped;
        assert!(
            !input("Keyboard", None, &[0x90, 60, 100], 0),
            "not a surface's"
        );
        for _ in 0..INPUT_LIMIT + 3 {
            assert!(input("S", None, &[0x90, 0x68, 0x7F], 5));
        }
        let items = take_input();
        assert_eq!(items.len(), INPUT_LIMIT);
        assert_eq!(lock_mutex(&INPUT).dropped - before, 3);
        assert_eq!(
            items
                .first()
                .map(|i| (i.port.as_str(), i.host_ns, i.programmatic)),
            Some(("S", 5, false))
        );
        assert!(inject("S", &[0x90, 0x68, 0x7F]));
        assert!(
            take_input().first().is_some_and(|i| i.programmatic),
            "injected"
        );
        set_claims(Claims::default());
    }

    /// Final review I1: System Real-Time bytes alone (Active Sensing,
    /// clock) are never queued: nothing routes them, and they would fill
    /// the queue and report drops for a unit that did nothing wrong.
    #[test]
    fn real_time_bytes_are_not_queued() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        claim_s(false, Vec::new());
        let _ = take_input();
        let before = dropped();
        for _ in 0..5000 {
            let _ = input("S", None, &[0xF8], 0);
            let _ = input("S", None, &[0xFE, 0xF8], 0);
        }
        assert!(take_input().is_empty(), "nothing queued");
        assert_eq!(dropped(), before, "no drop to report");
        assert!(
            input("S", None, &[0xF8, 0x90, 0x68, 0x7F], 0),
            "a message among them is"
        );
        assert_eq!(take_input().len(), 1);
        set_claims(Claims::default());
    }

    /// Ruling 17: a surface port is taken whole; a learn takes channel
    /// messages of other ports; a map takes only its own messages, one at a
    /// time (a buffer of several is never taken as a whole, T5-1 carry).
    #[test]
    fn the_claims_take_surface_ports_learned_messages_and_a_waiting_learns() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        use core_model::learn::{LearnKind, LearnSource};
        let key = |n: &str| SourceKey::from(core_engine::input::port_key(n));
        claim_s(false, Vec::new());
        assert!(
            takes(key("S"), &[0xF0, 0x00, 0xF7]),
            "anything from a surface port"
        );
        assert!(!takes(key("Keys"), &[0xB0, 7, 1]));
        claim_s(true, Vec::new());
        assert!(
            takes(key("Keys"), &[0xB0, 7, 1]),
            "a waiting learn takes a CC"
        );
        assert!(
            !takes(key("Keys"), &[0x80, 60, 0]) && !takes(key("Keys"), &[0x90, 60, 0]),
            "not a note-off: a synth's note would hang (final review T8 m8)"
        );
        assert!(!takes(key("Keys"), &[0xF8]), "not a clock");
        let map = LearnMap {
            source: LearnSource {
                port: "Keys".into(),
                kind: LearnKind::Cc7 { channel: 0, cc: 7 },
            },
            target: AutomationTarget::StripFader(StripId(1)),
            mode: LearnMode::Absolute,
            pickup: true,
        };
        claim_s(false, vec![map]);
        assert!(takes(key("Keys"), &[0xB0, 7, 1]), "the learned CC");
        assert!(!takes(key("Keys"), &[0xB0, 8, 1]), "not another");
        assert!(!takes(key("Keys"), &[0x90, 60, 100]), "nor a note");
        assert!(
            !takes(key("Keys"), &[0xB0, 7, 1, 0xB0, 7, 2]),
            "a buffer of two is asked per message, never taken whole"
        );
        assert!(!takes(key("Pads"), &[0xB0, 7, 1]), "another port's CC 7");
        set_claims(Claims::default());
    }

    /// The keyboard's DAW port by its full name, and the short one an older
    /// build saved.
    const FULL: &str = "KONTROL S88 MK3 DAW";

    /// A registry whose transport has the port [`FULL`], not one named
    /// "DAW".
    fn with_daw_port() -> Registry {
        let mut r = registry();
        fake(&mut r).set_missing(vec!["DAW".into()]);
        fake(&mut r).add_named(FULL, "DAW");
        r
    }

    /// `surfaces.json` and learned controls saved short names before the
    /// full ones were shown: they connect to the port the name means, and
    /// to none (said in the state) once a second port has it. What is
    /// saved stays as it was.
    #[test]
    fn a_unit_saved_with_a_short_name_is_on_the_port_it_means() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = take_input();
        let mut r = with_daw_port();
        r.add(SurfaceKind::Mcu, "DAW".into(), "DAW".into(), None, now())
            .unwrap();
        assert!(r.units[0].connected);
        assert!(!fake(&mut r).take_sent(FULL).is_empty(), "greeted");
        r.publish();
        let daw = SourceKey {
            port: core_engine::input::port_key(FULL),
            short: Some(core_engine::input::port_key("DAW")),
            shared: None,
        };
        assert!(takes(daw, &[0x90, 60, 100]), "kept out of the lanes");
        assert!(!takes(SourceKey { short: None, ..daw }, &[0x90, 60, 100]));
        // The Play button, pressed: routed to the unit.
        assert!(!input(FULL, None, &[0x90, 0x5E, 0x7F], 0));
        assert!(input(FULL, Some("DAW"), &[0x90, 0x5E, 0x7F], 0));
        let acts = r.route(0, &|_| None);
        assert!(acts.iter().any(|a| a.unit.is_some()), "{acts:?}");
        let problems = |r: &Registry| {
            let mut p = r.state(false).problems;
            // Other tests fill the process's queue.
            p.retain(|l| !l.contains("were dropped"));
            p
        };
        assert!(problems(&r).is_empty());

        fake(&mut r).add_named("Small Box DAW", "DAW");
        r.refresh_and_check(now());
        assert!(!r.units[0].connected, "it could be either");
        assert_eq!(
            problems(&r),
            ["surface 0: more than one MIDI port is named “DAW”; \
              remove the surface and add it again"]
        );
        let saved = serde_json::to_string(&r.file()).unwrap();
        assert!(saved.contains(r#""input":"DAW""#), "{saved}");

        // Learned controls: a map and its feedback.
        let mut r = with_daw_port();
        r.set_maps(daw_maps());
        assert!(takes(daw, &[0xB0, 7, 1]));
        assert!(!takes(daw, &[0xB0, 8, 1]));
        assert!(input(FULL, Some("DAW"), &[0xB0, 7, 64], 0));
        let acts = r.route(0, &|_| Some(0.0));
        assert_eq!(acts.len(), 1, "{acts:?}");
        assert!(problems(&r).is_empty());
        // Shared: said once for the port, however many are learned on it,
        // and their messages are still no track's.
        r.commands.push(CommandEntry {
            source: daw_maps().remove(0).source,
            mode: LearnMode::Absolute,
            command: "transport.play".into(),
        });
        fake(&mut r).add_named("Small Box DAW", "DAW");
        assert_eq!(
            problems(&r),
            ["learned controls: more than one MIDI port is named “DAW”; \
              learn the controls of “DAW” again"]
        );
        let shared = SourceKey {
            short: None,
            shared: daw.short,
            ..daw
        };
        assert!(takes(shared, &[0xB0, 7, 1]));
        assert!(!takes(shared, &[0xB0, 8, 1]));
        let mut r = with_daw_port();
        r.set_maps(daw_maps());
        let due = Due {
            units: Vec::new(),
            visible: BTreeSet::new(),
            plugin: false,
            page: false,
            mapper: true,
        };
        r.feedback(now(), &due, &view(), &|_| Some(0.5));
        assert_eq!(fake(&mut r).take_sent(FULL), [vec![0xB0, 7, 64]]);
        set_claims(Claims::default());
    }

    /// The port's other name does not let a second unit onto it.
    #[test]
    fn a_unit_cannot_take_a_used_port_by_its_other_name() {
        let mut r = with_daw_port();
        r.add(SurfaceKind::Mcu, "DAW".into(), "DAW".into(), None, now())
            .unwrap();
        let mut add = |i: &str, o: &str| {
            r.add(SurfaceKind::Hui, i.into(), o.into(), None, now())
                .map_err(|e| e.to_string())
        };
        for (i, o) in [(FULL, "Free"), ("Free", FULL)] {
            let e = add(i, o).unwrap_err();
            assert!(e.contains("is used by surface 0"), "{e}");
        }
        assert!(add("Free", "Free").is_ok());
    }

    /// A control learned again arrives by the port's full name: it replaces
    /// what was learned under the short one instead of doubling it.
    #[test]
    fn a_control_learned_again_replaces_its_short_named_one() {
        use core_model::learn::{LearnKind, LearnSource};
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let cc = |cc| LearnKind::Cc7 { channel: 0, cc };
        let mut r = with_daw_port();
        r.session_maps.insert(7, daw_maps());
        let mut learn = |what: LearnFor, n: u8| {
            r.start_learn(7, what, "Learned".into());
            let t0 = now();
            let l = &mut r.learn.as_mut().unwrap().learner;
            l.feed(FULL, &[0xB0, n, 64], t0);
            let l = r.decide(7, t0 + Duration::from_millis(301));
            l.map(|l| l.source)
        };
        let t = LearnFor::Target(AutomationTarget::StripPan(StripId(1)));
        let source = |port: &str, n| LearnSource {
            port: port.into(),
            kind: cc(n),
        };
        assert_eq!(learn(t.clone(), 7), Some(source("DAW", 7)));
        // A control nothing was learned for: by the full name.
        assert_eq!(learn(t, 8), Some(source(FULL, 8)));
        set_claims(Claims::default());
    }

    /// CC 7 on channel 1 of the port saved as "DAW", to strip 1's fader.
    fn daw_maps() -> Vec<LearnMap> {
        use core_model::learn::{LearnKind, LearnSource};
        vec![LearnMap {
            source: LearnSource {
                port: "DAW".into(),
                kind: LearnKind::Cc7 { channel: 0, cc: 7 },
            },
            target: AutomationTarget::StripFader(StripId(1)),
            mode: LearnMode::Absolute,
            pickup: false,
        }]
    }

    /// One learned command on "Pads", saved with no surface.
    fn play_on_pads() -> CommandEntry {
        use core_model::learn::{LearnKind, LearnSource};
        CommandEntry {
            source: LearnSource {
                port: "Pads".into(),
                kind: LearnKind::Cc7 { channel: 0, cc: 20 },
            },
            mode: LearnMode::Absolute,
            command: "transport.play".into(),
        }
    }

    /// A learned command with no surface is heard from launch: loading
    /// `surfaces.json` makes the transport and refreshes it.
    #[test]
    fn learned_commands_alone_make_the_transport_at_launch() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut saved = Registry::new();
        saved.commands.push(play_on_pads());
        std::fs::write(&path, serde_json::to_string(&saved.file()).unwrap()).unwrap();
        let mut r = Registry::new();
        assert!(r.ports.is_none());
        let t = now();
        r.load_from(&path, t);
        assert_eq!(r.commands.len(), 1, "the command is read");
        assert!(r.ports.is_some(), "the transport is made");
        assert_eq!(r.checked, Some(t), "and refreshed");
        set_claims(Claims::default());
    }

    /// `service` on a registry with no unit, then 2 s later: the first
    /// makes the transport, the second refreshes it.
    fn serviced_twice(r: &mut Registry) {
        assert!(r.ports.is_none());
        let t = now();
        r.service(t);
        assert!(r.ports.is_some(), "the transport is made");
        assert_eq!(r.checked, Some(t));
        let later = t + PORT_CHECK;
        r.service(later);
        assert_eq!(r.checked, Some(later), "refreshed every 2 s");
    }

    /// The focused song's learned controls are heard with no surface.
    #[test]
    fn learned_controls_alone_make_the_transport() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut r = Registry::new();
        r.focus(7, daw_maps());
        serviced_twice(&mut r);
        set_claims(Claims::default());
    }

    /// A background song holding the engine: its learned controls keep
    /// their messages out of its lanes, so they are heard too.
    #[test]
    fn an_unfocused_sessions_controls_make_it_too() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut r = Registry::new();
        r.session_maps.insert(9, daw_maps());
        assert!(r.focus.is_none() && r.maps.is_empty());
        serviced_twice(&mut r);
        set_claims(Claims::default());
    }

    /// Nothing to hear: no transport is made (no MIDI client at launch).
    #[test]
    fn nothing_to_hear_makes_no_transport() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            serde_json::to_string(&Registry::new().file()).unwrap(),
        )
        .unwrap();
        let mut r = Registry::new();
        r.load_from(&path, now());
        assert!(r.loaded);
        r.service(now());
        r.service(now() + PORT_CHECK);
        assert!(r.ports.is_none());
        assert!(r.checked.is_none());
        set_claims(Claims::default());
    }

    /// A keyboard saved on its Main port is not driven, so it alone hears
    /// nothing: no transport is made at launch or by the port check (the
    /// merge of slice 10r's learned-command transport with slice s88). Its
    /// port is not claimed, so its keys reach the tracks and step entry's
    /// played notes (which skip what [`takes`] takes).
    #[test]
    fn a_keyboard_not_driven_alone_makes_no_transport() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let main = "KONTROL S88 MK3 Main";
        let text = serde_json::json!({
            "version": 1,
            "surfaces": [
                {"id": 1, "kind": "kontrol_mk3", "input": main, "output": main, "position": 0},
            ],
            "commands": [],
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, text.to_string()).unwrap();
        let mut r = Registry::new();
        r.load_from(&path, now());
        assert_eq!(r.units.len(), 1, "the keyboard is kept");
        assert!(r.units.iter().all(|u| u.disabled), "and not driven");
        let key = SourceKey::from(core_engine::input::port_key(main));
        assert!(!takes(key, &[0x90, 60, 100]), "its keys are not taken");
        r.service(now());
        r.service(now() + PORT_CHECK);
        assert!(r.ports.is_none());
        assert!(r.checked.is_none());
        set_claims(Claims::default());
    }

    /// Final review N4: a target learn that decided keeps its control's
    /// messages out of the lanes until the project's map takes over, or
    /// the learn fails.
    #[test]
    fn a_decided_learn_claims_its_control_until_the_map_exists() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let key = |n: &str| SourceKey::from(core_engine::input::port_key(n));
        let mut r = registry();
        let t = AutomationTarget::StripFader(StripId(1));
        r.start_learn(7, LearnFor::Target(t), "Fader".into());
        let t0 = now();
        r.learn
            .as_mut()
            .unwrap()
            .learner
            .feed("Knobs", &[0xB0, 7, 64], t0);
        let l = r.decide(7, t0 + Duration::from_millis(301)).unwrap();
        assert!(
            takes(key("Knobs"), &[0xB0, 7, 65]),
            "the tail of the turn is taken"
        );
        assert!(!takes(key("Knobs"), &[0xB0, 8, 65]), "only its control");
        let map = LearnMap {
            source: l.source.clone(),
            target: l.target,
            mode: l.mode,
            pickup: true,
        };
        r.set_maps(vec![map]);
        r.set_maps(Vec::new());
        assert!(!takes(key("Knobs"), &[0xB0, 7, 65]), "the map took over");
        r.start_learn(7, LearnFor::Target(t), "Fader".into());
        r.learn
            .as_mut()
            .unwrap()
            .learner
            .feed("Knobs", &[0xB0, 7, 64], t0);
        let _ = r.decide(7, t0 + Duration::from_millis(301)).unwrap();
        assert!(takes(key("Knobs"), &[0xB0, 7, 65]));
        r.learn_failed(7);
        assert!(!takes(key("Knobs"), &[0xB0, 7, 65]), "a failed learn");
        set_claims(Claims::default());
    }

    /// Final review N5: a read error other than a missing file leaves the
    /// file where it is and the registry unloaded, so a save cannot
    /// replace the user's surfaces; the next load tries again.
    #[test]
    fn a_file_that_cannot_be_read_is_not_put_aside() {
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("vizdaw-surfaces-eio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A directory where the file should be: reading it fails.
        let path = dir.join(FILE);
        std::fs::create_dir_all(&path).unwrap();
        let mut r = registry();
        r.ensure_loaded_from(&path, now());
        assert!(path.is_dir(), "left where it is");
        assert!(!bad_file(&path).exists(), "not put aside");
        assert!(!r.loaded, "unloaded: a save would lose the file");
        assert!(
            r.problems.iter().any(|p| p.contains(FILE)),
            "{:?}",
            r.problems
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Final review T8 m5: the mixer's meter hold, unread for 250 ms (its
    /// window closed), starts again from the next take instead of keeping
    /// an old peak.
    #[test]
    fn an_unread_mixer_hold_does_not_keep_a_stale_peak() {
        use crate::mixer::{MeterRow, MixerLevels};
        let take = |peak: f32| MixerLevels {
            meters: vec![MeterRow {
                strip: 1,
                peak_l: peak,
                peak_r: peak,
            }],
            ..MixerLevels::empty()
        };
        let t0 = now();
        let ms = Duration::from_millis;
        let mut h = MeterHolds::default();
        h.fold(take(0.9), t0);
        let _ = h.take_mixer(t0);
        h.fold(take(0.8), t0 + ms(10));
        h.fold(take(0.1), t0 + ms(20));
        let read = h.take_mixer(t0 + ms(30)).unwrap();
        assert!((read.meters[0].peak_l - 0.8).abs() < 1e-6, "read: folded");
        h.fold(take(0.9), t0 + ms(40));
        h.fold(take(0.1), t0 + ms(300));
        let read = h.take_mixer(t0 + ms(310)).unwrap();
        assert!(
            (read.meters[0].peak_l - 0.1).abs() < 1e-6,
            "unread for 250 ms: the latest take, {read:?}"
        );
    }

    /// Task 7 review M4: nothing is saved before the file was read, so a
    /// unit added early cannot replace the user's surfaces.
    #[test]
    fn the_file_is_read_before_anything_is_saved() {
        // Loading rewrites the process's claims.
        let _g = CLAIMS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        let dir =
            std::env::temp_dir().join(format!("vizdaw-surfaces-guard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        std::fs::write(
            &path,
            r#"{"version": 1, "surfaces": [{"id": 0, "kind": "hui", "input": "a", "output": "b", "position": 0}]}"#,
        )
        .unwrap();
        let mut r = registry();
        assert!(!r.loaded);
        r.ensure_loaded_from(&path, now());
        assert_eq!(r.units.len(), 1, "the user's unit is read first");
        r.units.clear();
        r.ensure_loaded_from(&path, now());
        assert!(r.units.is_empty(), "read once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn problems_are_bounded_and_not_repeated() {
        let mut r = registry();
        for i in 0..40 {
            r.problem(format!("p{i}"));
            r.problem(format!("p{i}"));
        }
        assert_eq!(r.problems.len(), PROBLEM_LIMIT);
        assert_eq!(r.problems.last().map(String::as_str), Some("p39"));
    }

    #[test]
    fn a_file_is_checked_entry_by_entry() {
        let ok = r#"{"version": 1, "surfaces": [{"id": 3, "kind": "mcu_xt", "input": "a", "output": "b", "position": 2}], "commands": [{"source": {"port": "K", "kind": {"note": {"channel": 0, "note": 60}}}, "command": "transport.stop"}]}"#;
        let (units, kept, commands) = parse_file(ok).unwrap();
        assert!(kept.is_empty());
        assert_eq!(
            units.first().map(|u| (u.id.get(), u.position)),
            Some((3, 2))
        );
        assert_eq!(commands.len(), 1);
        for (bad, why) in [
            ("[]", "no version"),
            (
                r#"{"version": 1, "surfaces": [], "extra": 1}"#,
                "an unknown field",
            ),
            (
                r#"{"version": 1, "surfaces": [{"id": 0, "kind": "mcu_xt", "input": "a", "output": "b", "position": 4}]}"#,
                "position 4",
            ),
            (
                r#"{"version": 1, "surfaces": [{"id": 0, "kind": "hui", "input": "a", "output": "b", "position": 0}, {"id": 0, "kind": "hui", "input": "c", "output": "d", "position": 0}]}"#,
                "a duplicate ID",
            ),
            (
                r#"{"version": 1, "surfaces": [{"id": 16, "kind": "tape", "input": "a", "output": "b"}]}"#,
                "a kept entry with ID 16",
            ),
            (
                r#"{"version": 1, "surfaces": [{"id": 0, "kind": "hui", "input": "a", "output": "b", "position": 0}, {"id": 0, "kind": "tape", "input": "c", "output": "d"}]}"#,
                "a kept entry repeating a known entry's ID",
            ),
            (
                r#"{"version": 1, "surfaces": [{"id": 0, "kind": 5, "input": "a", "output": "b"}]}"#,
                "a kind that is not a string",
            ),
            (
                r#"{"version": 1, "surfaces": [{"id": 0, "input": "a", "output": "b"}]}"#,
                "an entry with no kind",
            ),
            (
                r#"{"version": 1, "surfaces": [{"id": 0, "kind": "tape", "input": "a", "output": "b"}, {"id": 1, "kind": "reel", "input": "a", "output": "c"}]}"#,
                "two kept entries sharing an input",
            ),
            (
                r#"{"version": 1, "surfaces": [{"id": 0, "kind": "hui", "input": "", "output": "b", "position": 0}]}"#,
                "an empty port",
            ),
            (
                r#"{"version": 1, "commands": [{"source": {"port": "K", "kind": {"note": {"channel": 0, "note": 60}}}, "command": "no.such"}]}"#,
                "an unknown command",
            ),
            (
                r#"{"version": 1, "commands": [{"source": {"port": "K", "kind": {"note": {"channel": 16, "note": 60}}}, "command": "transport.stop"}]}"#,
                "channel 16",
            ),
            (
                r#"{"version": 1, "commands": [{"source": {"port": "K", "kind": {"note": {"channel": 0, "note": 60}}}, "command": "automation.gesture"}]}"#,
                "a command no key can run (Task 7 review M6)",
            ),
        ] {
            assert!(parse_file(bad).is_err(), "{why}");
        }
        let many = |n: usize| {
            let entries: Vec<_> = (0..n)
                .map(|i| {
                    let kind = if i < 3 { "tape" } else { "hui" };
                    serde_json::json!({
                        "id": i, "kind": kind, "input": format!("i{i}"),
                        "output": format!("o{i}"), "position": 0
                    })
                })
                .collect();
            serde_json::json!({ "version": 1, "surfaces": entries }).to_string()
        };
        assert!(parse_file(&many(16)).is_ok(), "16 entries are fine");
        assert!(
            parse_file(&many(17)).is_err(),
            "17 entries, three of them kept"
        );
        // An unknown kind is kept, not refused (controller ruling K-0).
        let tape = r#"{"version": 1, "surfaces": [{"id": 0, "kind": "tape", "input": "a", "output": "b"}]}"#;
        let (units, kept, _) = parse_file(tape).unwrap();
        assert!(units.is_empty());
        assert_eq!(
            kept.iter()
                .map(|k| (k.id.get(), k.kind.as_str()))
                .collect::<Vec<_>>(),
            vec![(0, "tape")]
        );
        // A known entry on a port a kept entry uses is kept too (fold check M-6).
        let shared = r#"{"version": 1, "surfaces": [{"id": 0, "kind": "tape", "input": "a", "output": "b"}, {"id": 1, "kind": "hui", "input": "a", "output": "c", "position": 0}]}"#;
        let (units, kept, _) = parse_file(shared).unwrap();
        assert!(units.is_empty());
        assert_eq!(kept.len(), 2);
        let second = kept.get(1).unwrap();
        assert_eq!(second.kind, "hui");
        assert!(
            second.problem.contains("also used by surface 0"),
            "{}",
            second.problem
        );
    }

    /// Review I1: a known MCU or XT kept for a shared port (M-6) still holds
    /// its group slot and position, so what this build saves loads again.
    #[test]
    fn a_kept_mcu_still_holds_its_group_slot_and_position() {
        let text = r#"{"version": 1, "surfaces": [
            {"id": 0, "kind": "mcu", "input": "X", "output": "M Out", "position": 0},
            {"id": 3, "kind": "future_box", "input": "X", "output": "X"}]}"#;
        let (units, kept, _) = parse_file(text).unwrap();
        assert!(units.is_empty());
        let mut r = registry();
        r.kept = kept;
        let add = |r: &mut Registry, k, p| r.add(k, "A".into(), "B".into(), p, now());
        assert!(add(&mut r, SurfaceKind::Mcu, None).is_err(), "a second MCU");
        assert!(
            add(&mut r, SurfaceKind::McuXt, Some(0)).is_err(),
            "its position"
        );
        let id = add(&mut r, SurfaceKind::McuXt, Some(1)).unwrap();
        assert_eq!(id.get(), 1);
        let saved = serde_json::to_string(&r.file()).unwrap();
        let (units, kept, _) = parse_file(&saved).unwrap();
        assert_eq!((units.len(), kept.len()), (1, 2), "every entry survives");
    }
}
