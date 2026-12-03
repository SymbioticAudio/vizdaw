//! The Audio Editor's canvas (Swift `AudioEditorCanvas`,
//! `E/AudioEditorCanvas.swift`): the ruler on top, the level scale at the
//! left and, in the wave rect, the file's waveform (dimmed outside the
//! region), the region shaped by its gain and fades, the envelope line,
//! clip marks, a crossfade's X and the handles. In the tree it is the
//! `group` "Audio Editor" with a `button` per handle's hit area, in hit
//! order (`:535-549`), and the region's `Offline` pill when it shows one.
//!
//! A left press grabs the handle under it; moves past the dead zone drag
//! it and the release ends the drag as one undo step (the document's
//! `audio_press`/`audio_drag`/`audio_release`). Escape, the window losing
//! the keyboard, the window closing, the pane leaving or switching view,
//! the main view changing, prune and the document closing each end the
//! drag with no undo step (`audio_cancel`). The wheel scrolls in time;
//! with the secondary modifier, or a pinch, it zooms about the pointer. A
//! secondary click in a fade's area opens its shape menu.
//!
//! Painting reads only what the frame's [`CanvasState`] holds: the
//! region, the axis and the rows `audio_wave` holds. The frame's work
//! defers a sync only when the wave's width or the region changed, and a
//! read only when the rows held need one.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Context, DispatchPhase, Entity, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, PathBuilder, PinchEvent, Pixels, ScrollDelta, ScrollEvent,
    ShapedLine, SharedString, StatefulInteractiveElement, Styled, TextAlign, TextRun, Window,
    anchored, canvas, deferred, div, fill, point, px, quad, rgb,
};
use vizdaw_app::arrangement::{Point, Rect, WheelScroll};
use vizdaw_app::audio_editor::AudioBox;
use vizdaw_app::audio_editor::geometry::MAX_COLUMNS;
use vizdaw_app::audio_editor::geometry::{
    self, AudioHandle, RULER_HEIGHT, drawn, region_rect, ruler_marks, scale_marks,
};
use vizdaw_app::audio_editor::handles::{FADE_SHAPES, RegionHandle, fade_in_x};
use vizdaw_app::audio_editor::waves::{AudioWant, AudioWaveLook};
use vizdaw_app::audio_editor::{EditedRegion, FrameAxis};
use vizdaw_app::{DocId, DocumentModel};
use vizdaw_ffi::OverviewRows;
use vizdaw_ffi::edit::{AudioEdit, EditCommand};

use super::{AudioEditorView, FadeMenu, MenuPick, TITLE};
use crate::app_state::{AppState, WindowKind};
use crate::arrangement::{canvas_rect, colors, menu_list, with_alpha};
use crate::controls::MixerRef;
use crate::popup_list::popup_anchor;
use crate::region_drawing::{
    OFFLINE, hatch_lines, offline_pill_rect, waveform_bars, waveform_path,
};
use crate::registry::{ChildRecorder, RegistryScope};
use crate::shell::DocumentWindow;
use crate::transport_bar::colors as bar_colors;

/// The Audio Editor's colours (`E/EditorTheme.swift:162-173`), read from
/// the current theme each time, at the token's own alpha.
pub mod colours {
    use gpui::Hsla;

    use crate::appearance::current;
    use crate::arrangement::colors::paint;

    /// The region's shaped waveform (`graph.line`).
    pub fn wave() -> Hsla {
        paint(current().graph.line)
    }
    /// The file's audio outside the region (`text.disabled`).
    pub fn wave_outside() -> Hsla {
        paint(current().text.disabled)
    }
    /// The envelope line (`graph.handle`).
    pub fn envelope() -> Hsla {
        paint(current().graph.handle)
    }
    /// A handle (`graph.handle`).
    pub fn handle() -> Hsla {
        paint(current().graph.handle)
    }
    /// The pressed handle (`graph.handleSelected`).
    pub fn handle_selected() -> Hsla {
        paint(current().graph.handle_selected)
    }
    /// Over 0 dBFS after the gain (`meter.clip`).
    pub fn clip() -> Hsla {
        paint(current().meter.clip)
    }
    /// The scale's and the ruler's text (`text.secondary`).
    pub fn scale_text() -> u32 {
        current().text.secondary.rgb
    }
    /// The scale's lines and the ruler's ticks (`graph.grid`).
    pub fn scale_line() -> Hsla {
        paint(current().graph.grid)
    }
    /// Beyond the file (`surface.panel`).
    pub fn outside() -> Hsla {
        paint(current().surface.panel)
    }
}

/// The least gap between two ruler labels (`E/AudioEditorCanvas.swift:323`).
const RULER_LABEL_GAP: f32 = 80.;
/// `spacing.xxs`, `spacing.xs`, `spacing.m` and `spacing.xl`.
const XXS: f32 = 2.;
const XS: f32 = 4.;
const M: f32 = 12.;
const XL: f32 = 24.;
/// `radius.s`.
const RADIUS_S: f32 = 3.;
/// The envelope line's width (`:444`).
const ENVELOPE_WIDTH: f32 = 1.5;
/// The handles' alphas, pressed or not (`:490-513`).
const EDGE_FILL_ALPHA: (f32, f32) = (0.45, 0.18);
const EDGE_LINE_ALPHA: (f32, f32) = (1., 0.6);
const GAIN_ALPHA: (f32, f32) = (0.6, 0.25);
/// The caption and label sizes, and a caption's line height.
const CAPTION: f32 = 10.;
const LABEL: f32 = 11.;
const LINE: f32 = 12.;

/// What the last frame painted (a test seam).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Painted {
    /// The span the frame drew over, in columns.
    pub span_columns: u32,
    /// The held overview's columns (`None`: none held).
    pub overview_columns: Option<u32>,
    /// The held envelope's columns.
    pub envelope_columns: Option<usize>,
    /// The bars drawn of the file outside the region and of the region.
    pub file_bars: usize,
    pub heard_bars: usize,
    /// Offline media is hatched.
    pub hatched: bool,
}

/// The document's part of the canvas this frame (reads only), and where
/// the frame's deferred work goes.
#[derive(Clone)]
pub(crate) struct CanvasState {
    region: EditedRegion,
    axis: FrameAxis,
    amplitude: u32,
    /// The width the document last synced, and the region it fitted.
    synced_width: f32,
    shown_region: Option<u64>,
    /// What the editor shows, and the rows held for it.
    want: Option<AudioWant>,
    look: Option<AudioWaveLook>,
    app: Entity<AppState>,
    doc: DocId,
}

impl CanvasState {
    pub(crate) fn of(d: &DocumentModel, region: EditedRegion, mixer: &MixerRef) -> Self {
        let want = d.audio_want();
        let look = want.as_ref().map(|w| d.audio_wave(w));
        CanvasState {
            region,
            axis: d.audio_axis(),
            amplitude: d.audio_amplitude(),
            synced_width: d.audio_width(),
            shown_region: d.audio_shown_region(),
            want,
            look,
            app: mixer.app.clone(),
            doc: mixer.doc,
        }
    }

    fn media_frames(&self) -> u64 {
        let r = &self.region;
        r.media.as_ref().map_or_else(
            || r.row.source_offset.wrapping_add(r.row.frames),
            |m| m.frames,
        )
    }

    /// Swift's `offline`: no media row, or an offline one (`:391`).
    fn offline(&self) -> bool {
        self.region
            .media
            .as_ref()
            .is_none_or(|m| m.offline.is_some())
    }
}

/// The canvas's bounds as a rect from (0, 0).
fn local(b: Bounds<Pixels>) -> Rect {
    Rect {
        x: 0.,
        y: 0.,
        width: f32::from(b.size.width),
        height: f32::from(b.size.height),
    }
}

/// A finite width, else 0 (as the document keeps it).
fn finite(w: f32) -> f32 {
    if w.is_finite() { w } else { 0. }
}

/// `c` at alpha `a` (Swift's `withAlphaComponent`, which replaces it).
fn alpha(mut c: Hsla, a: f32) -> Hsla {
    c.a = a;
    c
}

fn shape(text: &str, colour: u32, size: f32, window: &Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: rgb(colour).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), px(size), &[run], None)
}

/// The envelope at `n` columns. Rows held across a span change (until the
/// new reply lands) can be for another column count: the envelope is
/// stretched to the overview's by the nearest column, never indexed out
/// of range.
pub fn fit_envelope(env: &[f32], n: usize) -> Vec<f32> {
    // Never more than the core's column limit (a malformed reply).
    let n = n.min(MAX_COLUMNS as usize);
    if env.is_empty() || n == 0 {
        return Vec::new();
    }
    if env.len() == n {
        return env.to_vec();
    }
    (0..n)
        .map(|c| env[(c * env.len() / n).min(env.len() - 1)])
        .collect()
}

/// A text laid out at `(x, y)`, canvas points.
struct Label {
    x: f32,
    y: f32,
    line: ShapedLine,
}

/// The region's part of a frame.
struct RegionPaint {
    vis: Rect,
    heard: Option<OverviewRows>,
    envelope: Vec<Vec<Point>>,
    clips: Vec<Rect>,
    cross: Vec<(Point, Point)>,
    pill: Option<(Rect, Label)>,
}

/// A handle as drawn: its fill, and a trim edge's line.
struct HandlePaint {
    rect: Rect,
    fill: Hsla,
    line: Option<(Rect, Hsla)>,
}

/// The region's frame, when the wave has room.
struct Body {
    wave: Rect,
    outside: Vec<Rect>,
    ticks: Vec<Rect>,
    ruler_labels: Vec<Label>,
    scale_lines: Vec<Rect>,
    scale_labels: Vec<Label>,
    span: Option<Rect>,
    /// The file's rows (unshaped), and where they show: the wave without
    /// the region.
    file: Option<OverviewRows>,
    file_masks: Vec<Rect>,
    hatch: Option<Rect>,
    region: Option<RegionPaint>,
    handles: Vec<HandlePaint>,
    readout: Option<(Rect, Label)>,
}

/// One frame laid out, canvas points.
struct Prepared {
    ruler: Rect,
    gutter: Rect,
    width: f32,
    body: Option<Body>,
}

/// The view's part of a frame.
struct Scene {
    pressed: Option<AudioHandle>,
    readout: Option<(String, Point)>,
}

impl CanvasState {
    /// Lays the frame out (`E/AudioEditorCanvas.swift:274-301`) and
    /// records the handles and the pill in the tree.
    fn prepare(
        &self,
        scene: &Scene,
        bounds: Bounds<Pixels>,
        recorder: &mut ChildRecorder,
        painted: &mut Painted,
        window: &Window,
    ) -> Prepared {
        let b = local(bounds);
        let wave = geometry::wave_rect(b);
        let ruler = Rect {
            height: RULER_HEIGHT.min(b.height),
            ..b
        };
        let gutter = Rect {
            x: 0.,
            y: wave.y,
            width: wave.x,
            height: wave.height,
        };
        let mut out = Prepared {
            ruler,
            gutter,
            width: b.width,
            body: None,
        };
        if !(wave.width > 0. && wave.height > 0.) {
            return out;
        }
        let o = bounds.origin;
        let row = &self.region.row;
        let axis = self.axis;
        let media = self.media_frames();
        let channels = self
            .region
            .media
            .as_ref()
            .map_or(1, |m| usize::from(m.channels))
            .max(1);
        let offline = self.offline();
        // The tree: one item per hit area, in hit order.
        for (h, r) in geometry::handles(row, &axis, wave) {
            recorder.record(
                "button",
                h.a11y_label(),
                canvas_rect(o, r.x, r.y, r.width, r.height),
                true,
                false,
            );
        }
        let mut body = Body {
            wave,
            outside: outside(&axis, media, wave),
            ticks: vec![],
            ruler_labels: vec![],
            scale_lines: vec![],
            scale_labels: vec![],
            span: None,
            file: None,
            file_masks: vec![],
            hatch: None,
            region: None,
            handles: vec![],
            readout: None,
        };
        // The ruler: marks inside the file only, labels 80 points apart
        // (`:325-347`).
        let rate = self.region.media.as_ref().map_or(0, |m| m.sample_rate);
        let mut last = f32::NEG_INFINITY;
        for m in ruler_marks(&axis, wave.width, rate) {
            if m.x < 0. || axis.frame_at(m.x) > media as f64 + 0.5 {
                continue;
            }
            let x = wave.x + m.x;
            body.ticks.push(Rect {
                x,
                y: ruler.max_y() - XS,
                width: 1.,
                height: XS,
            });
            if x - last < RULER_LABEL_GAP {
                continue;
            }
            last = x;
            body.ruler_labels.push(Label {
                x: x + XXS,
                y: ruler.y + ((ruler.height - XS - LINE) / 2.).max(0.),
                line: shape(&m.label, colours::scale_text(), CAPTION, window),
            });
        }
        // The level scale: lines across the wave, labels held inside
        // their band, one that would reach the last left out (`:353-377`).
        let band = wave.height / channels as f32;
        let (mut k, mut last): (usize, Option<f32>) = (0, None);
        for mark in scale_marks(self.amplitude, channels, wave) {
            body.scale_lines.push(Rect {
                x: wave.x,
                y: mark.y - 0.5,
                width: wave.width,
                height: 1.,
            });
            let line = shape(&mark.label, colours::scale_text(), CAPTION, window);
            let w = f32::from(line.width);
            let top = wave.y + band * k as f32;
            let y = (mark.y - LINE / 2.).max(top).min(top + band - LINE);
            if last.is_none_or(|l| y >= l) {
                body.scale_labels.push(Label {
                    x: gutter.max_x() - XS - w,
                    y,
                    line,
                });
                last = Some(y + LINE);
            }
            // "−∞", at the centre, closes a band.
            if mark.label.ends_with('\u{221E}') {
                k += 1;
                last = None;
            }
        }
        let region_full = region_rect(row, &axis, wave);
        let vis = region_full
            .intersection(&wave)
            .filter(|v| v.width > 0. && v.x.is_finite());
        // The span's own rect: its columns line up with the envelope's.
        let span = geometry::span(&axis, wave.width, media).and_then(|s| {
            let r = Rect {
                x: wave.x + s.x,
                y: wave.y,
                width: s.width,
                height: wave.height,
            };
            (r.width > 0. && r.x.is_finite()).then_some((s, r))
        });
        if let Some((s, span_rect)) = span {
            painted.span_columns = s.columns;
            body.span = Some(span_rect);
            let look = self.look.as_ref();
            let rows = look
                .and_then(|l| l.overview.as_deref())
                .filter(|_| !offline);
            let envelope = look.and_then(|l| l.envelope.as_deref().map(Vec::as_slice));
            painted.overview_columns = rows.map(|r| r.columns);
            painted.envelope_columns = envelope.map(<[f32]>::len);
            // The file's audio outside the region, dimmed (Ruling 3): not
            // under the region's fill.
            if let Some(rows) = rows {
                let file = geometry::shaped(rows, None, self.amplitude);
                painted.file_bars = waveform_bars(&file, span_rect).len();
                body.file = Some(file);
                body.file_masks = match vis {
                    Some(v) => [
                        Rect {
                            width: (v.x - wave.x).max(0.),
                            ..wave
                        },
                        Rect {
                            x: v.max_x(),
                            width: (wave.max_x() - v.max_x()).max(0.),
                            ..wave
                        },
                    ]
                    .into_iter()
                    .filter(|r| r.width > 0.)
                    .collect(),
                    None => vec![wave],
                };
            }
            if offline {
                body.hatch = span_rect.intersection(&wave);
                painted.hatched = body.hatch.is_some();
            }
            if let Some(v) = vis {
                // Rows held for another span are stretched over this one:
                // the envelope is fitted to the overview's columns.
                let fitted = rows
                    .zip(envelope)
                    .map(|(r, e)| (r, fit_envelope(e, r.columns as usize)));
                let heard = fitted
                    .as_ref()
                    .map(|(r, e)| geometry::shaped(r, Some(e), self.amplitude));
                painted.heard_bars = heard
                    .as_ref()
                    .map_or(0, |h| waveform_bars(h, span_rect).len());
                let envelope_lines = envelope
                    .map(|e| {
                        (0..channels)
                            .map(|k| {
                                geometry::envelope_line(e, self.amplitude, k, channels, span_rect)
                            })
                            .filter(|p| !p.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                // Clip marks along each band's top.
                let mut clips = vec![];
                if let Some((r, e)) = &fitted
                    && r.columns > 0
                {
                    let w = span_rect.width / r.columns as f32;
                    for k in 0..channels {
                        for c in geometry::clip_columns(r, e, Some(k)) {
                            clips.push(Rect {
                                x: span_rect.x + c as f32 * w,
                                y: wave.y + band * k as f32,
                                width: w.max(1.),
                                height: XXS,
                            });
                        }
                    }
                }
                // A crossfade's X over the fade-in area (plan 6c).
                let cross = if row.crossfade {
                    let x = fade_in_x(row, region_full);
                    let p = |x, y| Point { x, y };
                    vec![
                        (p(region_full.x, region_full.max_y()), p(x, region_full.y)),
                        (p(region_full.x, region_full.y), p(x, region_full.max_y())),
                    ]
                } else {
                    vec![]
                };
                let pill = if offline {
                    let line = shape(OFFLINE, colors::offline(), CAPTION, window);
                    offline_pill_rect(row, v, f32::from(line.width), LINE).map(|p| {
                        recorder.record(
                            "text",
                            OFFLINE,
                            canvas_rect(o, p.x, p.y, p.width, p.height),
                            true,
                            false,
                        );
                        (
                            p,
                            Label {
                                x: p.x + XS,
                                y: p.y + 1.,
                                line,
                            },
                        )
                    })
                } else {
                    None
                };
                body.region = Some(RegionPaint {
                    vis: v,
                    heard,
                    envelope: envelope_lines,
                    clips,
                    cross,
                    pill,
                });
            }
        }
        // The handles, the pressed one in `handle_selected` (`:488-514`).
        for (h, rect) in drawn(row, &axis, wave) {
            let active = scene.pressed == Some(h);
            let colour = if active {
                colours::handle_selected()
            } else {
                colours::handle()
            };
            let pick = |(on, off): (f32, f32)| if active { on } else { off };
            body.handles.push(match h {
                AudioHandle::FadeIn | AudioHandle::FadeOut | AudioHandle::Crossfade => {
                    HandlePaint {
                        rect,
                        fill: colour,
                        line: None,
                    }
                }
                AudioHandle::Start | AudioHandle::End => HandlePaint {
                    rect,
                    fill: alpha(colour, pick(EDGE_FILL_ALPHA)),
                    line: Some((
                        Rect {
                            x: if h == AudioHandle::Start {
                                rect.x
                            } else {
                                rect.max_x() - XXS
                            },
                            width: XXS,
                            ..rect
                        },
                        alpha(colour, pick(EDGE_LINE_ALPHA)),
                    )),
                },
                AudioHandle::Gain => HandlePaint {
                    rect,
                    fill: alpha(colour, pick(GAIN_ALPHA)),
                    line: None,
                },
            });
        }
        // The readout (Swift `RegionDrawing.readout`).
        body.readout = scene.readout.as_ref().map(|(text, at)| {
            let line = shape(text, bar_colors::readout_text(), LABEL, window);
            let w = f32::from(line.width);
            (
                Rect {
                    x: at.x,
                    y: at.y,
                    width: w + 8.,
                    height: LINE + 4.,
                },
                Label {
                    x: at.x + XS,
                    y: at.y + XXS,
                    line,
                },
            )
        });
        out.body = Some(body);
        out
    }
}

/// Beyond the file, inside the wave (`:303-316`).
fn outside(axis: &FrameAxis, media: u64, wave: Rect) -> Vec<Rect> {
    let x0 = wave.x + axis.x(0.);
    let x1 = wave.x + axis.x(media as f64);
    if !(x0.is_finite() && x1.is_finite()) {
        return vec![];
    }
    let mut out = vec![];
    if x0 > wave.x {
        out.push(Rect {
            width: x0.min(wave.max_x()) - wave.x,
            ..wave
        });
    }
    if x1 < wave.max_x() {
        let from = x1.max(wave.x);
        out.push(Rect {
            x: from,
            width: wave.max_x() - from,
            ..wave
        });
    }
    out
}

fn stroke(
    lines: &[(Point, Point)],
    width: f32,
    o: gpui::Point<Pixels>,
    colour: Hsla,
    window: &mut Window,
) {
    if lines.is_empty() {
        return;
    }
    let mut p = PathBuilder::stroke(px(width));
    for (a, b) in lines {
        p.move_to(point(o.x + px(a.x), o.y + px(a.y)));
        p.line_to(point(o.x + px(b.x), o.y + px(b.y)));
    }
    if let Ok(path) = p.build() {
        window.paint_path(path, colour);
    }
}

fn polyline(points: &[Point], o: gpui::Point<Pixels>, colour: Hsla, window: &mut Window) {
    let Some((first, rest)) = points.split_first() else {
        return;
    };
    let mut p = PathBuilder::stroke(px(ENVELOPE_WIDTH));
    p.move_to(point(o.x + px(first.x), o.y + px(first.y)));
    for q in rest {
        p.line_to(point(o.x + px(q.x), o.y + px(q.y)));
    }
    if let Ok(path) = p.build() {
        window.paint_path(path, colour);
    }
}

impl Label {
    fn paint(&self, o: gpui::Point<Pixels>, window: &mut Window, cx: &mut App) {
        self.line
            .paint(
                point(o.x + px(self.x), o.y + px(self.y)),
                px(LINE),
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
    }
}

impl Prepared {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let o = bounds.origin;
        let r = |q: Rect| canvas_rect(o, q.x, q.y, q.width, q.height);
        let mask = |q: Rect| ContentMask { bounds: r(q) };
        // The canvas, the ruler and the gutter, with their separators.
        window.paint_quad(fill(bounds, rgb(colors::canvas())));
        window.paint_quad(fill(r(self.ruler), rgb(colors::ruler())));
        window.paint_quad(fill(r(self.gutter), rgb(colors::ruler())));
        let sep = rgb(colors::separator());
        window.paint_quad(fill(
            r(Rect {
                x: 0.,
                y: self.ruler.max_y() - 1.,
                width: self.width,
                height: 1.,
            }),
            sep,
        ));
        window.paint_quad(fill(
            r(Rect {
                x: self.gutter.max_x() - 1.,
                width: 1.,
                ..self.gutter
            }),
            sep,
        ));
        let Some(b) = self.body else {
            return;
        };
        let wave = b.wave;
        // Beyond the file.
        for q in &b.outside {
            window.paint_quad(fill(r(*q), colours::outside()));
        }
        // The ruler.
        let ruler_area = Rect {
            x: wave.x,
            width: wave.width,
            ..self.ruler
        };
        window.with_content_mask(Some(mask(ruler_area)), |window| {
            for t in &b.ticks {
                window.paint_quad(fill(r(*t), colours::scale_line()));
            }
            for l in &b.ruler_labels {
                l.paint(o, window, cx);
            }
        });
        // The scale.
        for q in &b.scale_lines {
            window.paint_quad(fill(r(*q), colours::scale_line()));
        }
        for l in &b.scale_labels {
            l.paint(o, window, cx);
        }
        // The file's waveform outside the region, dimmed.
        if let (Some(file), Some(span)) = (&b.file, b.span) {
            for m in &b.file_masks {
                window.with_content_mask(Some(mask(*m)), |window| {
                    if let Some(p) = waveform_path(file, span, o)
                        && let Ok(path) = p.build()
                    {
                        window.paint_path(path, colours::wave_outside());
                    }
                });
            }
        }
        // Offline hatching.
        if let Some(h) = b.hatch {
            window.with_content_mask(Some(mask(wave)), |window| {
                stroke(
                    &hatch_lines(h),
                    1.,
                    o,
                    with_alpha(colors::offline(), colors::OFFLINE_HATCH_ALPHA),
                    window,
                );
            });
        }
        if let Some(reg) = &b.region {
            let v = reg.vis;
            // The region's fill, as the arrangement fills a region.
            window.paint_quad(fill(r(v), colors::region_fill()));
            window.with_content_mask(Some(mask(v)), |window| {
                // The shaped waveform.
                if let (Some(heard), Some(span)) = (&reg.heard, b.span)
                    && let Some(p) = waveform_path(heard, span, o)
                    && let Ok(path) = p.build()
                {
                    window.paint_path(path, colours::wave());
                }
                // The envelope line, the clip marks and the X.
                for line in &reg.envelope {
                    polyline(line, o, colours::envelope(), window);
                }
                for c in &reg.clips {
                    window.paint_quad(fill(r(*c), colours::clip()));
                }
                stroke(&reg.cross, 1., o, rgb(colors::tick()).into(), window);
            });
            // The outline.
            window.paint_quad(quad(
                r(Rect {
                    x: v.x + 0.5,
                    y: v.y + 0.5,
                    width: (v.width - 1.).max(0.),
                    height: (v.height - 1.).max(0.),
                }),
                px(0.),
                gpui::transparent_black(),
                px(1.),
                rgb(colors::region_line()),
                BorderStyle::Solid,
            ));
            // The "Offline" pill.
            if let Some((p, label)) = &reg.pill {
                window.paint_quad(
                    fill(r(*p), rgb(colors::offline_pill()))
                        .corner_radii(px(crate::appearance::corner(colors::RADIUS))),
                );
                label.paint(o, window, cx);
            }
        }
        // The handles.
        window.with_content_mask(Some(mask(wave)), |window| {
            let radius = px(crate::appearance::corner(RADIUS_S));
            for h in &b.handles {
                window.paint_quad(fill(r(h.rect), h.fill).corner_radii(radius));
                if let Some((line, colour)) = h.line {
                    window.paint_quad(fill(r(line), colour));
                }
            }
        });
        // The readout.
        if let Some((q, label)) = &b.readout {
            window.paint_quad(
                fill(r(*q), rgb(bar_colors::readout()))
                    .corner_radii(px(crate::appearance::corner(RADIUS_S))),
            );
            label.paint(o, window, cx);
        }
    }
}

/// The canvas: drawn, its tree recorded, the pointer, keys, wheel and
/// pinch handled. `scope` is its own container.
pub(super) fn canvas_area(
    view: &AudioEditorView,
    state: Option<CanvasState>,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let weak = cx.entity().downgrade();
    let layout = view.layout.clone();
    let painted = view.painted.clone();
    let defers = view.defers.clone();
    let scene = Scene {
        pressed: view.press.as_ref().map(|p| p.handle()),
        readout: view.readout.clone(),
    };
    let mut recorder = scope.children();
    let painter = canvas(
        move |bounds, window, cx| {
            layout.set(bounds);
            let state = state?;
            let mut p = Painted::default();
            let prepared = state.prepare(&scene, bounds, &mut recorder, &mut p, window);
            *painted.borrow_mut() = Some(p);
            frame_work(&state, bounds, &defers, cx);
            Some(prepared)
        },
        move |bounds, prepared, window, cx| {
            let Some(prepared) = prepared else {
                return;
            };
            prepared.paint(bounds, window, cx);
            // A press follows the pointer anywhere in the window.
            let moved = weak.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.pressed_button == Some(MouseButton::Left) {
                    moved
                        .update(cx, |this, cx| {
                            this.audio_drag_to(e.position, e.modifiers, cx)
                        })
                        .ok();
                }
            });
            let released = weak.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                    released
                        .update(cx, |this, cx| {
                            this.audio_release_at(e.position, e.modifiers, cx)
                        })
                        .ok();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div()
        .id("audio-editor-canvas")
        .track_focus(&view.focus)
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                this.audio_mouse_down(e, window, cx)
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                this.audio_menu_press(e, window, cx)
            }),
        )
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
            if e.keystroke.key == "escape" && this.audio_escape(cx) {
                cx.stop_propagation();
            }
        }))
        .on_scroll(cx.listener(|this, e, _, cx| this.audio_wheel(e, cx)))
        .on_pinch(cx.listener(|this, e, _, cx| this.audio_pinch(e, cx)))
        .child(painter)
        .child(scope.this("group", TITLE, true))
        .child(scope.clip())
        .into_any_element()
}

/// After a frame's layout: one deferred sync when the wave's width or the
/// region shown changed, one deferred read when the rows held need one;
/// nothing when nothing changed.
fn frame_work(state: &CanvasState, bounds: Bounds<Pixels>, defers: &Rc<Cell<u64>>, cx: &mut App) {
    let doc = state.doc;
    let width = finite(geometry::wave_rect(local(bounds)).width);
    let event = state.region.row.id;
    if width != state.synced_width || (width > 0. && state.shown_region != Some(event)) {
        defers.set(defers.get() + 1);
        let app = state.app.clone();
        cx.defer(move |cx| {
            app.update(cx, |s, cx| {
                let wrote = s
                    .store
                    .with_document(doc, |d, _| {
                        let before = d.audio_editor_writes();
                        d.audio_editor_sync(width);
                        d.audio_editor_writes() != before
                    })
                    .unwrap_or(false);
                if wrote {
                    cx.notify();
                }
            });
        });
    }
    if let (Some(want), Some(look)) = (&state.want, &state.look)
        && look.needs
    {
        defers.set(defers.get() + 1);
        let (app, want) = (state.app.clone(), want.clone());
        cx.defer(move |cx| {
            app.update(cx, |s, _| {
                s.store.want_audio_wave(doc, want);
            });
        });
    }
}

/// The canvas's shape menu at its press (`E/RegionDrawing.swift:290-309`),
/// recorded in `scope` (the pane's).
pub(super) fn shape_menu(
    view: &AudioEditorView,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> Vec<AnyElement> {
    let Some(m) = &view.menu else {
        return vec![];
    };
    let size = window.viewport_size();
    let backdrop = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("audio-editor-canvas-menu-backdrop")
                .w(size.width)
                .h(size.height)
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                    this.audio_editor.menu = None;
                    cx.notify();
                })),
        ),
    )
    .with_priority(1)
    .into_any_element();
    let mut list = menu_list("audio-editor-canvas-menu", scope);
    let event = m.event;
    for (n, (title, checked, pick)) in m.items.iter().cloned().enumerate() {
        let mark = if checked { "\u{2713} " } else { "    " };
        list = list.row(
            div()
                .id(("audio-editor-canvas-menu-item", n))
                .relative()
                .px_3()
                .py_1()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(bar_colors::button())))
                .child(format!("{mark}{title}"))
                .child(scope.control_selected("menuitem", &title, true, None, checked))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.audio_pick_menu(event, pick.clone(), cx);
                })),
            checked,
        );
    }
    let at = point(px(m.at.x), px(m.at.y));
    let list = deferred(popup_anchor().position(at).child(list))
        .with_priority(2)
        .into_any_element();
    vec![backdrop, list]
}

impl AudioEditorView {
    /// How many syncs and reads the frames deferred (a test seam: a steady
    /// pane defers none).
    pub fn defers(&self) -> u64 {
        self.defers.get()
    }

    /// What the last frame painted (a test seam).
    pub fn painted(&self) -> Option<Painted> {
        self.painted.borrow().clone()
    }

    /// Window point `p` in canvas points.
    fn local_point(&self, p: gpui::Point<Pixels>) -> Point {
        let o = self.layout.get().origin;
        Point {
            x: f32::from(p.x - o.x),
            y: f32::from(p.y - o.y),
        }
    }

    /// The wave rect at the last draw, canvas points.
    fn wave(&self) -> Rect {
        geometry::wave_rect(local(self.layout.get()))
    }
}

impl DocumentWindow {
    /// Drops the canvas's press and its readout: its gesture, and only
    /// its own, is cancelled with no undo step. Whether there was one.
    pub(super) fn audio_drop_press(&mut self, cx: &mut Context<Self>) -> bool {
        self.audio_editor.readout = None;
        let Some(press) = self.audio_editor.press.take() else {
            return false;
        };
        self.with_model(cx, |d| d.audio_cancel(press));
        true
    }

    /// The window lost the keyboard: the press is cancelled. The Mixer
    /// window and an editor window hold none (Ruling 1), so another
    /// window losing it ends nothing of the pane's.
    pub(crate) fn audio_deactivated(&mut self, cx: &mut Context<Self>) {
        if self.kind() != WindowKind::Document {
            return;
        }
        if self.audio_drop_press(cx) {
            cx.notify();
        }
    }

    /// The document window closes: the press goes first (no undo step).
    pub(crate) fn audio_closing(view: &mut AudioEditorView, d: &mut DocumentModel) {
        view.readout = None;
        if let Some(press) = view.press.take() {
            d.audio_cancel(press);
        }
    }

    /// While a press is held, each frame checks it is still the editor's
    /// (its region shown, the pane on the editor, its gesture open). A
    /// stale one is cancelled, deferred: that covers prune and the view
    /// switches.
    pub(crate) fn audio_check_press(&mut self, cx: &mut Context<Self>) {
        let Some(press) = &self.audio_editor.press else {
            return;
        };
        let stale = self
            .read_model(cx, |d| d.audio_press_stale(press))
            .unwrap_or(true);
        if !stale {
            return;
        }
        let weak = cx.entity().downgrade();
        cx.defer(move |cx| {
            weak.update(cx, |this, cx| {
                if this.audio_drop_press(cx) {
                    cx.notify();
                }
            })
            .ok();
        });
    }

    /// Escape with a press, or with the editor's drag still open, cancels
    /// it (no undo step); otherwise it goes on up (`:141-151`).
    fn audio_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.audio_drop_press(cx) {
            cx.notify();
            return true;
        }
        let dragging = self
            .read_model(cx, DocumentModel::audio_dragging)
            .unwrap_or(false);
        if dragging {
            self.with_model(cx, DocumentModel::audio_end_drag);
            return true;
        }
        false
    }

    /// A left press grabs the handle under it, after the zero-crossing
    /// preference is read, and takes the keyboard. A press still held
    /// (its release went elsewhere) is cancelled first (10d Outcome 4).
    fn audio_mouse_down(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.audio_drop_press(cx);
        self.audio_editor.close_menu();
        window.focus(&self.audio_editor.focus, cx);
        let at = self.audio_editor.local_point(e.position);
        let wave = self.audio_editor.wave();
        let option = e.modifiers.alt;
        let doc = self.doc();
        let press = self.app().clone().update(cx, |s, cx| {
            cx.notify();
            let zero = s.editing.zero_crossings();
            s.store
                .with_document(doc, |d, _| {
                    d.set_zero_crossings(zero);
                    d.audio_press(at, wave, option)
                })
                .flatten()
        });
        self.audio_editor.press = press;
        cx.notify();
    }

    /// The pointer moved with the button down: the press drags (⇧ fine).
    fn audio_drag_to(
        &mut self,
        at: gpui::Point<Pixels>,
        m: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(mut press) = self.audio_editor.press.take() else {
            return;
        };
        let p = self.audio_editor.local_point(at);
        let wave_top = self.audio_editor.wave().y;
        let (readout, stale) = self
            .with_model(cx, |d| {
                let r = d.audio_drag(&mut press, p, m.shift);
                (r, d.audio_press_stale(&press))
            })
            .unwrap_or((None, true));
        if stale {
            // Refused, or its own gesture already ended: the press goes.
            self.audio_editor.readout = None;
            cx.notify();
            return;
        }
        self.audio_editor.readout = readout.map(|t| {
            (
                t,
                Point {
                    x: p.x + M,
                    y: (p.y - XL).max(wave_top),
                },
            )
        });
        self.audio_editor.press = Some(press);
        cx.notify();
    }

    /// The button is up: the drag ends as one undo step; an unmoved
    /// ⌥-press on the gain band resets the gain.
    fn audio_release_at(
        &mut self,
        at: gpui::Point<Pixels>,
        m: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(press) = self.audio_editor.press.take() else {
            return;
        };
        self.audio_editor.readout = None;
        let p = self.audio_editor.local_point(at);
        self.with_model(cx, |d| d.audio_release(press, p, m.shift));
        cx.notify();
    }

    /// The wheel: with the secondary modifier it zooms about the pointer,
    /// else it scrolls in time by the larger of its turns (`:245-256`).
    fn audio_wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let (precise, dx, dy) = match e.delta {
            ScrollDelta::Pixels(p) => (true, f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(p) => (false, p.x, p.y),
        };
        let x = self.audio_editor.local_point(e.position).x - self.audio_editor.wave().x;
        if e.modifiers.secondary(cx) {
            let factor = WheelScroll::zoom_factor(dy, precise);
            self.with_model(cx, |d| d.audio_zoom(factor, x));
        } else {
            let (dx, dy) = WheelScroll::points(dx, dy, precise);
            let by = if dx.abs() >= dy.abs() { dx } else { dy };
            self.with_model(cx, |d| d.audio_scroll(-by));
        }
        cx.stop_propagation();
    }

    /// A pinch zooms by `1 + delta` about the pointer (`:258-260`).
    fn audio_pinch(&mut self, e: &PinchEvent, cx: &mut Context<Self>) {
        let x = self.audio_editor.local_point(e.position).x - self.audio_editor.wave().x;
        let factor = 1. + f64::from(e.delta);
        self.with_model(cx, |d| d.audio_zoom(factor, x));
        cx.stop_propagation();
    }

    /// A secondary click in a fade's area opens its shape menu at the
    /// pointer, for the region shown now (`:263-270`).
    fn audio_menu_press(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.audio_editor.close_menu();
        window.prevent_default();
        let at = self.audio_editor.local_point(e.position);
        let wave = self.audio_editor.wave();
        let menu = self
            .read_model(cx, |d| {
                let event = d.edited_region()?.row.id;
                let (h, items) = d.audio_shape_menu(at, wave)?;
                let which = match h {
                    RegionHandle::FadeOut => AudioBox::FadeOut,
                    RegionHandle::Crossfade => AudioBox::Crossfade,
                    _ => AudioBox::FadeIn,
                };
                // The four shapes in `FADE_SHAPES`' order, then Remove
                // Crossfade: each edit is built again at the pick.
                let items: Vec<(String, bool, MenuPick)> = items
                    .into_iter()
                    .enumerate()
                    .map(|(i, (title, checked, _))| {
                        let pick = FADE_SHAPES
                            .get(i)
                            .map_or(MenuPick::RemoveCrossfade, |s| MenuPick::Shape(which, s.0));
                        (title, checked, pick)
                    })
                    .collect();
                Some((event, items))
            })
            .flatten();
        self.audio_editor.menu = menu.map(|(event, items)| FadeMenu {
            event,
            at: Point {
                x: f32::from(e.position.x),
                y: f32::from(e.position.y),
            },
            items,
        });
        cx.notify();
    }

    /// A canvas menu pick drawn for region `event`: it closes the menus
    /// and acts only while `event` is still the region the editor shows, as
    /// [`DocumentWindow::audio_pick_shape`] does. A shape is set from the
    /// row shown now (`audio_set_shape`: its lengths kept, a busy read
    /// refused); Remove Crossfade only while the region still has one.
    /// Whether the guard let it through.
    pub fn audio_pick_menu(&mut self, event: u64, pick: MenuPick, cx: &mut Context<Self>) -> bool {
        self.audio_editor.close_menu();
        self.with_model(cx, |d| {
            let Some(r) = d.edited_region().filter(|r| r.row.id == event) else {
                return false;
            };
            match pick {
                MenuPick::Shape(which, shape) => d.audio_set_shape(which, shape),
                MenuPick::RemoveCrossfade => {
                    if r.row.crossfade {
                        d.edit(EditCommand::Audio {
                            edit: AudioEdit::RemoveCrossfade { event },
                        });
                    }
                }
            }
            true
        })
        .unwrap_or(false)
    }
}
