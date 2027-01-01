//! The looper's panel apart from drawing (looper design, "The panel"):
//! [`LooperPanel::of`] turns what the song holds ([`LooperRow`]) and what
//! the loops do now ([`LooperLive`]) into every text, state, enabled flag
//! and ring shape. No colour is named here: an [`Ink`] is a role the
//! drawing side reads from the current theme.
//!
//! Each control carries its [`Action`]; [`command`] is the command it runs.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;
use std::time::Instant;

use core_control::registry::ArgValue;
use core_dsp::looper::meet_beats;
use core_model::looper::{LOOPER_ID, LoopStopAt, LoopUnit};
use vizdaw_ffi::edit::MonitorModeRow;
use vizdaw_ffi::looper::{
    LoopOutputChoice, LoopOutputRow, LooperInputRow, LooperLoopRow, LooperRow, LooperView,
};
use vizdaw_ffi::snapshot::{PluginFormatTag, SlotRow};

use crate::app_icon::AppIcon;
use crate::mixer::{MixerMath, SendLabels, StripEntry};
use crate::plugin_window::HEADER_HEIGHT;

mod commands;

pub use commands::{
    ActiveLooper, CHOOSE_FIRST, LooperPlace, host_ns, is_command, made_text, run, run_key,
};
pub(crate) use commands::{Loopers, run_command};
pub use core_dsp::looper::{LoopId, LoopState, LoopView, Press};

/// The panel's size in points, under the window's header.
pub const BODY: (f64, f64) = (760., 474.);
/// The window's content size, header included.
pub const CONTENT: (f64, f64) = (BODY.0, BODY.1 + HEADER_HEIGHT);
/// How long Stop is held to clear both loops.
pub const HOLD_TO_CLEAR: std::time::Duration = std::time::Duration::from_secs(1);
/// The most bars or beats a length can be set to here.
pub const MAX_COUNT: u16 = 32;
/// The alert of a refused looper command.
pub const LOOPER_FAILED: &str = "Looper Failed";

/// A ring's side in points; its shapes are in this square.
pub const RING: f32 = 220.;
/// The disc a ring is drawn on, and the part of its square to press.
const DISC: f32 = 108.;
/// The peaks round one layer's ring.
pub const PEAKS: usize = 72;
/// The most layers drawn; the card's count says how many there are.
const RINGS: usize = 4;
/// The most beats marked on the rim.
const MAX_TICKS: u32 = 64;
/// A layer's ring while its loop is stopped.
const FAINT: f32 = 0.45;
/// Once round, in seconds, while recording to an unknown end.
const SWEEP: f64 = 8.;

/// One layer's loudness round the loop: [`PEAKS`] equal parts from the
/// loop's start as it plays forward, each its highest level, 0 to 1.
pub type LayerPeaks = Arc<[f32; PEAKS]>;

/// What a looper does right now.
#[derive(Debug, Clone)]
pub struct LooperLive {
    /// The loop store's view.
    pub view: LooperView,
    /// Loops whose audio is still being made ready.
    pub loading: [bool; 2],
    /// The peaks of each loop's layers that sound, oldest first.
    pub peaks: [Vec<LayerPeaks>; 2],
    /// The loop pressed last, while this is the active looper.
    pub armed: Option<LoopId>,
}

impl PartialEq for LooperLive {
    /// Peaks are the same bit for bit: one that is no number would never
    /// equal itself, and the panel would be made again at every tick.
    fn eq(&self, other: &LooperLive) -> bool {
        let bits = |p: &LayerPeaks| p.map(f32::to_bits);
        let same = |(a, b): (&LayerPeaks, &LayerPeaks)| Arc::ptr_eq(a, b) || bits(a) == bits(b);
        self.view == other.view
            && self.loading == other.loading
            && self.armed == other.armed
            && self
                .peaks
                .iter()
                .zip(&other.peaks)
                .all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(same))
    }
}

impl From<LooperView> for LooperLive {
    /// No peaks, not the active looper.
    fn from(view: LooperView) -> LooperLive {
        LooperLive {
            view,
            loading: view.loading,
            peaks: [vec![], vec![]],
            armed: None,
        }
    }
}

/// Whether `slot` holds the built-in looper.
pub fn is_looper(slot: &SlotRow) -> bool {
    slot.plugin.format == PluginFormatTag::Builtin && slot.plugin.id == LOOPER_ID
}

/// What a control does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    /// The loop button.
    Loop(LoopId),
    Stop,
    Clear(LoopId),
    ClearAll,
    UndoLayer(LoopId),
    RedoLayer(LoopId),
    Reverse(LoopId),
    Half(LoopId),
    /// `split`: one track per layer.
    ToTrack {
        loop_: LoopId,
        split: bool,
    },
    SetLength {
        loop_: LoopId,
        unit: LoopUnit,
        count: u16,
    },
    SetLevel {
        loop_: LoopId,
        db: f64,
    },
    SetOutput {
        loop_: LoopId,
        to: LoopOutputRow,
    },
    /// A new bus, and the loop goes there.
    NewBus(LoopId),
    TakeTurns(bool),
    StopAt(LoopStopAt),
    WithSong(bool),
    /// The input's track is monitored always.
    Listen(LooperInputRow),
}

/// A command a control sends.
#[derive(Debug, Clone, PartialEq)]
pub struct LooperCommand {
    pub id: &'static str,
    pub args: Vec<(String, ArgValue)>,
    /// When it was pressed.
    pub at: Instant,
    /// A level drag goes on: this value and those up to the next command
    /// that is not `more` are one undo step.
    pub more: bool,
}

/// The number a command names loop `id` by.
fn number(id: LoopId) -> u8 {
    match id {
        LoopId::One => 1,
        LoopId::Two => 2,
    }
}

/// How commands write a length's unit.
fn unit_name(unit: LoopUnit) -> &'static str {
    match unit {
        LoopUnit::Bars => "bars",
        LoopUnit::Beats => "beats",
        LoopUnit::Free => "free",
    }
}

/// How commands write Stop At.
fn stop_name(at: LoopStopAt) -> &'static str {
    match at {
        LoopStopAt::Now => "now",
        LoopStopAt::LoopEnd => "loop_end",
        LoopStopAt::Fade => "fade",
    }
}

/// How commands name an output: its `to`, and its `bus`.
fn output_name(to: LoopOutputRow) -> (&'static str, Option<u64>) {
    match to {
        LoopOutputRow::Channel => ("channel", None),
        LoopOutputRow::Master => ("master", None),
        LoopOutputRow::Bus(b) => ("bus", Some(b)),
    }
}

/// The arguments of an output.
fn output_args(to: LoopOutputRow) -> impl Iterator<Item = (String, ArgValue)> {
    let (to, bus) = output_name(to);
    let bus = bus.map(|b| ("bus".to_owned(), ArgValue::Int(b as i64)));
    std::iter::once(("to".to_owned(), ArgValue::Text(to.to_owned()))).chain(bus)
}

/// [`Action::NewBus`]. Not the registered command of this name, which knows
/// only `strip` and `name`: with the looper's `slot` and its `loop`, which
/// only the panel gives it, [`run`] makes the bus and sends the loop there in
/// one call. No other way in understands that form.
const NEW_BUS: &str = "mixer.new_bus";

/// The command `action` runs on the looper in slot `slot`, pressed `at`.
pub fn command(slot: u64, action: Action, at: Instant) -> LooperCommand {
    let int = |name: &str, v: i64| (name.to_owned(), ArgValue::Int(v));
    let text = |name: &str, v: &str| (name.to_owned(), ArgValue::Text(v.to_owned()));
    let of = |id: LoopId| vec![int("loop", number(id).into())];
    let option = |name: &str, v: &str| {
        (
            "looper.set_option",
            vec![text("option", name), text("value", v)],
        )
    };
    let on_off = |on: bool| if on { "on" } else { "off" };
    let (id, mut args) = match action {
        Action::Loop(LoopId::One) => ("looper.loop_1", vec![]),
        Action::Loop(LoopId::Two) => ("looper.loop_2", vec![]),
        Action::Stop => ("looper.stop", vec![]),
        Action::Clear(l) => ("looper.clear", of(l)),
        Action::ClearAll => ("looper.clear_all", vec![]),
        Action::UndoLayer(l) => ("looper.undo_layer", of(l)),
        Action::RedoLayer(l) => ("looper.redo_layer", of(l)),
        Action::Reverse(l) => ("looper.reverse", of(l)),
        Action::Half(l) => ("looper.half", of(l)),
        Action::ToTrack { loop_, split } => {
            let mut args = of(loop_);
            args.push(("split".to_owned(), ArgValue::Flag(split)));
            ("looper.to_track", args)
        }
        Action::SetLength { loop_, unit, count } => {
            let mut args = of(loop_);
            args.extend([text("unit", unit_name(unit)), int("count", count.into())]);
            ("looper.set_length", args)
        }
        Action::SetLevel { loop_, db } => {
            let mut args = of(loop_);
            args.push(text("db", &format!("{db:.1}")));
            ("looper.set_level", args)
        }
        Action::SetOutput { loop_, to } => {
            let mut args = of(loop_);
            args.extend(output_args(to));
            ("looper.set_output", args)
        }
        Action::NewBus(l) => (NEW_BUS, of(l)),
        Action::TakeTurns(on) => option("take_turns", on_off(on)),
        Action::StopAt(at) => option("stop_at", stop_name(at)),
        Action::WithSong(on) => option("with_song", on_off(on)),
        Action::Listen(input) => (
            "lane.set_monitor",
            vec![
                int("seq", input.seq as i64),
                int("lane", input.lane as i64),
                text("mode", "input"),
            ],
        ),
    };
    if id.starts_with("looper.") || id == NEW_BUS {
        args.insert(0, int("slot", slot as i64));
    }
    LooperCommand {
        id,
        args,
        at,
        more: false,
    }
}

/// A button, or one of a choice.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    /// What a screen reader calls it.
    pub name: String,
    /// What it shows.
    pub text: &'static str,
    /// Lit: a switch that is on, the chosen one of a choice.
    pub on: bool,
    pub enabled: bool,
    pub action: Action,
}

impl Control {
    fn new(name: impl Into<String>, text: &'static str, action: Action) -> Control {
        Control {
            name: name.into(),
            text,
            on: false,
            enabled: true,
            action,
        }
    }

    fn on(self, on: bool) -> Control {
        Control { on, ..self }
    }

    fn enabled(self, enabled: bool) -> Control {
        Control { enabled, ..self }
    }
}

/// Buttons of which one is lit.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub name: String,
    pub items: Vec<Control>,
}

/// What a shape is drawn in: a role in the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// `readout.background`, `readout.text`.
    Back,
    Lit,
    /// `text.disabled`.
    Dim,
    /// `state.record`.
    Record,
    /// `meter.high`.
    Overdub,
    /// `control.send` for loop 1, `control.pan` for loop 2.
    Loop(LoopId),
}

/// A point of the ring's square, from its top left.
pub type Pt = (f32, f32);

/// Whether `at` in the ring's square is on its disc.
pub fn on_ring(at: Pt) -> bool {
    (at.0 - RING / 2.).hypot(at.1 - RING / 2.) <= DISC
}

/// One shape of a ring, round the square's centre.
#[derive(Debug, Clone, PartialEq)]
pub enum RingShape {
    /// A filled circle.
    Disc { radius: f32, ink: Ink },
    /// A circle's line.
    Rim {
        radius: f32,
        width: f32,
        ink: Ink,
        dashed: bool,
    },
    /// Straight lines, all alike.
    Lines {
        lines: Vec<[Pt; 2]>,
        width: f32,
        ink: Ink,
        alpha: f32,
        round: bool,
    },
}

/// A loop's level.
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    pub name: String,
    pub enabled: bool,
    /// The slider's place, 0 to 1.
    pub position: f64,
    /// Its value in words.
    pub text: String,
    loop_: LoopId,
}

impl Level {
    /// The level called `name` of loop `loop_`, at `db`.
    pub fn at(name: impl Into<String>, loop_: LoopId, db: f64) -> Level {
        Level {
            name: name.into(),
            enabled: true,
            position: MixerMath::fader_position(db),
            text: StripEntry::level_text(db),
            loop_,
        }
    }

    /// The action that puts the slider at `position`.
    pub fn action(&self, position: f64) -> Action {
        Action::SetLevel {
            loop_: self.loop_,
            db: MixerMath::fader_db(position.clamp(0., 1.)),
        }
    }

    /// Shows `position`, a drag's, instead of the song's.
    pub fn show(&mut self, position: f64) {
        let position = position.clamp(0., 1.);
        self.position = position;
        self.text = StripEntry::level_text(MixerMath::fader_db(position));
    }
}

/// Where a loop goes, and its menu.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopOutput {
    /// What a screen reader calls it: "Loop 1 output".
    pub name: String,
    /// "This channel", "Master", or the bus's name.
    pub title: String,
    /// What the card shows: "→ Echo".
    pub text: String,
    /// What it can be changed to; empty on Master, where there is nothing
    /// else.
    pub menu: Vec<OutputEntry>,
}

/// A line of an output's menu.
#[derive(Debug, Clone, PartialEq)]
pub enum OutputEntry {
    Choice {
        title: String,
        /// The one the loop goes to.
        on: bool,
        /// Why it cannot be chosen, if it cannot.
        why_not: Option<String>,
        action: Action,
    },
    Separator,
}

impl LoopOutput {
    fn of(title: &str, loop_: LoopId, now: LoopOutputRow, all: &[LoopOutputChoice]) -> LoopOutput {
        let choice = |o: &LoopOutputChoice| OutputEntry::Choice {
            title: o.title.clone(),
            on: o.to == now,
            why_not: (!o.allowed).then(|| format!("{} feeds this channel.", o.title)),
            action: Action::SetOutput { loop_, to: o.to },
        };
        let (buses, own): (Vec<_>, Vec<_>) =
            (all.iter()).partition(|o| matches!(o.to, LoopOutputRow::Bus(_)));
        let mut menu = vec![];
        if all.len() > 1 {
            menu.extend(own.into_iter().map(choice));
            menu.push(OutputEntry::Separator);
            if !buses.is_empty() {
                menu.extend(buses.into_iter().map(choice));
                menu.push(OutputEntry::Separator);
            }
            menu.push(OutputEntry::Choice {
                title: SendLabels::NEW_BUS.into(),
                on: false,
                why_not: None,
                action: Action::NewBus(loop_),
            });
        }
        let to = all.iter().find(|o| o.to == now);
        let to = to.map_or("This channel", |o| &o.title);
        LoopOutput {
            name: format!("{title} output"),
            title: to.to_owned(),
            text: format!("\u{2192} {to}"),
            menu,
        }
    }
}

/// One loop's card.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopCard {
    pub loop_: LoopId,
    /// "1" and "Loop 1".
    pub number: String,
    pub title: String,
    /// It was pressed last: the pedal's layer commands act on it.
    pub armed: bool,
    /// "3 layers".
    pub layers: String,
    /// Something to know about it, "Recorded at 120".
    pub notice: Option<String>,
    pub icon: AppIcon,
    /// The state, and what a press does.
    pub state: &'static str,
    pub hint: &'static str,
    /// The state's colour.
    pub ink: Ink,
    pub ring: Vec<RingShape>,
    /// The loop button.
    pub press: Control,
    pub undo: Control,
    pub redo: Control,
    pub reverse: Control,
    pub half: Control,
    pub to_track: Control,
    /// What To Track offers, for a loop with more than one layer; else the
    /// button sends at once.
    pub track_menu: Vec<Control>,
    pub clear: Control,
    /// Bars, Beats, Free.
    pub units: Choice,
    pub shorter: Control,
    pub longer: Control,
    /// "Auto", "3 bars", "2.1 sec".
    pub length: String,
    pub level: Level,
    pub output: LoopOutput,
}

impl LoopCard {
    /// The loop button's value for a screen reader.
    pub fn value(&self) -> String {
        let parts = [self.state, self.hint, &self.length, &self.layers];
        let mut all: Vec<&str> = parts.into_iter().filter(|s| !s.is_empty()).collect();
        all.extend(self.notice.as_deref());
        all.join(", ")
    }
}

/// All the panel shows.
#[derive(Debug, Clone, PartialEq)]
pub struct LooperPanel {
    /// When the loops line up.
    pub meet: String,
    /// The song's tempo.
    pub tempo: String,
    /// What the user should know about the looper.
    pub message: Option<String>,
    /// The message's button.
    pub listen: Option<Control>,
    pub cards: [LoopCard; 2],
    pub stop: Control,
    pub turns: Choice,
    pub stop_at: Choice,
    pub with_song: Choice,
}

impl LooperPanel {
    /// The panel of the looper `row` that does `live`.
    pub fn of(row: &LooperRow, live: &LooperLive) -> LooperPanel {
        let [one, two] = [LoopId::One, LoopId::Two].map(|id| Loop::of(id, row, live));
        let stop_at = |text, at| Control::new(text, text, Action::StopAt(at)).on(row.stop_at == at);
        let (message, listen) = message(row);
        LooperPanel {
            meet: meet_text(&one, &two, live.view.meet_beats),
            tempo: format!("{:.1} BPM", row.bpm),
            message,
            listen,
            stop: Control::new("Stop", "Stop", Action::Stop),
            turns: Choice {
                name: "Loops".into(),
                items: vec![
                    Control::new("Together", "Together", Action::TakeTurns(false))
                        .on(!row.take_turns),
                    Control::new("Take Turns", "Take Turns", Action::TakeTurns(true))
                        .on(row.take_turns),
                ],
            },
            stop_at: Choice {
                name: "Stop At".into(),
                items: vec![
                    stop_at("Now", LoopStopAt::Now),
                    stop_at("Loop End", LoopStopAt::LoopEnd),
                    stop_at("Fade", LoopStopAt::Fade),
                ],
            },
            with_song: Choice {
                name: "With Song".into(),
                items: vec![
                    Control::new("On", "On", Action::WithSong(true)).on(row.with_song),
                    Control::new("Off", "Off", Action::WithSong(false)).on(!row.with_song),
                ],
            },
            cards: [one.card(row), two.card(row)],
        }
    }

    /// What a screen reader is told when `before` became this: each loop
    /// whose state changed, or that has a new notice, and what is new to know
    /// about the looper.
    pub fn news_since(&self, before: &LooperPanel) -> Option<String> {
        let mut said = vec![];
        for (now, was) in self.cards.iter().zip(&before.cards) {
            let (state, notice) = (spoken(now), now.notice.as_ref());
            if state != spoken(was) {
                said.push(format!("{} {state}", now.title));
            }
            if let Some(n) = notice.filter(|n| Some(*n) != was.notice.as_ref()) {
                said.push(format!("{}: {n}", now.title));
            }
        }
        if self.message != before.message {
            said.extend(self.message.clone());
        }
        (!said.is_empty()).then(|| said.join(". "))
    }
}

/// A card's state as it is announced: a loop that is ending says how, and
/// the presses are not repeated.
fn spoken(c: &LoopCard) -> String {
    match c.hint {
        FINISHING | FADING | ENDS => c.hint.to_lowercase(),
        _ => c.state.to_lowercase(),
    }
}

const FINISHING: &str = "Finishing";
const FADING: &str = "Fading out";
const ENDS: &str = "Stops at loop end";

/// What the user should know about the looper, the worst first, and the
/// button that helps.
fn message(row: &LooperRow) -> (Option<String>, Option<Control>) {
    let errors = row.loops.iter().zip(["Loop 1", "Loop 2"]);
    let mut errors = errors.filter_map(|(l, name)| Some((name, l.file_error.as_ref()?)));
    if let Some((name, why)) = errors.next() {
        return (Some(format!("{name} is not saved: {why}")), None);
    }
    if row.not_hearing {
        let listen = row
            .input
            .filter(|i| i.monitoring != MonitorModeRow::Input)
            .map(|i| Control::new("Listen", "Listen", Action::Listen(i)));
        return (Some("Not hearing the input".into()), listen);
    }
    let own = "Put the looper on the input\u{2019}s own strip";
    (row.own_strip.then(|| own.into()), None)
}

/// "1 bar", "3 bars".
fn some(n: u32, unit: &str) -> String {
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// `beats` as bars of `per_bar`, if they are whole ones.
fn bars_or_beats(beats: u32, per_bar: u32) -> String {
    if per_bar > 0 && beats % per_bar == 0 {
        some(beats / per_bar, "bar")
    } else {
        some(beats, "beat")
    }
}

/// The header's text.
fn meet_text(one: &Loop, two: &Loop, meet: Option<u32>) -> String {
    if one.shown == 0 && two.shown == 0 {
        return "No loops yet".into();
    }
    if one.shown == 0 || two.shown == 0 {
        return "Ready".into();
    }
    if one.beats.is_none() || two.beats.is_none() {
        return "Free: not in step".into();
    }
    // The engine knows only when the loops it has meet.
    let meet = if one.from_song || two.from_song {
        meet_beats(one.beats, two.beats)
    } else {
        meet
    };
    match meet {
        Some(beats) if !one.late && !two.late => {
            // Bars mean something only if both loops have the same ones.
            let same = one.per_bar == two.per_bar;
            let per_bar = if same { one.per_bar } else { 0 };
            format!("Meet every {}", bars_or_beats(beats, per_bar))
        }
        _ => "Not in step".into(),
    }
}

/// One loop as the song and the engine have it together.
struct Loop<'a> {
    id: LoopId,
    row: &'a LooperLoopRow,
    view: LoopView,
    peaks: &'a [LayerPeaks],
    loading: bool,
    armed: bool,
    /// Recorded at another tempo than the song's.
    late: bool,
    state: LoopState,
    /// The engine does not have it, or not yet: it is as the song says.
    from_song: bool,
    layers: u16,
    shown: u16,
    /// Its length in beats as it sounds, if it is recorded and not free.
    beats: Option<u32>,
    per_bar: u32,
    /// The length in seconds as it sounds; while recording, so far.
    seconds: Option<f64>,
}

impl<'a> Loop<'a> {
    fn of(id: LoopId, row: &'a LooperRow, live: &'a LooperLive) -> Loop<'a> {
        let at = usize::from(number(id)) - 1;
        let (view, loop_) = (live.view.loops[at], &row.loops[at]);
        let loading = live.loading[at];
        // The engine is ahead of the song by the time a file takes, so a
        // loop only the song has was just cleared, unless the engine could
        // not take it: none runs, it still loads, or its audio is gone.
        let cannot = row.sample_rate <= 0. || loop_.missing;
        let from_song = loop_.shown > 0 && (loading || (cannot && view.state == LoopState::Empty));
        let half = if loop_.half { 2 } else { 1 };
        Loop {
            id,
            row: loop_,
            view,
            peaks: &live.peaks[at],
            loading,
            armed: live.armed == Some(id),
            late: live.view.out_of_tempo[at],
            state: if from_song {
                LoopState::Stopped
            } else {
                view.state
            },
            from_song,
            layers: if from_song { loop_.layers } else { view.layers },
            shown: if from_song { loop_.shown } else { view.shown },
            beats: if from_song {
                loop_.beats.map(|b| b.saturating_mul(half))
            } else {
                view.len_beats
            },
            per_bar: loop_.beats_per_bar.into(),
            seconds: (row.sample_rate > 0. && !from_song)
                .then_some(view.frames as f64 / row.sample_rate),
        }
    }

    /// The beats set before recording.
    fn set_beats(&self) -> Option<u32> {
        let count = u32::from(self.row.count);
        match self.row.unit {
            _ if count == 0 => None,
            LoopUnit::Bars => Some(count * self.per_bar),
            LoopUnit::Beats => Some(count),
            LoopUnit::Free => None,
        }
    }

    fn length(&self) -> String {
        if self.shown > 0 {
            return match (self.beats, self.seconds) {
                (Some(b), _) if self.row.unit == LoopUnit::Bars => bars_or_beats(b, self.per_bar),
                (Some(b), _) => some(b, "beat"),
                (None, Some(s)) => format!("{s:.1} sec"),
                (None, None) => "As played".into(),
            };
        }
        match (self.row.unit, u32::from(self.row.count)) {
            (LoopUnit::Free, _) => "As played".into(),
            (_, 0) => "Auto".into(),
            (LoopUnit::Bars, n) => some(n, "bar"),
            (LoopUnit::Beats, n) => some(n, "beat"),
        }
    }

    /// Its icon, state, what a press does, and the state's colour.
    fn face(&self, row: &LooperRow) -> (AppIcon, &'static str, &'static str, Ink) {
        if self.loading {
            return (AppIcon::Loop, "Loading", "", Ink::Dim);
        }
        match self.state {
            LoopState::Empty => (AppIcon::Record, "Empty", "Press to record", Ink::Dim),
            LoopState::Waiting => (
                AppIcon::Recording,
                "Waiting",
                "Press to cancel",
                Ink::Record,
            ),
            LoopState::Recording => (
                AppIcon::Recording,
                "Recording",
                "Press to loop",
                Ink::Record,
            ),
            LoopState::Finishing => (AppIcon::Recording, "Recording", FINISHING, Ink::Record),
            LoopState::Playing => (AppIcon::Loop, "Playing", "Press to overdub", Ink::Lit),
            LoopState::Overdubbing => (
                AppIcon::RecordOverdub,
                "Overdub",
                "Press to keep",
                Ink::Overdub,
            ),
            LoopState::Ending => {
                let how = if row.stop_at == LoopStopAt::Fade {
                    FADING
                } else {
                    ENDS
                };
                (AppIcon::Loop, "Playing", how, Ink::Lit)
            }
            LoopState::Stopped => {
                let on = self.view.on && row.with_song && !self.from_song;
                let hint = if on {
                    "Starts with song"
                } else {
                    "Press to play"
                };
                (AppIcon::Play, "Stopped", hint, Ink::Dim)
            }
        }
    }

    /// What to know about it, the worst first.
    fn notice(&self) -> Option<String> {
        if self.row.file_error.is_some() {
            Some("Not saved".into())
        } else if self.row.missing {
            Some("Missing audio".into())
        } else if self.row.full {
            Some("Full".into())
        } else if self.late {
            // One decimal, and none for a whole number.
            let bpm = (self.view.bpm * 10.).round() / 10.;
            Some(format!("Recorded at {bpm}"))
        } else {
            None
        }
    }

    /// How far round the hand is, 0 to 1.
    fn hand(&self) -> Option<f32> {
        if self.loading || self.from_song || self.state == LoopState::Empty {
            return None;
        }
        let open_end = self.state == LoopState::Recording && self.set_beats().is_none();
        let at = match self.seconds {
            Some(s) if open_end => (s / SWEEP).fract() as f32,
            _ => self.view.position,
        };
        Some(if self.row.reverse { 1. - at } else { at })
    }

    fn ring(&self, ink: Ink) -> Vec<RingShape> {
        let mut shapes = vec![
            RingShape::Disc {
                radius: DISC,
                ink: Ink::Back,
            },
            RingShape::Rim {
                radius: 101.,
                width: 5.,
                ink,
                dashed: self.state == LoopState::Empty,
            },
        ];
        let faint = self.loading || self.state == LoopState::Stopped;
        let shown = &self.peaks[..self.peaks.len().min(self.shown.into())];
        let newest = &shown[shown.len().saturating_sub(RINGS)..];
        // Four lie closer, so that the words inside keep clear of them.
        let (step, tall) = if newest.len() < RINGS {
            (10., 4.)
        } else {
            (7., 3.)
        };
        for (n, peaks) in newest.iter().enumerate() {
            let radius = 90. - n as f32 * step;
            let lines = peaks.iter().enumerate().map(|(i, peak)| {
                let half = if peak.is_finite() {
                    peak.clamp(0., 1.) * tall
                } else {
                    0.
                };
                spoke(i as f32 / PEAKS as f32, radius - half, radius + half)
            });
            shapes.push(RingShape::Lines {
                lines: lines.collect(),
                width: 2.2,
                ink: Ink::Loop(self.id),
                alpha: if faint { FAINT } else { 1. },
                round: false,
            });
        }
        let beats = self.beats.or_else(|| self.set_beats()).unwrap_or(0);
        if (1..=MAX_TICKS).contains(&beats) {
            shapes.push(RingShape::Lines {
                lines: (0..beats)
                    .map(|i| spoke(i as f32 / beats as f32, 97., 106.))
                    .collect(),
                width: 3.,
                ink: Ink::Back,
                alpha: 1.,
                round: false,
            });
        }
        if let Some(at) = self.hand() {
            shapes.push(RingShape::Lines {
                lines: vec![spoke(at, 70., 104.)],
                width: 3.,
                ink,
                alpha: 1.,
                round: true,
            });
        }
        shapes
    }

    fn card(&self, row: &LooperRow) -> LoopCard {
        let id = self.id;
        let (icon, state, hint, ink) = self.face(row);
        let title = format!("Loop {}", number(id));
        let ready = !self.loading;
        let recorded = ready && self.shown > 0;
        let empty = ready && self.state == LoopState::Empty;
        let (unit, count) = (self.row.unit, self.row.count);
        let named =
            |what: &str, text, action| Control::new(format!("{what} {title}"), text, action);
        let length = |unit, count| Action::SetLength {
            loop_: id,
            unit,
            count,
        };
        let units = [
            ("Bars", LoopUnit::Bars),
            ("Beats", LoopUnit::Beats),
            ("Free", LoopUnit::Free),
        ]
        .map(|(text, u)| {
            Control::new(format!("{title} {text}"), text, length(u, 0))
                .on(unit == u)
                .enabled(empty || (ready && unit == u))
        });
        let counted = empty && unit != LoopUnit::Free;
        let to_track = |split| Action::ToTrack { loop_: id, split };
        let track_menu = if recorded && self.shown > 1 {
            let each = "One Track per Layer";
            vec![
                Control::new("Mixed", "Mixed", to_track(false)),
                Control::new(each, each, to_track(true)),
            ]
        } else {
            vec![]
        };
        LoopCard {
            loop_: id,
            number: number(id).to_string(),
            armed: self.armed,
            layers: some(self.shown.into(), "layer"),
            notice: self.notice(),
            icon,
            state,
            hint,
            ink,
            ring: self.ring(ink),
            press: Control::new(title.clone(), "", Action::Loop(id)).enabled(ready),
            undo: named("Undo Layer of", "Undo", Action::UndoLayer(id))
                .enabled(recorded && self.shown > 1),
            redo: named("Redo Layer of", "Redo", Action::RedoLayer(id))
                .enabled(recorded && self.layers > self.shown),
            reverse: named("Reverse", "Reverse", Action::Reverse(id))
                .on(self.row.reverse)
                .enabled(recorded),
            half: named("Half Speed of", "Half", Action::Half(id))
                .on(self.row.half)
                .enabled(recorded),
            to_track: named("To Track:", "To Track", to_track(false)).enabled(recorded),
            track_menu,
            clear: named("Clear", "Clear", Action::Clear(id)).enabled(ready && !empty),
            units: Choice {
                name: format!("{title} Length"),
                items: units.into(),
            },
            shorter: named("Shorten", "\u{2212}", length(unit, count.saturating_sub(1)))
                .enabled(counted && count > 0),
            longer: named("Lengthen", "+", length(unit, count.saturating_add(1)))
                .enabled(counted && count < MAX_COUNT),
            length: self.length(),
            level: Level {
                enabled: ready,
                ..Level::at(format!("{title} Level"), id, f64::from(self.row.level_db))
            },
            output: LoopOutput::of(&title, id, self.row.output, &row.outputs),
            title,
        }
    }
}

/// The line on the radius `at` (0 to 1, clockwise from the top) between
/// two distances from the centre.
fn spoke(at: f32, from: f32, to: f32) -> [Pt; 2] {
    let (sin, cos) = (at * TAU - FRAC_PI_2).sin_cos();
    [from, to].map(|r| (RING / 2. + cos * r, RING / 2. + sin * r))
}
