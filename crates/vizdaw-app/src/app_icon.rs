//! The icon table: every icon VizDAW draws, the role it has in
//! symbiotic-design, and the MIT file (a copy, under `assets/icons/`) that
//! draws it. Cases may share a file (Co-Producer's tab and its badge). An
//! official build draws three of them from the owner's brand glyphs
//! instead, which are all rights reserved and never in this repo
//! (`build.rs`).

use vizdaw_ffi::edit::MonitorModeRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::editor::Tool;
use crate::select_modify::{CurveKind, WaveKind};
use crate::strip_chart::{LineCurve, ShapeKind};

/// Written by `build.rs`.
mod brand {
    include!(concat!(env!("OUT_DIR"), "/brand.rs"));
}

/// Whether this build has the owner's brand glyphs.
pub use brand::BRANDED;

/// The two icon sets of symbiotic-design that are MIT-licensed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconSet {
    Standard,
    Angular,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppIcon {
    Warning,
    Problem,
    Fault,
    FaultIndicator,
    Info,
    Mixer,
    Add,
    Remove,
    Confirm,
    Close,
    ZoomIn,
    ZoomOut,
    Audio,
    DrumGrid,
    PianoRoll,
    List,
    Muted,
    Loop,
    Split,
    DiskSlow,
    Record,
    Recording,
    Expand,
    Collapse,
    MenuDown,
    Arrow,
    Pencil,
    Eraser,
    /// The arrangement's Split tool (`Split` is the view's split).
    SplitTool,
    /// The Strip Chart's Modify mode.
    Modify,
    LeftPane,
    BottomPane,
    RightPane,
    SettingsEditing,
    SettingsKeys,
    SettingsAudio,
    SettingsRecording,
    SettingsAutomation,
    SettingsSurfaces,
    SettingsAppearance,
    SettingsPlugins,
    SettingsCoProducer,
    /// After the name of a track or strip Co-Producer added.
    CoProducerBadge,
    Eq,
    Play,
    Stop,
    MidiLearn,
    ReturnToStart,
    Rewind,
    FastForward,
    AudioTrack,
    InstrumentTrack,
    MidiTrack,
    TempoInsert,
    MeterInsert,
    ShapeStraight,
    ShapeCurved,
    ShapeFlat,
    ShapeFree,
    ShapeRandom,
    ShapeOscillator,
    CurveStraight,
    CurveEaseIn,
    CurveEaseOut,
    CurveSCurve,
    WaveSine,
    WaveSquare,
    WaveTriangle,
    WaveSaw,
    RecordOverdub,
    RecordReplace,
    Follow,
    LoopRange,
    Exact,
    LaneBend,
    LaneExpression,
    LaneKeyboard,
    LaneTracks,
    OpenWindow,
    Fit,
    ListColumns,
    ListInsert,
    Select,
    SequenceNew,
    AddBus,
    Instruments,
    MonitorAuto,
    MonitorInput,
    MonitorOff,
    /// A locked track. Its file is a placeholder.
    Locked,
}

macro_rules! icon_file {
    (Standard, $name:literal) => {
        include_str!(concat!("../assets/icons/standard/", $name, ".svg"))
    };
    (Angular, $name:literal) => {
        include_str!(concat!("../assets/icons/angular/", $name, ".svg"))
    };
}

impl AppIcon {
    /// Every case, in the order of the enum.
    pub const ALL: &'static [AppIcon] = &[
        AppIcon::Warning,
        AppIcon::Problem,
        AppIcon::Fault,
        AppIcon::FaultIndicator,
        AppIcon::Info,
        AppIcon::Mixer,
        AppIcon::Add,
        AppIcon::Remove,
        AppIcon::Confirm,
        AppIcon::Close,
        AppIcon::ZoomIn,
        AppIcon::ZoomOut,
        AppIcon::Audio,
        AppIcon::DrumGrid,
        AppIcon::PianoRoll,
        AppIcon::List,
        AppIcon::Muted,
        AppIcon::Loop,
        AppIcon::Split,
        AppIcon::DiskSlow,
        AppIcon::Record,
        AppIcon::Recording,
        AppIcon::Expand,
        AppIcon::Collapse,
        AppIcon::MenuDown,
        AppIcon::Arrow,
        AppIcon::Pencil,
        AppIcon::Eraser,
        AppIcon::SplitTool,
        AppIcon::Modify,
        AppIcon::LeftPane,
        AppIcon::BottomPane,
        AppIcon::RightPane,
        AppIcon::SettingsEditing,
        AppIcon::SettingsKeys,
        AppIcon::SettingsAudio,
        AppIcon::SettingsRecording,
        AppIcon::SettingsAutomation,
        AppIcon::SettingsSurfaces,
        AppIcon::SettingsAppearance,
        AppIcon::SettingsPlugins,
        AppIcon::SettingsCoProducer,
        AppIcon::CoProducerBadge,
        AppIcon::Eq,
        AppIcon::Play,
        AppIcon::Stop,
        AppIcon::MidiLearn,
        AppIcon::ReturnToStart,
        AppIcon::Rewind,
        AppIcon::FastForward,
        AppIcon::AudioTrack,
        AppIcon::InstrumentTrack,
        AppIcon::MidiTrack,
        AppIcon::TempoInsert,
        AppIcon::MeterInsert,
        AppIcon::ShapeStraight,
        AppIcon::ShapeCurved,
        AppIcon::ShapeFlat,
        AppIcon::ShapeFree,
        AppIcon::ShapeRandom,
        AppIcon::ShapeOscillator,
        AppIcon::CurveStraight,
        AppIcon::CurveEaseIn,
        AppIcon::CurveEaseOut,
        AppIcon::CurveSCurve,
        AppIcon::WaveSine,
        AppIcon::WaveSquare,
        AppIcon::WaveTriangle,
        AppIcon::WaveSaw,
        AppIcon::RecordOverdub,
        AppIcon::RecordReplace,
        AppIcon::Follow,
        AppIcon::LoopRange,
        AppIcon::Exact,
        AppIcon::LaneBend,
        AppIcon::LaneExpression,
        AppIcon::LaneKeyboard,
        AppIcon::LaneTracks,
        AppIcon::OpenWindow,
        AppIcon::Fit,
        AppIcon::ListColumns,
        AppIcon::ListInsert,
        AppIcon::Select,
        AppIcon::SequenceNew,
        AppIcon::AddBus,
        AppIcon::Instruments,
        AppIcon::MonitorAuto,
        AppIcon::MonitorInput,
        AppIcon::MonitorOff,
        AppIcon::Locked,
    ];

    /// Role, set and the MIT file's text. No wildcard, so a new case is
    /// given all three.
    fn row(self) -> (&'static str, IconSet, &'static str) {
        use IconSet::{Angular, Standard};
        match self {
            AppIcon::Warning => ("status.warning", Standard, icon_file!(Standard, "warning")),
            AppIcon::Problem => (
                "status.problem",
                Standard,
                icon_file!(Standard, "alert-circle"),
            ),
            AppIcon::Fault => ("status.fault", Angular, icon_file!(Angular, "fault")),
            AppIcon::FaultIndicator => (
                "status.fault-indicator",
                Angular,
                icon_file!(Angular, "fault-indicator"),
            ),
            AppIcon::Info => ("status.info", Standard, icon_file!(Standard, "info")),
            AppIcon::Mixer => ("view.mixer", Standard, icon_file!(Standard, "mixer")),
            AppIcon::Add => ("edit.add", Standard, icon_file!(Standard, "add")),
            AppIcon::Remove => ("edit.remove", Angular, icon_file!(Angular, "remove")),
            AppIcon::Confirm => ("edit.confirm", Standard, icon_file!(Standard, "check")),
            AppIcon::Close => ("edit.close", Standard, icon_file!(Standard, "close")),
            AppIcon::ZoomIn => ("view.zoom-in", Angular, icon_file!(Angular, "zoom-in")),
            AppIcon::ZoomOut => ("view.zoom-out", Angular, icon_file!(Angular, "zoom-out")),
            AppIcon::Audio => ("input.audio", Angular, icon_file!(Angular, "audio")),
            AppIcon::DrumGrid => (
                "editor.drum-grid",
                Standard,
                icon_file!(Standard, "drum-grid"),
            ),
            AppIcon::PianoRoll => (
                "editor.piano-roll",
                Angular,
                icon_file!(Angular, "piano-roll"),
            ),
            AppIcon::List => ("editor.list", Standard, icon_file!(Standard, "list")),
            AppIcon::Muted => (
                "status.audio-muted",
                Standard,
                icon_file!(Standard, "speaker-off"),
            ),
            AppIcon::Loop => ("mode.loop", Standard, icon_file!(Standard, "loop")),
            AppIcon::Split => (
                "view.split",
                Standard,
                icon_file!(Standard, "split-stacked"),
            ),
            AppIcon::DiskSlow => (
                "status.disk-slow",
                Standard,
                icon_file!(Standard, "drive-warning"),
            ),
            AppIcon::Record => ("transport.record", Angular, icon_file!(Angular, "record")),
            AppIcon::Recording => (
                "transport.recording",
                Angular,
                icon_file!(Angular, "recording"),
            ),
            AppIcon::Expand => ("view.expand", Standard, icon_file!(Standard, "expand")),
            AppIcon::Collapse => ("view.collapse", Standard, icon_file!(Standard, "collapse")),
            AppIcon::MenuDown => ("nav.down", Standard, icon_file!(Standard, "chevron-down")),
            AppIcon::Arrow => ("tool.arrow", Standard, icon_file!(Standard, "pointer")),
            AppIcon::Pencil => ("tool.pencil", Standard, icon_file!(Standard, "pencil")),
            AppIcon::Eraser => ("tool.eraser", Standard, icon_file!(Standard, "eraser")),
            AppIcon::SplitTool => ("tool.split", Standard, icon_file!(Standard, "razor")),
            AppIcon::Modify => ("tool.modify", Standard, icon_file!(Standard, "modify")),
            AppIcon::LeftPane => (
                "view.left-pane",
                Standard,
                icon_file!(Standard, "left-pane"),
            ),
            AppIcon::BottomPane => (
                "view.bottom-pane",
                Standard,
                icon_file!(Standard, "bottom-pane"),
            ),
            AppIcon::RightPane => (
                "view.right-pane",
                Standard,
                icon_file!(Standard, "right-pane"),
            ),
            AppIcon::SettingsEditing => (
                "settings.editing",
                Standard,
                icon_file!(Standard, "editing"),
            ),
            AppIcon::SettingsKeys => (
                "settings.keys",
                Angular,
                icon_file!(Angular, "settings-keys"),
            ),
            AppIcon::SettingsAudio => (
                "settings.audio",
                Angular,
                icon_file!(Angular, "settings-audio"),
            ),
            AppIcon::SettingsRecording => (
                "settings.recording",
                Standard,
                icon_file!(Standard, "recording"),
            ),
            AppIcon::SettingsAutomation => (
                "settings.automation",
                Standard,
                icon_file!(Standard, "automation"),
            ),
            AppIcon::SettingsSurfaces => (
                "settings.surfaces",
                Standard,
                icon_file!(Standard, "surfaces"),
            ),
            AppIcon::SettingsAppearance => (
                "settings.appearance",
                Standard,
                icon_file!(Standard, "appearance"),
            ),
            AppIcon::SettingsPlugins => {
                ("settings.plugins", Standard, icon_file!(Standard, "plug"))
            }
            AppIcon::SettingsCoProducer | AppIcon::CoProducerBadge => (
                "app.co-producer",
                Standard,
                icon_file!(Standard, "co-producer"),
            ),
            AppIcon::Eq => ("mixer.eq", Standard, icon_file!(Standard, "eq")),
            AppIcon::Play => ("transport.play", Angular, icon_file!(Angular, "play")),
            AppIcon::Stop => ("transport.stop", Angular, icon_file!(Angular, "stop")),
            AppIcon::MidiLearn => (
                "control.midi-learn",
                Standard,
                icon_file!(Standard, "midi-learn"),
            ),
            AppIcon::ReturnToStart => (
                "transport.return-to-zero",
                Angular,
                icon_file!(Angular, "return-to-zero"),
            ),
            AppIcon::Rewind => ("transport.rewind", Angular, icon_file!(Angular, "rewind")),
            AppIcon::FastForward => (
                "transport.fast-forward",
                Angular,
                icon_file!(Angular, "fast-forward"),
            ),
            AppIcon::AudioTrack => ("track.audio", Standard, icon_file!(Standard, "track-audio")),
            AppIcon::InstrumentTrack => (
                "track.instrument",
                Standard,
                icon_file!(Standard, "instrument"),
            ),
            AppIcon::MidiTrack => ("track.midi", Standard, icon_file!(Standard, "midi-plug")),
            AppIcon::TempoInsert => (
                "tempo.insert",
                Standard,
                icon_file!(Standard, "tempo-insert"),
            ),
            AppIcon::MeterInsert => (
                "meter.insert",
                Standard,
                icon_file!(Standard, "meter-insert"),
            ),
            AppIcon::ShapeStraight => (
                "shape.straight",
                Standard,
                icon_file!(Standard, "shape-straight"),
            ),
            AppIcon::ShapeCurved => (
                "shape.curved",
                Standard,
                icon_file!(Standard, "shape-curved"),
            ),
            AppIcon::ShapeFlat => ("shape.flat", Standard, icon_file!(Standard, "shape-flat")),
            AppIcon::ShapeFree => ("shape.free", Standard, icon_file!(Standard, "shape-free")),
            AppIcon::ShapeRandom => (
                "shape.random",
                Standard,
                icon_file!(Standard, "shape-random"),
            ),
            AppIcon::ShapeOscillator => (
                "shape.oscillator",
                Standard,
                icon_file!(Standard, "shape-oscillator"),
            ),
            AppIcon::CurveStraight => (
                "curve.straight",
                Standard,
                icon_file!(Standard, "curve-straight"),
            ),
            AppIcon::CurveEaseIn => (
                "curve.ease-in",
                Standard,
                icon_file!(Standard, "curve-ease-in"),
            ),
            AppIcon::CurveEaseOut => (
                "curve.ease-out",
                Standard,
                icon_file!(Standard, "curve-ease-out"),
            ),
            AppIcon::CurveSCurve => ("curve.s-curve", Standard, icon_file!(Standard, "curve-s")),
            AppIcon::WaveSine => ("wave.sine", Standard, icon_file!(Standard, "wave-sine")),
            AppIcon::WaveSquare => ("wave.square", Standard, icon_file!(Standard, "wave-square")),
            AppIcon::WaveTriangle => (
                "wave.triangle",
                Standard,
                icon_file!(Standard, "wave-triangle"),
            ),
            AppIcon::WaveSaw => ("wave.saw", Standard, icon_file!(Standard, "wave-saw")),
            AppIcon::RecordOverdub => ("record.overdub", Standard, icon_file!(Standard, "overdub")),
            AppIcon::RecordReplace => ("record.replace", Standard, icon_file!(Standard, "replace")),
            AppIcon::Follow => ("view.follow", Standard, icon_file!(Standard, "follow")),
            AppIcon::LoopRange => (
                "transport.loop-range",
                Standard,
                icon_file!(Standard, "loop-range"),
            ),
            AppIcon::Exact => ("editor.exact", Standard, icon_file!(Standard, "exact")),
            AppIcon::LaneBend => ("lane.bend", Standard, icon_file!(Standard, "bend")),
            AppIcon::LaneExpression => (
                "lane.expression",
                Standard,
                icon_file!(Standard, "expression"),
            ),
            AppIcon::LaneKeyboard => (
                "lane.keyboard",
                Standard,
                icon_file!(Standard, "keyboard-vertical"),
            ),
            AppIcon::LaneTracks => ("lane.tracks", Standard, icon_file!(Standard, "tracks")),
            AppIcon::OpenWindow => (
                "view.open-window",
                Standard,
                icon_file!(Standard, "open-window"),
            ),
            AppIcon::Fit => ("view.fit", Standard, icon_file!(Standard, "fit")),
            AppIcon::ListColumns => ("list.columns", Standard, icon_file!(Standard, "columns")),
            AppIcon::ListInsert => ("list.insert", Standard, icon_file!(Standard, "list-insert")),
            AppIcon::Select => ("tool.select", Standard, icon_file!(Standard, "select")),
            AppIcon::SequenceNew => (
                "sequence.new",
                Standard,
                icon_file!(Standard, "sequence-new"),
            ),
            AppIcon::AddBus => ("mixer.add-bus", Standard, icon_file!(Standard, "bus-add")),
            AppIcon::Instruments => (
                "mixer.instruments",
                Standard,
                icon_file!(Standard, "instrument"),
            ),
            AppIcon::MonitorAuto => (
                "monitor.auto",
                Standard,
                icon_file!(Standard, "monitor-auto"),
            ),
            AppIcon::MonitorInput => ("monitor.input", Standard, icon_file!(Standard, "monitor")),
            AppIcon::MonitorOff => ("monitor.off", Standard, icon_file!(Standard, "monitor-off")),
            AppIcon::Locked => ("track.locked", Standard, icon_file!(Standard, "lock")),
        }
    }

    /// The role's id in symbiotic-design, such as `tool.arrow`.
    pub fn role(self) -> &'static str {
        self.row().0
    }

    pub fn set(self) -> IconSet {
        self.row().1
    }

    /// The MIT file's SVG text, as copied.
    pub fn plain_source(self) -> &'static str {
        self.row().2
    }

    /// The SVG text to draw: the owner's glyph where this build has one for
    /// the case, else the MIT file.
    pub fn source(self) -> &'static str {
        let glyph = match self {
            AppIcon::Loop => brand::GLYPH_40,
            AppIcon::SettingsAutomation => brand::GLYPH_05,
            AppIcon::CoProducerBadge => brand::GLYPH_10,
            _ => None,
        };
        glyph.unwrap_or_else(|| self.plain_source())
    }

    pub fn of_track(kind: TrackKindRow) -> AppIcon {
        match kind {
            TrackKindRow::Audio => AppIcon::AudioTrack,
            TrackKindRow::Instrument => AppIcon::InstrumentTrack,
            TrackKindRow::Midi => AppIcon::MidiTrack,
        }
    }

    /// The picture of a Strip Chart shape.
    pub fn of_shape(kind: ShapeKind) -> AppIcon {
        match kind {
            ShapeKind::Straight => AppIcon::ShapeStraight,
            ShapeKind::Curved => AppIcon::ShapeCurved,
            ShapeKind::Flat => AppIcon::ShapeFlat,
            ShapeKind::Free => AppIcon::ShapeFree,
            ShapeKind::Random => AppIcon::ShapeRandom,
            ShapeKind::Oscillator => AppIcon::ShapeOscillator,
        }
    }

    /// The picture of a Change Values curve.
    pub fn of_curve(kind: CurveKind) -> AppIcon {
        match kind {
            CurveKind::Straight => AppIcon::CurveStraight,
            CurveKind::EaseIn => AppIcon::CurveEaseIn,
            CurveKind::EaseOut => AppIcon::CurveEaseOut,
            CurveKind::SCurve => AppIcon::CurveSCurve,
        }
    }

    /// The picture of a Strip Chart line's curve (a line that is
    /// straight is the Straight shape).
    pub fn of_line_curve(curve: LineCurve) -> AppIcon {
        match curve {
            LineCurve::EaseIn => AppIcon::CurveEaseIn,
            LineCurve::EaseOut => AppIcon::CurveEaseOut,
            LineCurve::SCurve => AppIcon::CurveSCurve,
        }
    }

    /// The picture of an oscillator's wave.
    pub fn of_wave(kind: WaveKind) -> AppIcon {
        match kind {
            WaveKind::Sine => AppIcon::WaveSine,
            WaveKind::Square => AppIcon::WaveSquare,
            WaveKind::Triangle => AppIcon::WaveTriangle,
            WaveKind::Saw => AppIcon::WaveSaw,
        }
    }

    /// The picture of the Record mode button: the mode it is in.
    pub fn of_record_mode(replaces: bool) -> AppIcon {
        if replaces {
            AppIcon::RecordReplace
        } else {
            AppIcon::RecordOverdub
        }
    }

    /// The picture of an input monitor mode.
    pub fn of_monitor(mode: MonitorModeRow) -> AppIcon {
        match mode {
            MonitorModeRow::Auto => AppIcon::MonitorAuto,
            MonitorModeRow::Input => AppIcon::MonitorInput,
            MonitorModeRow::Off => AppIcon::MonitorOff,
        }
    }

    pub fn of_tool(tool: Tool) -> AppIcon {
        match tool {
            Tool::Arrow => AppIcon::Arrow,
            Tool::Pencil => AppIcon::Pencil,
            Tool::Eraser => AppIcon::Eraser,
            Tool::Split => AppIcon::SplitTool,
        }
    }

    /// `source` with every stroke-width w as w × (width × 24 / size) / 1.2;
    /// `width` is the theme's stroke in points at `size`. The build has
    /// checked that a glyph's stroke-widths are numbers.
    pub fn svg(self, size: f32, width: f32) -> String {
        const KEY: &str = "stroke-width=\"";
        let ratio = f64::from(width) * 24.0 / f64::from(size) / 1.2;
        let mut out = String::with_capacity(self.source().len() + 16);
        let mut rest = self.source();
        while let Some(at) = rest.find(KEY) {
            let (head, tail) = rest.split_at(at + KEY.len());
            out.push_str(head);
            let end = tail.find('"').expect("a closed stroke-width");
            let w: f64 = tail[..end].parse().expect("a numeric stroke-width");
            out.push_str(&number(w * ratio));
            rest = &tail[end..];
        }
        out.push_str(rest);
        out
    }
}

/// Four places, trailing zeros dropped.
fn number(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
