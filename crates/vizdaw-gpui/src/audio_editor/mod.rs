//! The Audio Editor (Swift `AudioEditorPane`, `AudioEditorBar`,
//! `S/AudioEditorPane.swift`): the bottom pane's editor of one audio
//! region, in the Arrange and the Mix view alike (plan 7c Ruling 10). The
//! pane is a `group` "Audio Editor Pane". With exactly one audio region
//! selected it holds the bar (Gain, Fade In or Crossfade with its shape,
//! Fade Out with its shape, Start, Length, Peak and Normalize, the zoom
//! and the waveform height), a divider and the canvas; otherwise the
//! empty state. There is no pan control (plan 7c Ruling 11).
//!
//! The view holds layout only. What the editor shows and every change is
//! the document's (`vizdaw_app::audio_editor`): the boxes commit through
//! `audio_editor_type`, the shape pickers through `audio_set_shape`, the
//! buttons through `audio_normalize`, `audio_zoom_in`/`out`, `audio_fit`
//! and `audio_taller`/`shorter`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement, IntoElement, ParentElement, Pixels, StatefulInteractiveElement, Styled,
    Window, canvas, div, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{Point, Rect};
use vizdaw_app::audio_editor::handles::FADE_SHAPES;
use vizdaw_app::audio_editor::{AudioBox, AudioPress, EMPTY_MESSAGE, ShapeItem, geometry};
use vizdaw_app::mixer::MixerPlacement;
use vizdaw_ffi::events::FadeShapeRow;

use crate::appearance::ThemedCorners as _;
use crate::arrangement::colors;
use crate::controls::{self, MixerRef, NumberBinding, NumberBox};
use crate::detail_pane;
use crate::list_editor::{Entry, bar_menu};
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;
use crate::transport_bar::{self, colors as bar_colors};

/// The pane in the tree (`S/AudioEditorPane.swift:28-30`).
pub const PANE_GROUP: &str = "Audio Editor Pane";
/// The empty state's title (`S/AudioEditorPane.swift:19-21`), and the
/// canvas's name in the tree.
pub const TITLE: &str = "Audio Editor";
/// The shape pickers (`S/AudioEditorPane.swift:113-125`).
pub const FADE_IN_SHAPE: &str = "Fade In Shape";
pub const CROSSFADE_SHAPE: &str = "Crossfade Shape";
pub const FADE_OUT_SHAPE: &str = "Fade Out Shape";
/// `S/AudioEditorPane.swift:131-132`.
pub const NORMALIZE: &str = "Normalize";
pub const NORMALIZE_HELP: &str = "Normalize the region's gain to the peak";
/// `S/AudioEditorPane.swift:139-148`.
pub const ZOOM_OUT: &str = "Zoom Out";
pub const ZOOM_IN: &str = "Zoom In";
pub const FIT_REGION: &str = "Fit Region";
pub const FIT_REGION_HELP: &str = "Fit the region to the pane";
pub const SHORTER_WAVEFORM: &str = "Shorter Waveform";
pub const TALLER_WAVEFORM: &str = "Taller Waveform";

/// The visible titles beside the boxes (`S/AudioEditorPane.swift:107-121,
/// 130`): drawn, not tree items (`.accessibilityHidden`, `:60`).
fn title_of(b: AudioBox) -> &'static str {
    match b {
        AudioBox::Gain => "Gain",
        AudioBox::FadeIn => "Fade In",
        AudioBox::Crossfade => "Crossfade",
        AudioBox::FadeOut => "Fade Out",
        AudioBox::Start => "Start",
        AudioBox::Length => "Length",
        AudioBox::Peak => "Peak",
    }
}

/// A shape picker's element index.
fn shape_index(b: AudioBox) -> usize {
    match b {
        AudioBox::FadeIn => 0,
        AudioBox::Crossfade => 1,
        _ => 2,
    }
}

/// The canvas's right-click shape menu (Task 7): the region it was opened
/// on, where, and its items.
#[derive(Debug, Clone)]
pub struct FadeMenu {
    pub event: u64,
    pub at: Point,
    pub items: Vec<ShapeItem>,
}

/// The pane's view state, owned by the document window (plan 10f Ruling
/// 1). None of it is saved: the zoom, height and Peak are the document's.
pub struct AudioEditorView {
    focus: FocusHandle,
    /// The canvas's bounds at the last draw (zero before the first).
    layout: Rc<Cell<Bounds<Pixels>>>,
    /// The canvas's press (Task 7).
    press: Option<AudioPress>,
    /// A drag's readout and where it shows (Task 7).
    readout: Option<(String, Point)>,
    /// The canvas's shape menu (Task 7).
    menu: Option<FadeMenu>,
    /// The pane showed at the last draw.
    mounted: bool,
    /// The pane left the window since the last draw: the window drops
    /// its press and its menus before the view starts afresh.
    detach_pending: bool,
    /// The bar's typed boxes, made once and kept.
    boxes: HashMap<AudioBox, Entity<NumberBox>>,
    /// The bar's shape picker whose menu is open.
    shapes_open: Option<AudioBox>,
    /// The region shown at the last draw: another one closes the menus.
    region: Option<u64>,
}

impl AudioEditorView {
    pub fn new(cx: &mut Context<DocumentWindow>) -> Self {
        AudioEditorView {
            focus: cx.focus_handle(),
            layout: Rc::default(),
            press: None,
            readout: None,
            menu: None,
            mounted: false,
            detach_pending: false,
            boxes: HashMap::new(),
            shapes_open: None,
            region: None,
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The canvas's bounds at the last draw.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.layout.get()
    }

    /// The canvas's press.
    pub fn press(&self) -> Option<&AudioPress> {
        self.press.as_ref()
    }

    /// The drag's readout.
    pub fn readout(&self) -> Option<&(String, Point)> {
        self.readout.as_ref()
    }

    /// The canvas's shape menu.
    pub fn fade_menu(&self) -> Option<&FadeMenu> {
        self.menu.as_ref()
    }

    /// The bar's open shape picker.
    pub fn shapes_open(&self) -> Option<AudioBox> {
        self.shapes_open
    }

    /// Closes the bar's and the canvas's menus; false when none was open.
    pub(crate) fn close_menu(&mut self) -> bool {
        self.shapes_open.take().is_some() | self.menu.take().is_some()
    }

    /// The wave rect's width at the last draw (0 before the first).
    fn wave_width(&self) -> f32 {
        let b = self.layout.get();
        let w = geometry::wave_rect(Rect {
            x: 0.,
            y: 0.,
            width: f32::from(b.size.width),
            height: f32::from(b.size.height),
        })
        .width;
        if w.is_finite() { w } else { 0. }
    }

    /// Before drawing: whether the pane shows (the current main view's
    /// bottom pane is shown on the Audio Editor). Another region than the
    /// last one closes the menus, so a pick never lands on it. Leaving
    /// sets a detach the window acts on.
    pub(crate) fn prepare(&mut self, d: &DocumentModel) -> bool {
        if !d.audio_editor_showing() {
            if self.mounted {
                self.mounted = false;
                self.detach_pending = true;
            }
            return false;
        }
        self.mounted = true;
        let region = d.edited_region().map(|r| r.row.id);
        if region != self.region {
            self.region = region;
            self.shapes_open = None;
            self.menu = None;
        }
        true
    }

    /// The boxes, made the first time.
    pub(crate) fn make_boxes(&mut self, window: &mut Window, cx: &mut Context<DocumentWindow>) {
        if self.boxes.len() == AudioBox::ALL.len() {
            return;
        }
        for b in AudioBox::ALL {
            self.boxes
                .entry(b)
                .or_insert_with(|| cx.new(|cx| NumberBox::new(window, cx)));
        }
    }

    /// The pane left: shown again, it starts afresh.
    fn unmount(&mut self) -> Option<AudioPress> {
        self.layout.set(Bounds::default());
        self.readout = None;
        self.menu = None;
        self.shapes_open = None;
        self.mounted = false;
        self.region = None;
        self.press.take()
    }
}

/// What the pane draws of the document this frame.
pub struct AudioEditorState {
    /// The shown region, its crossfade and its fade shapes.
    region: Option<RegionDraw>,
    /// The boxes as they show now.
    boxes: HashMap<AudioBox, NumberBinding>,
    /// The width the document last synced, and the region it fitted.
    synced_width: f32,
    shown_region: Option<u64>,
}

struct RegionDraw {
    event: u64,
    crossfade: bool,
    fade_in: FadeShapeRow,
    fade_out: FadeShapeRow,
}

impl AudioEditorState {
    /// The pane on `d` (reads only); its boxes commit through `mixer`.
    pub fn of(d: &DocumentModel, mixer: &MixerRef) -> Self {
        let region = d.edited_region().map(|r| RegionDraw {
            event: r.row.id,
            crossfade: r.row.crossfade,
            fade_in: r.row.fade_in.shape,
            fade_out: r.row.fade_out.shape,
        });
        let boxes = match &region {
            Some(_) => AudioBox::ALL
                .iter()
                .map(|&b| (b, NumberBinding::audio(mixer, d, b)))
                .collect(),
            None => HashMap::new(),
        };
        AudioEditorState {
            region,
            boxes,
            synced_width: d.audio_width(),
            shown_region: d.audio_shown_region(),
        }
    }

    /// The region shown.
    pub fn event(&self) -> Option<u64> {
        self.region.as_ref().map(|r| r.event)
    }
}

/// The pane: the bar, a divider and the canvas, or the empty state.
/// `scope` is its own container.
pub(crate) fn render(
    view: &AudioEditorView,
    state: &AudioEditorState,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let pane = div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .size_full()
        .bg(rgb(colors::canvas()));
    let pane = match &state.region {
        None => pane.child(empty_state(&mut scope.container())),
        Some(r) => pane
            .child(bar(view, r, state, &mut scope.container(), window, cx))
            .child(detail_pane::divider())
            .child(canvas_area(view, &mut scope.container(), cx)),
    };
    pane.child(scope.this("group", PANE_GROUP, true))
        .into_any_element()
}

/// No single audio region (Swift's `ContentUnavailableView`).
fn empty_state(scope: &mut RegistryScope) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .gap_1()
        .child(
            div()
                .relative()
                .text_color(rgb(bar_colors::text()))
                .child(TITLE)
                .child(scope.control("text", TITLE, true)),
        )
        .child(
            div()
                .relative()
                .text_xs()
                .text_color(rgb(bar_colors::dim()))
                .child(EMPTY_MESSAGE)
                .child(scope.control("text", EMPTY_MESSAGE, true)),
        )
        .into_any_element()
}

/// The canvas's place (Task 7 draws in it): a `group` "Audio Editor"
/// whose bounds are measured each draw; a new size draws again.
fn canvas_area(
    view: &AudioEditorView,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let layout = view.layout.clone();
    let weak = cx.entity().downgrade();
    div()
        .id("audio-editor-canvas")
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(
            canvas(
                move |bounds, _, cx| {
                    if layout.get().size != bounds.size {
                        let weak = weak.clone();
                        cx.defer(move |cx| {
                            weak.update(cx, |_, cx| cx.notify()).ok();
                        });
                    }
                    layout.set(bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(scope.this("group", TITLE, true))
        .into_any_element()
}

fn close_audio_menu(this: &mut DocumentWindow) {
    this.audio_editor.close_menu();
}

/// A box and its visible title.
fn field(
    view: &AudioEditorView,
    b: AudioBox,
    state: &AudioEditorState,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> gpui::Div {
    let mut row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .child(
            div()
                .flex_none()
                .text_xs()
                .whitespace_nowrap()
                .text_color(rgb(bar_colors::dim()))
                .child(title_of(b)),
        );
    if let (Some(nb), Some(binding)) = (view.boxes.get(&b), state.boxes.get(&b)) {
        row = row.child(controls::number_box(nb, binding.clone(), scope, cx));
    }
    row
}

/// A shape picker (`S/AudioEditorPane.swift:83-100`): a `button` showing
/// the shape, its menu the four shapes; a pick keeps the length. The
/// pick is for `event`, the region shown when the menu was drawn: any
/// other sends nothing.
#[allow(clippy::too_many_arguments)]
fn shape_picker(
    view: &AudioEditorView,
    b: AudioBox,
    label: &'static str,
    current: FadeShapeRow,
    event: u64,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let face = FADE_SHAPES
        .iter()
        .find(|(s, _)| *s == current)
        .map_or("", |(_, t)| *t);
    let mut p = div()
        .id(("audio-editor-shape", shape_index(b)))
        .relative()
        .h(px(24.))
        .flex()
        .flex_none()
        .items_center()
        .px(px(6.))
        .gap(px(4.))
        .round_md()
        .cursor_pointer()
        .text_xs()
        .whitespace_nowrap()
        .bg(rgb(bar_colors::button()))
        .text_color(rgb(bar_colors::text()))
        .child(face)
        .child(div().flex_none().child("\u{25be}"))
        .child(scope.control_with("button", label, true, Some(face), false))
        .on_click(cx.listener(move |this, _, _, cx| {
            let v = &mut this.audio_editor;
            v.menu = None;
            v.shapes_open = if v.shapes_open == Some(b) {
                None
            } else {
                Some(b)
            };
            cx.notify();
        }));
    p = crate::sheet_host::with_help(p, label);
    if view.shapes_open == Some(b) {
        let entries = FADE_SHAPES
            .iter()
            .map(|&(shape, title)| {
                Entry::item(title, None, shape == current, move |this, cx| {
                    this.audio_pick_shape(event, b, shape, cx);
                })
            })
            .collect();
        p = p.children(bar_menu(
            "audio-editor-shape-menu",
            entries,
            close_audio_menu,
            &mut scope.container(),
            window,
            cx,
        ));
    }
    p.into_any_element()
}

/// A labelled button with its help, in the bar.
fn text_button(
    id: &'static str,
    label: &str,
    help: &'static str,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    crate::sheet_host::with_help(
        transport_bar::face(id, label, true, bar_colors::button())
            .px_2()
            .child(scope.control_with("button", label, true, Some(help), false)),
        help,
    )
}

/// A glyph button whose label is its help.
fn icon_button(
    id: &'static str,
    glyph: &str,
    label: &'static str,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    crate::sheet_host::with_help(
        transport_bar::cluster_button(id, glyph, label, true, bar_colors::button(), scope),
        label,
    )
}

/// The bar (Swift `AudioEditorBar`, `S/AudioEditorPane.swift:102-155`):
/// the typed values, then Peak and Normalize, then the zoom and the
/// waveform height, wrapping onto more rows when the pane is narrow
/// (Ruling 9).
fn bar(
    view: &AudioEditorView,
    r: &RegionDraw,
    state: &AudioEditorState,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let event = r.event;
    let group = || {
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(4.))
    };
    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .px(px(8.))
        .py(px(4.))
        .bg(rgb(bar_colors::bar()));

    // The typed values (`:107-127`).
    row = row.child(field(view, AudioBox::Gain, state, scope, cx));
    let (fade_box, fade_label) = if r.crossfade {
        (AudioBox::Crossfade, CROSSFADE_SHAPE)
    } else {
        (AudioBox::FadeIn, FADE_IN_SHAPE)
    };
    let fade = field(view, fade_box, state, scope, cx);
    let shape = shape_picker(
        view, fade_box, fade_label, r.fade_in, event, scope, window, cx,
    );
    row = row.child(group().child(fade).child(shape));
    let fade = field(view, AudioBox::FadeOut, state, scope, cx);
    let shape = shape_picker(
        view,
        AudioBox::FadeOut,
        FADE_OUT_SHAPE,
        r.fade_out,
        event,
        scope,
        window,
        cx,
    );
    row = row.child(group().child(fade).child(shape));
    row = row.child(field(view, AudioBox::Start, state, scope, cx));
    row = row.child(field(view, AudioBox::Length, state, scope, cx));

    // Peak and Normalize (`:129-134`): a refusal is the status line's.
    let peak = field(view, AudioBox::Peak, state, scope, cx);
    let normalize = text_button("audio-editor-normalize", NORMALIZE, NORMALIZE_HELP, scope)
        .on_click(cx.listener(|this, _, _, cx| {
            this.audio_editor.close_menu();
            this.with_model(cx, |d| {
                let _ = d.audio_normalize();
            });
        }));
    row = row.child(group().child(peak).child(normalize));

    // The zoom and the waveform height (`:137-151`).
    type Act = fn(&mut DocumentModel);
    let mut zoom = group();
    let buttons: [(&'static str, &str, &'static str, Act); 2] = [
        (
            "audio-editor-zoom-out",
            "\u{2212}",
            ZOOM_OUT,
            DocumentModel::audio_zoom_out,
        ),
        (
            "audio-editor-zoom-in",
            "+",
            ZOOM_IN,
            DocumentModel::audio_zoom_in,
        ),
    ];
    for (id, glyph, label, act) in buttons {
        zoom = zoom.child(icon_button(id, glyph, label, scope).on_click(cx.listener(
            move |this, _, _, cx| {
                this.audio_editor.close_menu();
                this.with_model(cx, act);
            },
        )));
    }
    zoom = zoom.child(
        text_button("audio-editor-fit", FIT_REGION, FIT_REGION_HELP, scope).on_click(cx.listener(
            |this, _, _, cx| {
                this.audio_editor.close_menu();
                this.with_model(cx, DocumentModel::audio_fit);
            },
        )),
    );
    let mut height = group();
    let buttons: [(&'static str, &str, &'static str, Act); 2] = [
        (
            "audio-editor-shorter",
            "\u{25bf}",
            SHORTER_WAVEFORM,
            DocumentModel::audio_shorter,
        ),
        (
            "audio-editor-taller",
            "\u{25b5}",
            TALLER_WAVEFORM,
            DocumentModel::audio_taller,
        ),
    ];
    for (id, glyph, label, act) in buttons {
        height = height.child(icon_button(id, glyph, label, scope).on_click(cx.listener(
            move |this, _, _, cx| {
                this.audio_editor.close_menu();
                this.with_model(cx, act);
            },
        )));
    }
    row.child(zoom).child(height).into_any_element()
}

impl DocumentWindow {
    /// The pane's Audio Editor.
    pub fn audio_editor(&self) -> &AudioEditorView {
        &self.audio_editor
    }

    /// The reference the bar's boxes commit through: this window's
    /// document.
    pub(crate) fn audio_mixer_ref(&self) -> MixerRef {
        MixerRef::new(self.app().clone(), self.doc(), MixerPlacement::Pane)
    }

    /// A bar shape picker's pick, drawn for region `event`: it closes the
    /// menus, and sets box `which`'s shape only while `event` is still
    /// the region the editor shows. A pick that arrives after the region
    /// changed sends nothing (Review Focus 2).
    pub fn audio_pick_shape(
        &mut self,
        event: u64,
        which: AudioBox,
        shape: FadeShapeRow,
        cx: &mut Context<Self>,
    ) {
        self.audio_editor.close_menu();
        self.with_model(cx, |d| {
            if d.edited_region().map(|r| r.row.id) == Some(event) {
                d.audio_set_shape(which, shape);
            }
        });
    }

    /// After a draw with the pane showing a region: the document learns
    /// the wave rect's width (fitting a newly shown region), deferred,
    /// and only when it would change something. A write redraws; a
    /// steady pane neither writes nor redraws.
    pub(crate) fn audio_sync(&mut self, state: &AudioEditorState, cx: &mut Context<Self>) {
        let Some(event) = state.event() else {
            return;
        };
        let width = self.audio_editor.wave_width();
        let stale =
            width != state.synced_width || (width > 0. && state.shown_region != Some(event));
        if !stale {
            return;
        }
        let (app, doc) = (self.app().clone(), self.doc());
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

    /// After a draw without the pane: one that left drops its press (no
    /// undo step: only its own gesture), its menus and its keyboard, and
    /// starts afresh.
    pub(crate) fn audio_detach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.audio_editor.detach_pending) {
            return;
        }
        if let Some(press) = self.audio_editor.unmount() {
            let (app, doc) = (self.app().clone(), self.doc());
            app.update(cx, |s, cx| {
                s.store.with_document(doc, |d, _| d.audio_cancel(press));
                cx.notify();
            });
        }
        self.audio_unfocus(window, cx);
    }

    /// A pane out of sight that kept the keyboard (the canvas, or a box
    /// typing) gives it back to the window; a box's edit ends without a
    /// commit.
    fn audio_unfocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = |v: &AudioEditorView, window: &Window, cx: &gpui::App| {
            v.focus.is_focused(window) || v.boxes.values().any(|b| b.read(cx).editing())
        };
        if !held(&self.audio_editor, window, cx) {
            return;
        }
        cx.defer_in(window, move |this, window, cx| {
            if held(&this.audio_editor, window, cx) {
                window.focus(&this.focus_handle(cx), cx);
            }
        });
    }
}
