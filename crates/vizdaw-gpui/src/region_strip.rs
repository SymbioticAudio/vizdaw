//! The piano roll's audio region strip (Swift `RegionStripView.draw` and
//! `accessibilityChildren`, `E/RegionStripView.swift`), under the notes:
//! one line per output path, 22 points high, each with M and S buttons
//! in the side column and its audio regions beside them (the arrangement's
//! region painter, without the `Offline` pill: the strip labels its own),
//! then the line's title unless a region covers it.
//!
//! The layout is the model's (`vizdaw_app::piano_roll`); this draws it. The
//! tree is a `group` "Audio Regions", then per line its `Mute` and `Solo`
//! buttons (value `on` or `off`), then each region on screen as a button
//! labelled as the arrangement labels it, valued with its waveform's state.
//! Nothing reads the session while drawing: the waveforms held are drawn,
//! those not held are asked for after the frame, off the UI thread.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Context, DispatchPhase, ExternalPaths,
    InteractiveElement, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Styled, TextRun, Window, canvas, div, fill, px,
    quad, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{
    self as model, MeterBars, Rect, TimeAxis, region_a11y_label, region_name,
};
use vizdaw_app::drop_import::dropped_files;
use vizdaw_app::editor::{DetailSlot, Tool};
use vizdaw_app::piano_roll::{self as layout, RegionLine, StripFrame, StripPointer};
use vizdaw_app::region_waves::{RegionWant, WaveLook, WaveState};
use vizdaw_ffi::{OverviewRows, OverviewStateRow};

pub use vizdaw_app::piano_roll::{AUDIO, GROUP};

use crate::appearance;
use crate::arrangement::{canvas_rect, colors, machine_modifiers, paint_readout, paint_text};
use crate::fade_menu::{self, FadeMenu};
use crate::piano_roll::PianoRoll;
use crate::region_drawing::{BAND, RegionDraw, paint_region_with, visible_want, wave_rect};
use crate::registry::{ChildRecorder, RegistryScope};
use crate::shell::DocumentWindow;
use crate::strip_palette::tokens;

/// The caption size the labels and titles are drawn at, and the height
/// a title takes (Swift `theme.type.caption`).
const CAPTION: f32 = 10.;
const TITLE_HEIGHT: f32 = 12.;

/// A region as the strip draws it: its waveform's look, whether its media
/// is offline and its two labels.
#[derive(Debug, Clone)]
pub(crate) struct RegionLook {
    pub(crate) look: WaveLook,
    pub(crate) offline: bool,
    /// What is drawn on the region (`strip_label`).
    pub(crate) label: String,
    /// Its tree label.
    pub(crate) a11y: String,
}

/// What the strip draws of the document this frame.
#[derive(Debug, Clone)]
pub(crate) struct StripState {
    pub(crate) lines: Vec<RegionLine>,
    /// Mute and solo by output, from the mixer (empty before it is made).
    pub(crate) buttons: HashMap<u64, (bool, bool)>,
    pub(crate) regions: HashMap<u64, RegionLook>,
    pub(crate) selected: HashSet<u64>,
    /// Regions show their handles with the Arrow only.
    pub(crate) tool: Tool,
    /// Some line has an output and no mixer was made (or refused): the
    /// strip makes it, once.
    pub(crate) needs_mixer: bool,
}

impl StripState {
    /// The strip of `slot`'s roll showing `axis`; `None` while it is
    /// hidden in the layout or no shown track holds a region.
    pub(crate) fn of(
        d: &DocumentModel,
        slot: DetailSlot,
        axis: &TimeAxis,
        bars: &MeterBars,
    ) -> Option<StripState> {
        if !d.layout().piano_roll.show_regions {
            return None;
        }
        let lines = d.roll_region_lines_in(slot);
        if lines.is_empty() {
            return None;
        }
        let buttons = d
            .roll_output_strips()
            .into_iter()
            .map(|(o, s)| (o, (s.mute, s.solo)))
            .collect();
        let media = d.media_rows();
        let tpp = axis.ticks_per_point();
        let mut lane_names: HashMap<(u64, u64), Option<String>> = HashMap::new();
        let mut regions = HashMap::new();
        for item in lines.iter().flat_map(|l| &l.items) {
            let lane = (item.lane.seq, item.lane.lane);
            let lane_name = lane_names
                .entry(lane)
                .or_insert_with(|| d.roll_row(item.lane).map(|r| r.name));
            let look = d.roll_region_wave_in(slot, &item.row, &media, tpp);
            let offline = look.state == WaveState::Offline;
            let file = item
                .row
                .media
                .and_then(|id| media.iter().find(|m| m.id == id))
                .map(|m| m.name.as_str());
            regions.insert(
                item.row.id,
                RegionLook {
                    label: layout::strip_label(lane_name.as_deref().unwrap_or(""), offline),
                    a11y: region_a11y_label(
                        &item.row,
                        &region_name(&item.row, file),
                        lane_name.as_deref().unwrap_or("a track"),
                        bars,
                        offline,
                    ),
                    look,
                    offline,
                },
            );
        }
        let needs_mixer =
            lines.iter().any(|l| l.output.is_some()) && d.mixer().is_none() && !d.mixer_refused();
        Some(StripState {
            lines,
            buttons,
            regions,
            selected: d.selection().events.iter().copied().collect(),
            tool: d.tool(),
            needs_mixer,
        })
    }
}

/// One region on screen, laid out for painting.
struct RegionPaint {
    draw: RegionDraw,
    label: String,
}

/// One line, laid out for painting.
struct LineDraw {
    index: usize,
    /// Mute and solo, when the line has an output.
    buttons: Option<(bool, bool)>,
    regions: Vec<RegionPaint>,
    /// The title and where it goes (left out when a region covers it).
    title: Option<(String, Rect)>,
}

/// One frame of the strip, laid out in strip points.
struct Prepared {
    lines: Vec<LineDraw>,
}

/// The strip's width of `text` at the caption size.
fn text_width(text: &str, window: &Window) -> f32 {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: rgb(colors::label()).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(text.to_owned().into(), px(CAPTION), &[run], None)
            .width,
    )
}

/// The rows a region draws: those held, when drawable, over the slice
/// they cover (none for offline media).
fn wave_of(
    look: &RegionLook,
    rect: Rect,
    axis: &TimeAxis,
) -> Vec<(Rect, std::sync::Arc<OverviewRows>)> {
    let drawable = |rows: &OverviewRows| {
        matches!(
            rows.state,
            OverviewStateRow::Ready | OverviewStateRow::Coarse
        )
    };
    match look.look.held.as_ref().filter(|h| drawable(&h.rows)) {
        Some(h) if !look.offline => vec![(
            wave_rect(
                rect,
                layout::SIDE + axis.x(h.slice.from_tick),
                layout::SIDE + axis.x(h.slice.to_tick),
            ),
            h.rows.clone(),
        )],
        _ => vec![],
    }
}

/// Lays out the frame in `bounds`, recording the tree (buttons, then the
/// regions on screen, line by line); the reads the waveforms need.
fn prepare(
    state: &StripState,
    axis: &TimeAxis,
    bounds: Bounds<Pixels>,
    window: &Window,
    recorder: &mut ChildRecorder,
) -> (Prepared, Vec<RegionWant>) {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let area = Rect {
        x: layout::SIDE,
        y: 0.,
        width: (w - layout::SIDE).max(0.),
        height: h,
    };
    let o = bounds.origin;
    let mut wants = vec![];
    let mut lines = vec![];
    for (i, line) in state.lines.iter().enumerate() {
        let buttons = line
            .output
            .map(|o| state.buttons.get(&o).copied().unwrap_or((false, false)));
        if let Some((mute, solo)) = buttons {
            for (verb, r, on) in [
                ("Mute", layout::mute_rect(i), mute),
                ("Solo", layout::solo_rect(i), solo),
            ] {
                recorder.record_value(
                    "button",
                    &format!("{verb} {}", line.title),
                    canvas_rect(o, r.x, r.y, r.width, r.height),
                    on,
                    if on { "on" } else { "off" },
                );
            }
        }
        let mut regions = vec![];
        for item in &line.items {
            let Some(look) = state.regions.get(&item.row.id) else {
                continue;
            };
            let r = layout::rect(&item.row, i, axis);
            let Some(shown) = r.intersection(&area) else {
                continue;
            };
            let selected = state.selected.contains(&item.row.id);
            recorder.record_value(
                "button",
                &look.a11y,
                canvas_rect(o, shown.x, shown.y, shown.width, shown.height),
                selected,
                look.look.state.as_str(),
            );
            // The ticks asked for are the axis's: the side column is not
            // part of them.
            let on_axis = Rect {
                x: r.x - layout::SIDE,
                ..r
            };
            wants.extend(visible_want(
                &item.row, &look.look, on_axis, 0., area.width, axis,
            ));
            regions.push(RegionPaint {
                draw: RegionDraw {
                    row: item.row.clone(),
                    rect: r,
                    offline: look.offline,
                    selected,
                    handles: state.tool == Tool::Arrow,
                    wave: wave_of(look, r, axis),
                    // Untinted, as Swift's strip.
                    tint: None,
                },
                label: look.label.clone(),
            });
        }
        let title_rect = Rect {
            x: layout::SIDE + 4.,
            y: layout::ROW_HEIGHT * i as f32 + 4.,
            width: text_width(&line.title, window),
            height: TITLE_HEIGHT,
        };
        let title = (!layout::title_covered(title_rect, line, i, axis))
            .then(|| (line.title.clone(), title_rect));
        lines.push(LineDraw {
            index: i,
            buttons,
            regions,
            title,
        });
    }
    (Prepared { lines }, wants)
}

impl Prepared {
    /// `readout`: a gain drag's, in strip points.
    fn paint(
        self,
        bounds: Bounds<Pixels>,
        readout: Option<(String, model::Point)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let o = bounds.origin;
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, rgb(colors::ruler())));
            window.paint_quad(fill(canvas_rect(o, 0., 0., w, 1.), colors::separator()));
            let t = tokens();
            for line in self.lines {
                if let Some((mute, solo)) = line.buttons {
                    paint_button(
                        "M",
                        layout::mute_rect(line.index),
                        mute,
                        t.state_mute,
                        o,
                        window,
                        cx,
                    );
                    paint_button(
                        "S",
                        layout::solo_rect(line.index),
                        solo,
                        t.state_solo,
                        o,
                        window,
                        cx,
                    );
                }
                let area = canvas_rect(o, layout::SIDE, 0., (w - layout::SIDE).max(0.), h);
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                    for r in &line.regions {
                        paint_region_with(&r.draw, o, false, window, cx);
                        paint_label(r, o, window, cx);
                    }
                    if let Some((title, at)) = &line.title {
                        paint_text(
                            title,
                            o.x + px(at.x),
                            o.y + px(at.y),
                            t.text_secondary,
                            window,
                            cx,
                        );
                    }
                });
            }
            if let Some((text, at)) = &readout {
                paint_readout(text, *at, o, window, cx);
            }
        });
    }
}

/// An M or S button (Swift `RegionStripView.button`): the state colour
/// when lit, else the raised surface, outlined; its letter in the ink
/// that reads on the fill.
fn paint_button(
    letter: &str,
    r: Rect,
    on: bool,
    lit: u32,
    o: gpui::Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let t = tokens();
    let radius = px(appearance::corner(t.radius));
    let fill_colour = if on { lit } else { t.surface_raised };
    window.paint_quad(
        fill(
            canvas_rect(o, r.x, r.y, r.width, r.height),
            rgb(fill_colour),
        )
        .corner_radii(radius),
    );
    window.paint_quad(quad(
        canvas_rect(o, r.x + 0.5, r.y + 0.5, r.width - 1., r.height - 1.),
        radius,
        gpui::transparent_black(),
        px(1.),
        gpui::rgba(t.separator),
        BorderStyle::Solid,
    ));
    let ink = if on {
        appearance::legend_on(appearance::current(), fill_colour)
    } else {
        t.text_primary
    };
    paint_text(
        letter,
        o.x + px(r.x + 5.),
        o.y + px(r.y + 1.),
        ink,
        window,
        cx,
    );
}

/// A region's label under its gain band (Swift `drawStripLabel`): the
/// text colour on the region fill; an offline one in the offline colour
/// on the offline label's background.
fn paint_label(r: &RegionPaint, o: gpui::Point<Pixels>, window: &mut Window, cx: &mut App) {
    if r.label.is_empty() {
        return;
    }
    let at = (r.draw.rect.x + 4., r.draw.rect.y + BAND + 0.5);
    if r.draw.offline {
        let width = text_width(&r.label, window);
        window.paint_quad(
            fill(
                canvas_rect(o, at.0 - 4., at.1 - 0.5, width + 8., TITLE_HEIGHT + 1.),
                rgb(colors::offline_pill()),
            )
            .corner_radii(px(appearance::corner(colors::RADIUS))),
        );
    }
    let ink = if r.draw.offline {
        colors::offline()
    } else {
        tokens().text_primary
    };
    paint_text(&r.label, o.x + px(at.0), o.y + px(at.1), ink, window, cx);
}

/// The strip under the notes: one canvas the roll's full width, recorded
/// in `scope` (the group, then its buttons and regions as drawn).
pub(crate) fn render(
    roll: &PianoRoll,
    state: StripState,
    axis: TimeAxis,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let height = layout::height(state.lines.len());
    let menu = roll.strip_menu.as_ref();
    let mut recorder = scope.children();
    let slot = roll.slot;
    let readout = roll.strip_pointer.readout();
    let layout_cell = roll.strip_layout.clone();
    let asked = roll.mixer_asked.clone();
    let weak = cx.entity().downgrade();
    let weak_events = weak.clone();
    let painter = canvas(
        move |bounds, window, cx| {
            layout_cell.set(bounds);
            let (prepared, wants) = prepare(&state, &axis, bounds, window, &mut recorder);
            // The waveforms not held yet are asked for after the frame,
            // off the UI thread (render reads none).
            if !wants.is_empty() {
                let tpp = axis.ticks_per_point();
                let weak = weak.clone();
                cx.defer(move |cx| {
                    weak.update(cx, |this, cx| {
                        this.want_roll_region_waves(slot, tpp, &wants, cx)
                    })
                    .ok();
                });
            }
            // The M and S buttons need the mixer: made once, after the
            // frame.
            if state.needs_mixer && !asked.get() {
                asked.set(true);
                let weak = weak.clone();
                cx.defer(move |cx| {
                    weak.update(cx, |this, cx| {
                        this.with_model(cx, |d| d.ensure_mixer());
                    })
                    .ok();
                });
            }
            prepared
        },
        move |bounds, prepared, window, cx| {
            prepared.paint(bounds, readout, window, cx);
            // A press follows the pointer anywhere in the window.
            let moved = weak_events.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.pressed_button == Some(MouseButton::Left) {
                    moved
                        .update(cx, |this, cx| {
                            this.strip_drag_to(e.position, e.modifiers, cx)
                        })
                        .ok();
                }
            });
            let released = weak_events.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                    released
                        .update(cx, |this, cx| {
                            this.strip_release(e.position, e.modifiers, cx)
                        })
                        .ok();
                }
            });
        },
    )
    .size_full();
    div()
        .id("piano-roll-strip")
        .relative()
        // Its height is the lines'; it never grows, and gives way before
        // the notes' least height and the expression pane.
        .flex_shrink(1.)
        .min_h_0()
        .w_full()
        .h(px(height))
        .overflow_hidden()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, window, cx| this.strip_press(e, window, cx)),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, e: &MouseDownEvent, _, cx| this.strip_menu_press(e, cx)),
        )
        // GPUI's drop listener carries no position: the mouse is where
        // the files were let go. It fires only for the topmost element
        // under the pointer, so a sheet or a menu over the strip gets it.
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
            this.strip_drop(paths.paths(), window.mouse_position(), cx);
        }))
        .child(painter)
        .child(scope.this("group", GROUP, true))
        .when_some(menu, |d, menu| {
            d.children(fade_menu::render(
                "strip-fade-menu",
                menu,
                |v| v.piano_roll.strip_menu = None,
                &mut scope.container(),
                cx,
            ))
        })
        .into_any_element()
}

impl DocumentWindow {
    /// Runs `f` on the document with the strip's pointer and its frame
    /// now (the roll's axis, the lines as drawn).
    fn with_strip_pointer(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentModel, &mut StripPointer, &StripFrame),
    ) {
        let slot = self.piano_roll.slot;
        let axis = *self.piano_roll.axis();
        let mut pointer = std::mem::take(&mut self.piano_roll.strip_pointer);
        let out = self.with_model(cx, |d| {
            let frame = StripFrame {
                axis,
                lines: d.roll_region_lines_in(slot),
            };
            f(d, &mut pointer, &frame);
        });
        let _ = out;
        self.piano_roll.strip_pointer = pointer;
        cx.notify();
    }

    /// Window point `at` in strip points.
    fn strip_point(&self, at: Point<Pixels>) -> model::Point {
        let o = self.piano_roll.strip_layout.get().origin;
        model::Point {
            x: f32::from(at.x - o.x),
            y: f32::from(at.y - o.y),
        }
    }

    /// Files dropped at window point `at` on this window's strip: into the
    /// track of the region under it, else the roll's edit track, at the
    /// snapped time; MIDI files as MIDI. The drop is this window's own
    /// slot's and document's. Whether anything started.
    pub fn strip_drop(
        &mut self,
        paths: &[PathBuf],
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let files = dropped_files(paths);
        if files.is_empty() {
            return false;
        }
        let slot = self.piano_roll.slot;
        let axis = *self.piano_roll.axis();
        let at = self.strip_point(at);
        self.with_model(cx, move |d| {
            let frame = StripFrame {
                axis,
                lines: d.roll_region_lines_in(slot),
            };
            d.drop_on_strip_in(slot, files, at, &frame)
        })
        .unwrap_or(false)
    }

    /// A press on the strip: the roll's canvas takes the keyboard (so
    /// Escape reaches it), then the tool machine gets the press.
    pub(crate) fn strip_press(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.piano_roll.focus, cx);
        let slot = self.piano_roll.slot;
        let at = self.strip_point(e.position);
        let m = machine_modifiers(e.modifiers);
        let clicks = u32::try_from(e.click_count).unwrap_or(u32::MAX).max(1);
        self.with_strip_pointer(cx, |d, p, f| {
            d.strip_mouse_down_in(slot, p, f, at, clicks, m)
        });
        cx.stop_propagation();
    }

    /// A right press on the strip: in a region's fade area (not the side
    /// column), the fade's shape menu opens at the pointer; elsewhere
    /// nothing (`E/RegionStripView.swift:308-322`).
    pub(crate) fn strip_menu_press(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        self.piano_roll.strip_menu = None;
        let slot = self.piano_roll.slot;
        let axis = *self.piano_roll.axis();
        let at = self.strip_point(e.position);
        let hit = self.with_model(cx, |d| {
            layout::fade_area_hit(at, &d.roll_region_lines_in(slot), &axis)
        });
        if let Some(Some((lane, row, handle))) = hit {
            self.piano_roll.strip_menu = Some(FadeMenu::of(lane, &row, handle, e.position));
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The pointer moved with the button down.
    pub(crate) fn strip_drag_to(
        &mut self,
        at: Point<Pixels>,
        m: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if !self.piano_roll.strip_pointer.pressing() {
            return;
        }
        let slot = self.piano_roll.slot;
        let at = self.strip_point(at);
        let m = machine_modifiers(m);
        self.with_strip_pointer(cx, |d, p, f| d.strip_mouse_drag_in(slot, p, f, at, m));
    }

    /// The button is up: a click, or the move's end.
    pub(crate) fn strip_release(
        &mut self,
        at: Point<Pixels>,
        m: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if !self.piano_roll.strip_pointer.pressing() {
            return;
        }
        let slot = self.piano_roll.slot;
        let at = self.strip_point(at);
        let m = machine_modifiers(m);
        self.with_strip_pointer(cx, |d, p, f| d.strip_mouse_up_in(slot, p, f, at, m));
    }

    /// Escape or the roll leaving: the press and move are dropped.
    /// Whether anything was cancelled.
    pub(crate) fn cancel_strip(&mut self, cx: &mut Context<Self>) -> bool {
        let slot = self.piano_roll.slot;
        let mut pointer = std::mem::take(&mut self.piano_roll.strip_pointer);
        let cancelled = self
            .with_model(cx, |d| d.strip_cancel_in(slot, &mut pointer))
            .unwrap_or(false);
        self.piano_roll.strip_pointer = pointer;
        if cancelled {
            cx.notify();
        }
        cancelled
    }
}
