//! The pictures of the built-in plug-ins' panels, apart from drawing
//! (plug-in panels design, 2026-12-21): shapes in points with an [`Ink`],
//! a role the drawing side reads from the current theme (no colour is
//! named here), and the handles that can be dragged. The curves come from
//! `core_dsp::curves`, the units' own functions.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use core_dsp::curves;
use vizdaw_ffi::snapshot::{ParamRow, PluginFormatTag, SlotRow};

use crate::plugin_window::HEADER_HEIGHT;

/// The preference: built-ins show their panel (else the parameter list).
pub const PANELS_KEY: &str = "pluginPanels";
/// The header's switch and its two sides.
pub const VIEW: &str = "View";
pub const PANEL: &str = "Panel";
pub const LIST: &str = "List";

/// The rate the curves are drawn for. Only the top octave's cramping
/// differs between rates.
const RATE: f64 = 48_000.0;
/// The EQ graph's frequencies.
const HZ: (f64, f64) = (20.0, 20_000.0);
/// The frequency of the reverb's second line.
const HIGH_HZ: f64 = 8000.0;

/// A built-in with a panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PanelKind {
    ChannelEq,
    Compressor,
    Limiter,
    Gate,
    Reverb,
    Delay,
    Modulation,
    Saturator,
    Utility,
}

impl PanelKind {
    pub const ALL: [PanelKind; 9] = [
        PanelKind::ChannelEq,
        PanelKind::Compressor,
        PanelKind::Limiter,
        PanelKind::Gate,
        PanelKind::Reverb,
        PanelKind::Delay,
        PanelKind::Modulation,
        PanelKind::Saturator,
        PanelKind::Utility,
    ];

    /// The unit's ID.
    pub fn id(self) -> &'static str {
        match self {
            PanelKind::ChannelEq => "channel-eq",
            PanelKind::Compressor => "compressor",
            PanelKind::Limiter => "limiter",
            PanelKind::Gate => "gate",
            PanelKind::Reverb => "reverb",
            PanelKind::Delay => "delay",
            PanelKind::Modulation => "modulation",
            PanelKind::Saturator => "saturator",
            PanelKind::Utility => "utility",
        }
    }

    /// The panel of `slot`'s plug-in, holding `params`: a built-in this
    /// build knows, with every parameter the panel shows.
    pub fn of(slot: &SlotRow, params: &[ParamRow]) -> Option<PanelKind> {
        if slot.plugin.format != PluginFormatTag::Builtin {
            return None;
        }
        let kind = Self::ALL.into_iter().find(|k| k.id() == slot.plugin.id)?;
        let has = |id: u32| params.iter().any(|p| p.id == u64::from(id));
        let unit = core_dsp::descriptor(kind.id())?;
        unit.params.iter().all(|p| has(p.id)).then_some(kind)
    }

    /// The panel's size in points, under the header.
    pub fn body(self) -> (f64, f64) {
        match self {
            PanelKind::ChannelEq => (840., 648.),
            PanelKind::Compressor => (730., 278.),
            PanelKind::Limiter => (600., 242.),
            PanelKind::Gate => (800., 278.),
            PanelKind::Reverb => (680., 364.),
            PanelKind::Delay => (680., 390.),
            PanelKind::Modulation => (680., 326.),
            PanelKind::Saturator => (520., 404.),
            PanelKind::Utility => (560., 226.),
        }
    }

    /// The window's content size, header included.
    pub fn content(self) -> (f64, f64) {
        let (w, h) = self.body();
        (w, h + HEADER_HEIGHT)
    }
}

/// What a shape is drawn in: a role in the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// `graph.line`, `graph.fill`, `graph.grid`.
    Line,
    Fill,
    Grid,
    /// A zero line or a line for comparison (`text.disabled`).
    Axis,
    /// `text.primary`, `text.secondary`.
    Text,
    Dim,
    /// `control.*`.
    Gain,
    Dynamics,
    Filter,
    Send,
    Pan,
    /// Band 0–4 of the EQ (`swatch.*`).
    Band(usize),
    /// A ceiling (`state.error`).
    Limit,
    /// `meter.background`, `meter.high`.
    MeterBack,
    Meter,
}

/// Where a text's x is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Left,
    Middle,
    Right,
}

pub type Pt = (f32, f32);

/// One shape, in points from the picture's corner.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Path {
        points: Vec<Pt>,
        ink: Ink,
        width: f32,
        dashed: bool,
    },
    /// A closed, filled outline.
    Area {
        points: Vec<Pt>,
        ink: Ink,
        alpha: f32,
    },
    Rect {
        at: Pt,
        size: Pt,
        ink: Ink,
        alpha: f32,
    },
    /// A line of text, its top at `at.1`.
    Text {
        at: Pt,
        text: String,
        ink: Ink,
        anchor: Anchor,
        strong: bool,
    },
}

/// A direction a handle drags in: positions `from`…`to` are the plain
/// values `least`…`most` of `param`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    pub param: u64,
    from: f32,
    to: f32,
    least: f64,
    most: f64,
    log: bool,
}

impl Axis {
    /// The plain value at position `at`, held inside the axis.
    pub fn plain(&self, at: f32) -> f64 {
        let share = (f64::from(at - self.from) / f64::from(self.to - self.from)).clamp(0., 1.);
        if self.log {
            self.least * (self.most / self.least).powf(share)
        } else {
            self.least + (self.most - self.least) * share
        }
    }

    /// The position of plain `v`, held inside the axis.
    pub fn at(&self, v: f64) -> f32 {
        let share = if self.log {
            (v.max(1e-9) / self.least).ln() / (self.most / self.least).ln()
        } else {
            (v - self.least) / (self.most - self.least)
        };
        self.from + (self.to - self.from) * share.clamp(0., 1.) as f32
    }
}

/// Something on the picture to drag.
#[derive(Debug, Clone, PartialEq)]
pub struct Handle {
    /// Its name in the tree.
    pub label: String,
    /// Its value in the tree.
    pub value: String,
    pub at: Pt,
    pub ink: Ink,
    /// The letter or number on it; none: a small plain one.
    pub mark: &'static str,
    pub x: Option<Axis>,
    pub y: Option<Axis>,
    /// Off: drawn dim, not draggable.
    pub enabled: bool,
    /// The EQ band it belongs to.
    pub band: Option<usize>,
}

/// A picture: its size, its shapes from back to front, its handles.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// What it shows, for the tree.
    pub label: &'static str,
    pub size: Pt,
    pub shapes: Vec<Shape>,
    pub handles: Vec<Handle>,
}

impl Picture {
    fn new(label: &'static str, w: f32, h: f32) -> Self {
        Picture {
            label,
            size: (w, h),
            shapes: vec![],
            handles: vec![],
        }
    }

    fn line(&mut self, a: Pt, b: Pt, ink: Ink) {
        self.path(vec![a, b], ink, 1., false);
    }

    fn path(&mut self, points: Vec<Pt>, ink: Ink, width: f32, dashed: bool) {
        self.shapes.push(Shape::Path {
            points,
            ink,
            width,
            dashed,
        });
    }

    /// The area between `points` and the level `base`.
    fn under(&mut self, points: &[Pt], base: f32, ink: Ink, alpha: f32) {
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return;
        };
        let mut all = vec![(first.0, base)];
        all.extend_from_slice(points);
        all.push((last.0, base));
        self.shapes.push(Shape::Area {
            points: all,
            ink,
            alpha,
        });
    }

    fn rect(&mut self, at: Pt, size: Pt, ink: Ink, alpha: f32) {
        self.shapes.push(Shape::Rect {
            at,
            size,
            ink,
            alpha,
        });
    }

    fn text(&mut self, x: f32, y: f32, text: impl Into<String>, anchor: Anchor) {
        self.shapes.push(Shape::Text {
            at: (x, y),
            text: text.into(),
            ink: Ink::Dim,
            anchor,
            strong: false,
        });
    }

    fn strong(&mut self, x: f32, y: f32, text: impl Into<String>, anchor: Anchor) {
        self.shapes.push(Shape::Text {
            at: (x, y),
            text: text.into(),
            ink: Ink::Text,
            anchor,
            strong: true,
        });
    }
}

/// The parameters by ID.
pub struct Values<'a>(HashMap<u32, &'a ParamRow>);

impl<'a> Values<'a> {
    pub fn new(params: &'a [ParamRow]) -> Self {
        Values(
            params
                .iter()
                .filter_map(|p| Some((u32::try_from(p.id).ok()?, p)))
                .collect(),
        )
    }

    /// The plain value of parameter `id` (0 without it, or not a number).
    pub fn get(&self, id: u32) -> f64 {
        let v = self.0.get(&id).map_or(0., |p| p.value);
        if v.is_finite() { v } else { 0. }
    }

    pub fn on(&self, id: u32) -> bool {
        self.get(id) >= 0.5
    }

    fn text(&self, id: u32) -> String {
        self.0
            .get(&id)
            .map_or_else(String::new, |p| p.text_of(p.value))
    }

    fn get_fn(&self) -> impl Fn(u32) -> f64 + '_ {
        |id| self.get(id)
    }
}

/// "−12" with the true minus sign.
fn signed(v: i32) -> String {
    if v < 0 {
        format!("\u{2212}{}", -v)
    } else {
        v.to_string()
    }
}

// Channel EQ.

/// The EQ graph's half ranges in dB, as its switch offers them.
pub const EQ_RANGES: [f64; 2] = [12., 24.];
/// The five bands' names.
pub const EQ_BANDS: [&str; 5] = ["Low", "Low Mid", "Mid", "High Mid", "High"];
/// The first parameter (Freq) of band `i`; Gain and Q follow.
pub fn eq_band_param(i: usize) -> u32 {
    5 + 3 * i as u32
}

/// The EQ's response, ±`range` dB, with band `chosen` filled.
pub fn eq(v: &Values, range: f64, chosen: usize) -> Picture {
    let (w, h) = (812f32, 260f32);
    let mut p = Picture::new("EQ Curve", w, h);
    let axis = |param: u32| Axis {
        param: u64::from(param),
        from: 0.,
        to: w,
        least: HZ.0,
        most: HZ.1,
        log: true,
    };
    let gain = |param: u32| Axis {
        param: u64::from(param),
        from: h - 14.,
        to: 14.,
        least: -range,
        most: range,
        log: false,
    };
    let (x, y) = (axis(0), gain(0));
    // A curve may run off the picture; only the handles stop at its edge.
    let level = |db: f64| {
        let per = (f64::from(h) / 2. - 14.) / range;
        (f64::from(h) / 2. - db * per).clamp(-20., f64::from(h) + 20.) as f32
    };
    for hz in [50., 100., 200., 500., 1000., 2000., 5000., 10_000.] {
        p.line((x.at(hz), 0.), (x.at(hz), h), Ink::Grid);
        let t = if hz >= 1000. {
            format!("{}k", hz / 1000.)
        } else {
            hz.to_string()
        };
        p.text(x.at(hz) + 3., h - 15., t, Anchor::Left);
    }
    for i in -3..=3 {
        let db = f64::from(i) * range / 4.;
        let ink = if i == 0 { Ink::Axis } else { Ink::Grid };
        p.line((0., y.at(db)), (w, y.at(db)), ink);
        let t = match i {
            0 => "0 dB".to_owned(),
            1.. => format!("+{db}"),
            _ => signed(db as i32),
        };
        p.text(5., y.at(db) - 13., t, Anchor::Left);
    }
    let r = curves::EqResponse::new(v.get_fn(), RATE);
    let over = |f: &dyn Fn(f64) -> f64| -> Vec<Pt> {
        (0..=203)
            .map(|i| {
                let at = i as f32 * 4.;
                (at, level(f(x.plain(at))))
            })
            .collect()
    };
    let band = over(&|hz| r.band_db(chosen, hz));
    p.under(&band, level(0.), Ink::Band(chosen), 0.25);
    p.path(over(&|hz| r.db(hz)), Ink::Line, 2.5, false);
    for (name, mark, on, freq) in [("High-Pass", "H", 2, 3), ("Low-Pass", "L", 20, 21)] {
        let hz = v.get(freq);
        let enabled = v.on(on);
        let db = if enabled {
            r.db(hz.clamp(HZ.0, HZ.1))
        } else {
            0.
        };
        p.handles.push(Handle {
            label: format!("{name} handle"),
            value: v.text(freq),
            at: (x.at(hz), y.at(db)),
            ink: if enabled { Ink::Filter } else { Ink::Axis },
            mark,
            x: Some(axis(freq)),
            y: None,
            enabled,
            band: None,
        });
    }
    for (i, name) in EQ_BANDS.into_iter().enumerate() {
        let id = eq_band_param(i);
        p.handles.push(Handle {
            label: format!("{name} handle"),
            value: format!("{}, {}", v.text(id), v.text(id + 1)),
            at: (x.at(v.get(id)), y.at(v.get(id + 1))),
            ink: Ink::Band(i),
            mark: ["1", "2", "3", "4", "5"][i],
            x: Some(axis(id)),
            y: Some(gain(id + 1)),
            enabled: true,
            band: Some(i),
        });
    }
    p
}

// Compressor, Limiter, Gate.

/// Output against input from `least` dB to 0, `side` points square, a grid
/// line every `step` dB.
fn transfer(side: f32, least: f64, step: i32, param: u32, out: impl Fn(f64) -> f64) -> TransferOf {
    let mut p = Picture::new("Transfer Curve", side, side);
    let across = Axis {
        param: u64::from(param),
        from: 0.,
        to: side - 12.,
        least,
        most: 0.,
        log: false,
    };
    let up =
        |db: f64| (side - (side - 12.) * ((db - least) / -least) as f32).clamp(-20., side + 20.);
    let top = across.at(0.);
    p.line((top, 0.), (top, side), Ink::Grid);
    p.line((0., up(0.)), (side, up(0.)), Ink::Grid);
    let mut labels = vec![];
    let mut db = -step;
    while f64::from(db) > least {
        let at = f64::from(db);
        p.line((across.at(at), 0.), (across.at(at), side), Ink::Grid);
        p.line((0., up(at)), (side, up(at)), Ink::Grid);
        labels.push(((across.at(at), side - 15.), signed(db), Anchor::Middle));
        labels.push(((5., up(at) - 7.), signed(db), Anchor::Left));
        db -= step;
    }
    p.path(vec![(0., side), (top, up(0.))], Ink::Axis, 1., true);
    let n = 160;
    let curve: Vec<Pt> = (0..=n)
        .map(|i| {
            let db = least * (1. - f64::from(i) / f64::from(n));
            (across.at(db), up(out(db)))
        })
        .collect();
    p.under(&curve, side, Ink::Fill, 1.);
    TransferOf {
        picture: p,
        curve,
        labels,
        across,
        side,
        least,
    }
}

/// A transfer picture before its marks, labels and curve go on top.
struct TransferOf {
    picture: Picture,
    curve: Vec<Pt>,
    labels: Vec<(Pt, String, Anchor)>,
    across: Axis,
    side: f32,
    least: f64,
}

impl TransferOf {
    fn up(&self, db: f64) -> f32 {
        (self.side - (self.side - 12.) * ((db - self.least) / -self.least) as f32)
            .clamp(-20., self.side + 20.)
    }

    /// The labels and the curve, then the handle.
    fn done(mut self, handle: Handle) -> Picture {
        for (at, t, a) in std::mem::take(&mut self.labels) {
            self.picture.text(at.0, at.1, t, a);
        }
        self.picture.path(self.curve, Ink::Line, 2., false);
        self.picture.handles.push(handle);
        self.picture
    }
}

fn dynamics_handle(label: &str, v: &Values, id: u32, at: Pt) -> Handle {
    Handle {
        label: format!("{label} handle"),
        value: v.text(id),
        at,
        ink: Ink::Dynamics,
        mark: "",
        x: None,
        y: None,
        enabled: true,
        band: None,
    }
}

pub fn compressor(v: &Values) -> Picture {
    let out = |db| curves::compressor_out(v.get_fn(), db);
    let mut t = transfer(250., -60., 12, 1, out);
    let threshold = v.get(1);
    let x = t.across.at(threshold);
    t.picture
        .path(vec![(x, 0.), (x, 250.)], Ink::Dynamics, 1., true);
    let y = t.up(out(threshold)).clamp(6., 244.);
    let axis = t.across;
    t.done(Handle {
        x: Some(axis),
        ..dynamics_handle("Threshold", v, 1, (x, y))
    })
}

pub fn limiter(v: &Values) -> Picture {
    let mut t = transfer(214., -24., 6, 2, |db| curves::limiter_out(v.get_fn(), db));
    let ceiling = v.get(2);
    let y = t.up(ceiling);
    t.picture
        .path(vec![(0., y), (214., y)], Ink::Limit, 1.5, true);
    let up = Axis {
        param: 2,
        from: 214.,
        to: 12.,
        least: -24.,
        most: 0.,
        log: false,
    };
    // On the corner: the input that just reaches the ceiling.
    let x = t.across.at(ceiling - v.get(1)).max(8.);
    t.done(Handle {
        y: Some(up),
        ..dynamics_handle("Ceiling", v, 2, (x, y.min(206.)))
    })
}

pub fn gate(v: &Values) -> Picture {
    let mut t = transfer(250., -90., 18, 1, |db| curves::gate_out(v.get_fn(), db));
    let threshold = v.get(1);
    let (from, to) = (t.across.at(threshold - v.get(2)), t.across.at(threshold));
    t.picture
        .rect((from, 0.), (to - from, 250.), Ink::Dynamics, 0.3);
    let axis = t.across;
    let y = t.up(threshold).clamp(6., 244.);
    t.done(Handle {
        x: Some(axis),
        ..dynamics_handle("Threshold", v, 1, (to, y))
    })
}

/// The gain-reduction meter: `db` (≤ 0) on a scale down to `least`.
pub fn reduction(db: f64, least: f64, height: f32) -> Picture {
    let mut p = Picture::new("Gain Reduction Meter", 66., height);
    let (top, tall) = (22f32, height - 52.);
    let at = |d: f64| top + tall * (d / -least).clamp(0., 1.) as f32;
    let db = if db.is_finite() { db.min(0.) } else { 0. };
    p.strong(33., 4., "GR", Anchor::Middle);
    p.rect((12., top), (16., tall), Ink::MeterBack, 1.);
    p.rect((12., top), (16., at(-db) - top), Ink::Meter, 1.);
    let ticks: &[f64] = if least < -60. {
        &[0., 10., 20., 40., 60., 90.]
    } else {
        &[0., 3., 6., 12., 20., 30., 40.]
    };
    for d in ticks {
        p.line((30., at(*d)), (34., at(*d)), Ink::Dim);
        p.text(37., at(*d) - 7., d.to_string(), Anchor::Left);
    }
    let text = if db > -0.05 {
        "0.0 dB".to_owned()
    } else {
        format!("\u{2212}{:.1} dB", -db)
    };
    p.strong(33., height - 19., text, Anchor::Middle);
    p
}

// Reverb.

/// The decay graph's length in seconds for a decay of `secs`: the same
/// for near values, so it does not follow each move of a drag.
pub fn reverb_span(secs: f64) -> f64 {
    [0.5, 1., 2., 3., 6., 12.]
        .into_iter()
        .find(|s| secs * 1.2 <= *s)
        .unwrap_or(25.)
}

/// The tail's level over `span` seconds.
pub fn reverb(v: &Values, span: f64) -> Picture {
    let (w, h) = (652f32, 190f32);
    let mut p = Picture::new("Decay Graph", w, h);
    let time = Axis {
        param: 4,
        from: 20.,
        to: w - 10.,
        least: 0.,
        most: span,
        log: false,
    };
    let y = |db: f64| 14. + (h - 36.) * (-db / 60.) as f32;
    for i in 1..=6 {
        let t = span * f64::from(i) / 6.;
        p.line((time.at(t), 0.), (time.at(t), h), Ink::Grid);
        let text = format!("{} s", (t * 100.).round() / 100.);
        p.text(time.at(t) - 3., h - 16., text, Anchor::Right);
    }
    let pre = v.get(3) / 1000.;
    let decay = v.get(4);
    // Straight in dB: from the pre-delay to −60 dB, cut at the edge.
    let tail = |secs: f64| {
        let shown = secs.min(span - pre).max(0.);
        vec![
            (time.at(pre), y(0.)),
            (time.at(pre + shown), y(-60. * shown / secs.max(0.01))),
        ]
    };
    let whole = tail(decay);
    p.under(&whole, y(-60.), Ink::Fill, 1.);
    for db in [0, -20, -40, -60] {
        p.line((0., y(f64::from(db))), (w, y(f64::from(db))), Ink::Grid);
        let below = if db == 0 { 2. } else { -13. };
        let text = format!("{} dB", signed(db));
        p.text(w - 5., y(f64::from(db)) + below, text, Anchor::Right);
    }
    p.path(whole, Ink::Line, 2., false);
    let high = curves::reverb_decay(v.get_fn(), HIGH_HZ, RATE);
    p.path(tail(high), Ink::Filter, 2., true);
    p.path(
        vec![(time.at(0.), y(0.)), (time.at(0.), y(-60.))],
        Ink::Text,
        2.,
        false,
    );
    let mid = time.at(pre + decay * 0.5) + 10.;
    if mid < w - 120. {
        p.strong(
            mid,
            y(-30.) - 16.,
            format!("Decay {}", v.text(4)),
            Anchor::Left,
        );
    }
    // The drag is of the decay's end: the pre-delay comes before it.
    let from = Axis {
        from: time.at(pre),
        least: 0.1,
        most: (span - pre).max(0.2),
        ..time
    };
    p.handles.push(Handle {
        label: "Decay handle".into(),
        value: v.text(4),
        at: (time.at(pre + decay), y(-60.)),
        ink: Ink::Send,
        mark: "",
        x: Some(from),
        y: None,
        enabled: true,
        band: None,
    });
    p
}

// Delay.

/// The division grid: a name and, by column 1/32 to 1/1, the Division
/// choice there.
pub const DIVISION_ROWS: [(&str, [Option<usize>; 6]); 3] = [
    ("Dotted", [None, Some(3), Some(6), Some(9), Some(12), None]),
    (
        "Straight",
        [Some(0), Some(2), Some(5), Some(8), Some(11), Some(13)],
    ),
    ("Triplet", [None, Some(1), Some(4), Some(7), Some(10), None]),
];

/// The echoes: over beats with Sync on, else over seconds. Their height is
/// their level, down to −60 dB.
pub fn delay(v: &Values) -> Picture {
    let (w, h) = (652f32, 150f32);
    let mut p = Picture::new("Echoes", w, h);
    let middle = h / 2. - 6.;
    let sync = v.on(1);
    let step = if sync {
        let i = v.get(2).round().max(0.) as usize;
        core_dsp::DIVISIONS
            .get(i)
            .or(core_dsp::DIVISIONS.last())
            .map_or(1., |d| d.1)
    } else {
        (v.get(3) / 1000.).max(0.001)
    };
    // Four beats or bars, or the seconds that hold about eight echoes.
    let span = if sync {
        if step <= 1. { 4. } else { 16. }
    } else {
        [0.05, 0.1, 0.25, 0.5, 1., 2., 4., 8., 16.]
            .into_iter()
            .find(|s| step * 6. <= *s)
            .unwrap_or(32.)
    };
    let x = |t: f64| 26. + (w - 36.) * (t / span) as f32;
    for i in 0..=8 {
        let t = span * f64::from(i) / 8.;
        let major = i % 2 == 0;
        let ink = if major { Ink::Axis } else { Ink::Grid };
        p.line((x(t), 0.), (x(t), h), ink);
        if major && i < 8 {
            let text = match (sync, span > 4.) {
                (true, false) => format!("beat {}", i / 2 + 1),
                (true, true) => format!("bar {}", i / 2 + 1),
                _ => format!("{} s", (t * 1000.).round() / 1000.),
            };
            p.text(x(t) + 5., h - 15., text, Anchor::Left);
        }
    }
    p.line((0., middle), (w, middle), Ink::Axis);
    p.strong(6., 5., "L", Anchor::Left);
    p.strong(6., h - 32., "R", Anchor::Left);
    p.rect((x(0.) - 4., middle - 60.), (8., 120.), Ink::Text, 1.);
    let fall = -20. * (v.get(4) / 100.).max(1e-4).log10();
    for n in 1..=128 {
        let t = step * f64::from(n);
        let share = 1. - fall * f64::from(n - 1) / 60.;
        if t > span || share <= 0. {
            break;
        }
        let tall = 58. * share as f32;
        let (left, right) = (!v.on(6) || n % 2 == 1, !v.on(6) || n % 2 == 0);
        let wide = 8f32.min((x(step) - x(0.)) * 0.6).max(1.);
        let at = x(t) - wide / 2.;
        if left {
            p.rect((at, middle - tall), (wide, tall), Ink::Send, 1.);
        }
        if right {
            p.rect((at, middle), (wide, tall), Ink::Send, 1.);
        }
    }
    p
}

// Modulation.

/// The modulation's modes.
pub const CHORUS: usize = 0;
pub const PHASER: usize = 2;

/// Two cycles and a bit of each side's sweep: the delay time of a chorus
/// or flanger, the centre of a phaser.
pub fn modulation(v: &Values) -> Picture {
    let (w, h) = (652f32, 150f32);
    let mut p = Picture::new("Sweep", w, h);
    let mode = v.get(1).round().max(0.) as usize;
    let depth = v.get(5) / 100.;
    let time = v.get(6);
    let ms = |t: f64| format!("{} ms", (t * 10.).round() / 10.);
    let (low, high) = match mode {
        CHORUS => (ms(time), ms(time + 6. * depth)),
        PHASER => {
            let hz = |o: f64| {
                let f = v.get(9) * 2f64.powf(o * 2. * depth);
                if f >= 1000. {
                    format!("{:.1} kHz", f / 1000.)
                } else {
                    format!("{f:.0} Hz")
                }
            };
            (hz(-1.), hz(1.))
        }
        _ => (ms(time * (1. - depth)), ms(time)),
    };
    // The sweep's height follows Depth; at 0 it is a flat line.
    let (middle, tall) = (h / 2. - 6., 50. * depth.clamp(0., 1.) as f32);
    let sync = v.on(3);
    let rate = v.get(2).max(0.001);
    let cycles = 2.;
    for i in 1..=4 {
        let at = w * i as f32 / 4.;
        p.line((at, 0.), (at, h), Ink::Grid);
        if i < 4 {
            let cycle = cycles * f64::from(i) / 4.;
            let text = if sync {
                format!("{cycle} cycles")
            } else {
                format!("{} s", (cycle / rate * 100.).round() / 100.)
            };
            p.text(at + 4., h - 15., text, Anchor::Left);
        }
    }
    for (y, t) in [(middle - tall, high), (middle + tall, low)] {
        p.line((0., y), (w, y), Ink::Grid);
        if tall > 8. || y == middle - tall {
            p.text(5., y - 13., t, Anchor::Left);
        }
    }
    let lead = PI * v.get(10) / 100.;
    let wave = |lead: f64| -> Vec<Pt> {
        (0..=163)
            .map(|i| {
                let at = i as f32 * 4.;
                let turn = TAU * cycles * f64::from(at / w);
                (at, middle - tall * (turn + lead).sin() as f32)
            })
            .collect()
    };
    p.path(wave(0.), Ink::Line, 2., false);
    p.path(wave(lead), Ink::Pan, 2., true);
    p.strong(w - 90., 4., "Left", Anchor::Left);
    p.path(vec![(w - 110., 11.), (w - 94., 11.)], Ink::Line, 2., false);
    p.strong(w - 34., 4., "Right", Anchor::Left);
    p.path(vec![(w - 56., 11.), (w - 38., 11.)], Ink::Pan, 2., true);
    p
}

// Saturator.

/// The curve: output against input, −1 to 1.
pub fn saturator_curve(v: &Values) -> Picture {
    let side = 230f32;
    let mut p = Picture::new("Saturation Curve", side, side);
    let half = side / 2.;
    let x = |i: f64| half + half * i as f32;
    let y = |o: f64| half - (half - 12.) * o.clamp(-1.08, 1.08) as f32;
    for i in [-0.5, 0.5] {
        p.line((x(i), 0.), (x(i), side), Ink::Grid);
        p.line((0., y(i)), (side, y(i)), Ink::Grid);
    }
    p.line((half, 0.), (half, side), Ink::Axis);
    p.line((0., half), (side, half), Ink::Axis);
    p.path(vec![(x(-1.), y(-1.)), (x(1.), y(1.))], Ink::Axis, 1., true);
    let curve = (-60..=60)
        .map(|i| {
            let i = f64::from(i) / 60.;
            (x(i), y(curves::saturator_out(v.get_fn(), i)))
        })
        .collect();
    p.path(curve, Ink::Line, 2.5, false);
    p.text(side - 6., half + 2., "in", Anchor::Right);
    p.text(half + 5., 3., "out", Anchor::Left);
    p
}

/// A sine at −2 dB before (dashed) and after the curve.
pub fn saturator_wave(v: &Values) -> Picture {
    let (w, h) = (250f32, 230f32);
    let mut p = Picture::new("Before and After", w, h);
    let y = |o: f64| h / 2. - (h / 2. - 16.) * o.clamp(-1.1, 1.1) as f32;
    p.line((0., h / 2.), (w, h / 2.), Ink::Axis);
    let wave = |f: &dyn Fn(f64) -> f64| -> Vec<Pt> {
        (0..=125)
            .map(|i| {
                let t = f64::from(i) / 125.;
                (w * t as f32, y(f(0.8 * (2. * TAU * t).sin())))
            })
            .collect()
    };
    p.path(wave(&|s| s), Ink::Axis, 1.5, true);
    let shaped = wave(&|s| curves::saturator_out(v.get_fn(), s));
    p.path(shaped, Ink::Line, 2.5, false);
    p
}

// Utility.

/// Width as a fan from the listener, Balance as the line in it.
pub fn utility(v: &Values) -> Picture {
    let (w, h) = (240f32, 180f32);
    let mut p = Picture::new("Stereo Image", w, h);
    let (cx, cy, r) = (w / 2., h - 24., 130f32);
    let on_arc = |degrees: f64| {
        let a = degrees.to_radians();
        (cx + r * a.sin() as f32, cy - r * a.cos() as f32)
    };
    let fan = |half: f64| -> Vec<Pt> {
        let mut all = vec![(cx, cy)];
        all.extend((0..=32).map(|i| on_arc(half * (f64::from(i) / 16. - 1.))));
        all.push((cx, cy));
        all
    };
    // 100 % is 32° each side; mono and mid only are a line.
    let narrow = v.on(4) || v.get(8).round() == 1.;
    let half = if narrow { 0. } else { v.get(3) * 0.32 };
    let shape = fan(half.max(0.5));
    p.shapes.push(Shape::Area {
        points: shape.clone(),
        ink: Ink::Fill,
        alpha: 1.,
    });
    p.path(shape, Ink::Line, 2., false);
    p.path(fan(32.), Ink::Axis, 1., true);
    let balance = v.get(2);
    // Even steps across, so the handle stays under the pointer.
    let reach = on_arc(60.).0 - cx;
    let across = reach * (balance / 100.) as f32;
    let tip = (cx + across, cy - (r * r - across * across).sqrt());
    p.path(vec![(cx, cy), tip], Ink::Pan, 2., false);
    p.strong(10., h - 21., "L", Anchor::Left);
    p.strong(w - 10., h - 21., "R", Anchor::Right);
    p.handles.push(Handle {
        label: "Balance handle".into(),
        value: v.text(2),
        at: tip,
        ink: Ink::Pan,
        mark: "",
        x: Some(Axis {
            param: 2,
            from: cx - reach,
            to: cx + reach,
            least: -100.,
            most: 100.,
            log: false,
        }),
        y: None,
        enabled: true,
        band: None,
    });
    p
}

/// Whether parameter `id` changes anything at `v`'s settings; one that
/// does not is dimmed.
pub fn is_used(kind: PanelKind, v: &Values, id: u32) -> bool {
    match (kind, id) {
        (PanelKind::ChannelEq, 3 | 4) => v.on(2),
        (PanelKind::ChannelEq, 21 | 22) => v.on(20),
        (PanelKind::Delay, 2) => v.on(1),
        (PanelKind::Delay, 3) => !v.on(1),
        (PanelKind::Modulation, 2) => !v.on(3),
        (PanelKind::Modulation, 4) => v.on(3),
        (PanelKind::Modulation, 6) => v.get(1).round() as usize != PHASER,
        (PanelKind::Modulation, 8 | 9) => v.get(1).round() as usize == PHASER,
        _ => true,
    }
}
