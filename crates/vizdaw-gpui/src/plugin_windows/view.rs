//! What the plug-in and Built-in Synth windows draw (Swift
//! `PluginWindowContent`, `ParameterList`, `BuiltinSynthContent`).
//!
//! - **The header** (37 points with its divider): the "Bypass" toggle
//!   (`checkbox`, selected while bypassed; one undo step, a refusal the
//!   alert "Bypass Failed"), "Learn" (enabled once a parameter was
//!   touched, it learns that parameter; its help, the tree value, names
//!   what it would learn), the Preset menu, then, while a learn waits, the banner's text
//!   and "Cancel", else the placeholder's reason in secondary text.
//! - **Under it** the plug-in's own editor, or its parameters: a row per
//!   parameter a user sees (the name 110 wide, a slider labelled by the
//!   name and valued with its text, ", read-only" when the user cannot
//!   set it, the value 48 wide in a monospaced face). A slider's drag is
//!   touch, values and release (one undo step "Change Plugin Parameter");
//!   its events follow the pointer anywhere in the window. An empty list
//!   says why there is no editor, else "No parameters.".
//! - **The Built-in Synth window:** the "Sound" radio group (Piano, Bass,
//!   Pad, Lead, Drums) and its caption; it follows every document step.
//! - A pop-up menu closes on a pick, a click outside, Escape and the
//!   window losing the keyboard.
//! - ⌘W (Ctrl-W) closes the window as its close button does.

use crate::appearance::ThemedCorners as _;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use core_control::{ControlError, ErrorCode};
use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Entity, FocusHandle, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Render, StatefulInteractiveElement, Styled, Subscription, WeakEntity,
    Window, canvas, div, px, relative, rgb,
};
use vizdaw_app::builtin_synth_window::{CAPTION, SOUND, SOUNDS, sound_title};
use vizdaw_app::looper::LooperPanel;
use vizdaw_app::plugin_panel::{LIST, PANEL, PanelKind, VIEW};
use vizdaw_app::plugin_prefs::SHOW_PRESETS_FOLDER;
use vizdaw_app::plugin_window::{BYPASS, HEADER_HEIGHT, LEARN, PluginWindowModel};
use vizdaw_app::presets::{self, OwnAct, PresetMenu};
use vizdaw_app::{DocId, WindowToken};
use vizdaw_ffi::BuiltinSound;
use vizdaw_ffi::snapshot::ParamRow;

use super::looper::{LooperDrag, LooperState};
use super::panel::{PanelDrag, PanelState, segments};
use super::{
    AppState, EditorHost, Model, PresetAsk, Subject, close, later, preset_menu, user_resized,
};
use crate::cascade_menu::{CascadeEntry, OnOpen, Pick, cascade, cascade_above};
use crate::cut_text::CutText;
use crate::menus::{CloseWindow, PLUGIN_WINDOW_CONTEXT, RunCommand};
use crate::registry::{Does, RegistryScope, SharedRegistry};

/// The name column's width (Swift `ParameterList`).
pub const NAME_WIDTH: f64 = 110.;
/// The value column's width.
pub const VALUE_WIDTH: f64 = 48.;

/// A monospaced face for the values (the platform's own, else a fallback).
const MONO: &str = crate::fonts::MONO;

/// The window's colours, read from the current theme each time they are
/// asked (the Swift window was system-drawn: the nearest `surface.*`,
/// `text.*` and `accent.*` tokens).
pub(super) mod colors {
    use crate::appearance::current;
    use crate::transport_bar::colors as bar;
    use gpui::Hsla;

    /// The window (`surface.window`).
    pub fn background() -> u32 {
        current().surface.window.rgb
    }
    /// The header (`surface.panel`).
    pub fn header() -> u32 {
        current().surface.panel.rgb
    }
    pub fn divider() -> Hsla {
        crate::arrangement::colors::paint(current().surface.separator)
    }
    pub fn text() -> u32 {
        current().text.primary.rgb
    }
    pub fn dim() -> u32 {
        current().text.secondary.rgb
    }
    pub fn button() -> u32 {
        current().surface.raised.rgb
    }
    /// A toggle that is on: the transport's lit face.
    pub fn on() -> u32 {
        bar::on()
    }
    /// A slider's track and its filled part.
    pub fn track() -> Hsla {
        crate::arrangement::colors::paint(current().surface.separator)
    }
    pub fn fill() -> u32 {
        current().accent.accent.rgb
    }
    pub fn thumb() -> u32 {
        current().text.primary.rgb
    }
    /// The ring of the button whose menu is open.
    pub fn open() -> u32 {
        current().accent.accent.rgb
    }
}

/// The plug-in window's colours (the test seam of what render draws).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowColours {
    pub background: u32,
    pub header: u32,
    pub divider: Hsla,
    pub text: u32,
    pub dim: u32,
    pub button: u32,
    pub on: u32,
    pub track: Hsla,
    pub fill: u32,
    pub thumb: u32,
    pub open: u32,
}

/// The colours the plug-in window draws now.
pub fn colours() -> WindowColours {
    WindowColours {
        background: colors::background(),
        header: colors::header(),
        divider: colors::divider(),
        text: colors::text(),
        dim: colors::dim(),
        button: colors::button(),
        on: colors::on(),
        track: colors::track(),
        fill: colors::fill(),
        thumb: colors::thumb(),
        open: colors::open(),
    }
}

/// The pop-up menu open in a plug-in window (plugin-suite Task 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    /// The header's Preset menu ([`super::preset_menu`]).
    Preset,
    /// A choice parameter's pop-up of its value names.
    Choice(u64),
    /// To Track on a loop's card, by the card's index.
    LoopToTrack(usize),
    /// The output on a loop's card, by the card's index.
    LoopOutput(usize),
}

impl Menu {
    /// Whether it is drawn over a plug-in's own editor (the header's
    /// menus); the others belong to bodies shown without one.
    fn covers_editor(self) -> bool {
        match self {
            Menu::Preset => true,
            Menu::Choice(_) | Menu::LoopToTrack(_) | Menu::LoopOutput(_) => false,
        }
    }

    /// Whether the window draws the face it opens under while it shows
    /// `m`: a menu without one is closed ([`PluginWindowView::check_menu`]).
    fn has_face(self, m: &PluginWindowModel) -> bool {
        match self {
            Menu::Preset => m.preset_menu().opens(),
            Menu::Choice(id) => {
                m.editor_size().is_none()
                    && m.looper_panel().is_none()
                    && (m.params().iter()).any(|p| p.id == id && PluginWindowModel::is_choice(p))
            }
            Menu::LoopToTrack(i) => {
                m.editor_size().is_none()
                    && (m.looper_panel().and_then(|p| p.cards.get(i)))
                        .is_some_and(|c| !c.track_menu.is_empty())
            }
            Menu::LoopOutput(i) => {
                m.editor_size().is_none()
                    && (m.looper_panel().and_then(|p| p.cards.get(i)))
                        .is_some_and(|c| !c.output.menu.is_empty())
            }
        }
    }
}

/// A slider's drag under way: its parameter and its track as drawn.
#[derive(Debug, Clone, Copy)]
pub(super) struct ParamDrag {
    id: u64,
    track: Bounds<Pixels>,
}

/// What the pointer holds.
#[derive(Debug, Clone, Copy)]
pub(super) enum Drag {
    /// A slider of the parameter list.
    Slider(ParamDrag),
    /// A knob or a handle of a panel.
    Panel(PanelDrag),
    /// Stop or a level of the looper's panel.
    Looper(LooperDrag),
}

/// A plug-in or Built-in Synth window's view. Its model and editor host
/// live in the registry ([`super::PluginWindows`]); the view draws them.
pub struct PluginWindowView {
    app: Entity<AppState>,
    token: WindowToken,
    subject: Subject,
    registry: SharedRegistry,
    focus: FocusHandle,
    pub(super) drag: Option<Drag>,
    /// The pop-up menu open, if any. Written by [`Self::set_menu`] only.
    menu: Option<Menu>,
    /// The submenu of the Preset menu that is open.
    preset_sub: Option<OwnAct>,
    /// The editor had the keyboard when the open menu's face was pressed:
    /// it gets it back as the menu closes.
    give_back: bool,
    pub(super) panel: PanelState,
    pub(super) looper: LooperState,
    _subscriptions: Vec<Subscription>,
}

impl PluginWindowView {
    pub(super) fn new(
        app: Entity<AppState>,
        _doc: DocId,
        subject: Subject,
        token: WindowToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = vec![
            cx.observe_in(&app, window, move |_, app, window, cx| {
                // Its entry went (its document closed, quit, its slot
                // went): the window goes; its editor is already closed.
                if app.read(cx).plugin_windows.entry(token).is_none() {
                    window.remove_window();
                    return;
                }
                cx.notify();
            }),
            cx.observe_window_bounds(window, move |_, window, cx| {
                let v = window.viewport_size();
                let content = (
                    f64::from(f32::from(v.width)),
                    f64::from(f32::from(v.height)),
                );
                // Later, on its own turn of the main loop: the editor is
                // asked outside this window's update and the platform's
                // resize callback, and its answer is not applied from
                // inside the resize handler.
                later(cx, move |cx| user_resized(token, content, cx));
            }),
            cx.observe_window_activation(window, |v, window, cx| {
                if !window.is_window_active() {
                    crate::press_time::all_up(cx);
                    v.end_hold(cx);
                    v.give_back = false;
                    v.escape_menu(cx);
                }
            }),
            cx.on_release(move |_, cx| {
                // Closed some other way (the platform tearing it down):
                // the editor closes now, if it has not.
                if AppState::global(cx)
                    .read(cx)
                    .plugin_windows
                    .entry(token)
                    .is_some()
                {
                    close(token, "release", cx);
                }
                if core_host::trace::enabled()
                    && let Subject::Plugin(slot) = subject
                {
                    super::platform::forget_window(slot);
                }
            }),
        ];
        window.on_window_should_close(cx, move |_, cx| {
            // The close runs later, outside this window's update and the
            // platform's close callback; the window goes once its editor
            // and container have.
            later(cx, move |cx| close(token, "button", cx));
            false
        });
        let focus = cx.focus_handle();
        if core_host::trace::enabled()
            && let Subject::Plugin(slot) = subject
        {
            // Before the window can become key: its "app key-window" line
            // says it is ours, and the registry keeps it until release.
            super::platform::note_window(window, slot);
            subscriptions.extend(trace_focus_listeners(slot, "root", &focus, window, cx));
            // GPUI's own focus-in event for this first focus comes before
            // the listeners above are active, so the call is logged here.
            core_host::plugin_trace!("window", "slot={slot} gpui-focus in=root initial");
        }
        // ⌘W reaches the window's root through its focus.
        window.focus(&focus, cx);
        PluginWindowView {
            app,
            token,
            subject,
            registry: SharedRegistry::default(),
            focus,
            drag: None,
            menu: None,
            preset_sub: None,
            give_back: false,
            panel: PanelState::default(),
            looper: LooperState::default(),
            _subscriptions: subscriptions,
        }
    }

    /// The root's focus handle, where ⌘W is handled: what the window
    /// focuses when its editor goes, and what the plug-in trace's tick
    /// compares GPUI's focus with.
    pub fn root_focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// What this window shows.
    pub fn subject(&self) -> Subject {
        self.subject
    }

    /// The elements this window drew last.
    pub fn registry(&self) -> &SharedRegistry {
        &self.registry
    }

    /// The plug-in slot this window shows.
    pub(crate) fn slot(&self) -> Option<u64> {
        match self.subject {
            Subject::Plugin(slot) => Some(slot),
            Subject::BuiltinSynth(_) => None,
        }
    }

    /// The looper's panel as it was read last.
    pub(super) fn looper_panel(&self, cx: &App) -> Option<Arc<LooperPanel>> {
        let e = self.app.read(cx).plugin_windows.entry(self.token)?;
        match &e.model {
            Model::Plugin(m) => m.looper_panel().cloned(),
            Model::Synth(_) => None,
        }
    }

    /// Runs `f` with this window's plug-in model and its document; every
    /// view of the app redraws.
    pub(super) fn with_plugin(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut PluginWindowModel, &mut vizdaw_app::DocumentModel),
    ) {
        let token = self.token;
        self.app.update(cx, |s, cx| {
            s.plugin_windows.with_plugin(token, &mut s.store, f);
            cx.notify();
        });
    }

    /// A slider's mouse-down: its editing span begins and it takes the
    /// value under the pointer.
    fn param_down(&mut self, id: u64, track: Bounds<Pixels>, x: Pixels, cx: &mut Context<Self>) {
        self.param_up(cx);
        self.drag = Some(Drag::Slider(ParamDrag { id, track }));
        self.with_plugin(cx, |m, d| {
            m.begin_param(id);
            if let Some(v) = value_at(m, id, track, x) {
                m.set_param(d, id, v, Instant::now());
            }
        });
    }

    /// The pointer moved: a drag under way follows it; one whose button
    /// went up unseen ends.
    fn param_moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.param_up(cx);
            return;
        }
        let drag = match drag {
            Drag::Slider(drag) => drag,
            Drag::Panel(drag) => return self.panel_moved(drag, e, cx),
            Drag::Looper(drag) => return self.looper_moved(drag, e, cx),
        };
        let x = e.position.x;
        self.with_plugin(cx, |m, d| {
            if let Some(v) = value_at(m, drag.id, drag.track, x) {
                m.set_param(d, drag.id, v, Instant::now());
            }
        });
    }

    /// Opens pop-up `menu`, or closes it when it is the one open.
    pub(super) fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.set_menu((self.menu != Some(menu)).then_some(menu), cx);
    }

    /// A menu's face is pressed, before the window takes the focus for the
    /// press.
    fn face_pressed(&mut self, window: &Window, cx: &App) {
        if self.menu.is_some() {
            return;
        }
        self.give_back = self.place(cx).is_some_and(|(doc, slot)| {
            let windows = &self.app.read(cx).plugin_windows;
            windows.editor_focused(doc, slot, window, cx) == Some(true)
        });
    }

    /// Closes the pop-up menu.
    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.set_menu(None, cx);
    }

    /// Closes the pop-up menu; false when none is open.
    pub(crate) fn escape_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.menu.is_some();
        if open {
            self.close_menu(cx);
        }
        open
    }

    /// The pop-up menu open, if any.
    pub(super) fn menu(&self) -> Option<Menu> {
        self.menu
    }

    /// The tick's look at the open menu: one whose face the window no
    /// longer draws closes, and the editor is hidden only while a menu
    /// is over it, whatever the registry was told before.
    pub(super) fn check_menu(&mut self, cx: &mut Context<Self>) {
        let drawn = self.menu.filter(|menu| {
            let e = self.app.read(cx).plugin_windows.entry(self.token);
            e.is_some_and(|e| match &e.model {
                Model::Plugin(m) => menu.has_face(m),
                Model::Synth(_) => false,
            })
        });
        if drawn != self.menu {
            self.set_menu(drawn, cx);
        } else {
            self.tell_menu(cx);
        }
    }

    /// Shows pop-up `menu`, or none.
    fn set_menu(&mut self, menu: Option<Menu>, cx: &mut Context<Self>) {
        let opened = menu == Some(Menu::Preset) && self.menu != menu;
        self.menu = menu;
        self.preset_sub = None;
        self.tell_menu(cx);
        cx.notify();
        if opened && let Some((doc, slot)) = self.place(cx) {
            preset_menu::list(doc, slot, cx, |_| {});
        }
        if menu.is_none() && std::mem::take(&mut self.give_back) {
            let (token, root) = (self.token, self.focus.clone());
            // Later, so that what closed the menu may take the focus.
            later(cx, move |cx| super::give_back(token, &root, cx));
        }
    }

    /// Opens submenu `sub` of the Preset menu, or none.
    pub(super) fn open_presets(&mut self, sub: Option<OwnAct>, cx: &mut Context<Self>) {
        if self.preset_sub != sub {
            self.preset_sub = sub;
            cx.notify();
        }
    }

    /// Preset command `id` from a key: Load opens the Preset menu, Rename
    /// and Delete their submenu too, and Save its dialog. Nothing of it
    /// loads, saves or deletes anything yet.
    pub(super) fn preset_key(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), ControlError> {
        let no = |why: &str| ControlError::new(ErrorCode::Unavailable, why);
        let Some((doc, slot)) = self.place(cx) else {
            return Err(no(match self.subject {
                Subject::BuiltinSynth(_) => presets::NO_SYNTH_PRESETS,
                Subject::Plugin(_) => presets::NO_PLUGIN_WINDOW,
            }));
        };
        let face = {
            let windows = &self.app.read(cx).plugin_windows;
            let model = windows.plugin_model(doc, slot);
            model.and_then(|m| m.preset_menu().face.clone())
        };
        match face {
            None => return Err(no(presets::NO_PRESETS)),
            Some(f) => f.off.map_or(Ok(()), |why| Err(no(&why)))?,
        }
        if id == presets::SAVE {
            if crate::control::channel_on(cx) {
                return Err(crate::sheets::preset_name::needs(id));
            }
            self.close_menu(cx);
            preset_menu::ask(doc, slot, PresetAsk::Save, cx);
            return Ok(());
        }
        if self.menu != Some(Menu::Preset) {
            // As a press on the button: the menu's keys are ours.
            self.face_pressed(window, cx);
            window.focus(&self.focus, cx);
            self.set_menu(Some(Menu::Preset), cx);
        }
        let all = [OwnAct::Rename, OwnAct::Delete];
        self.open_presets(all.into_iter().find(|a| a.command() == id), cx);
        Ok(())
    }

    /// The document and the slot of a plug-in window.
    pub(super) fn place(&self, cx: &App) -> Option<(DocId, u64)> {
        let e = self.app.read(cx).plugin_windows.entry(self.token)?;
        Some((e.doc, self.slot()?))
    }

    /// Tells the registry whether a menu is open over the editor.
    fn tell_menu(&self, cx: &mut App) {
        let (token, over) = (self.token, self.menu.is_some_and(Menu::covers_editor));
        self.app
            .update(cx, |s, _| s.plugin_windows.menu_open(token, over));
    }

    /// A choice pop-up's pick: one click on the parameter, one undo step.
    pub(super) fn pick_choice(&mut self, id: u64, index: usize, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.with_plugin(cx, |m, d| m.pick_choice(d, id, index, Instant::now()));
    }

    /// The control is let go: the drag is one undo step.
    pub(super) fn param_up(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let drag = match drag {
            Drag::Slider(drag) => drag,
            Drag::Panel(drag) => return self.panel_up(drag, cx),
            Drag::Looper(drag) => return self.looper_up(drag, cx),
        };
        self.with_plugin(cx, |m, d| m.commit_param(d, drag.id, Instant::now()));
    }
}

/// The plain value of parameter `id` at `x` on `track`: its share of the
/// track mapped onto the range by its taper (the range's least for an
/// empty one).
fn value_at(m: &PluginWindowModel, id: u64, track: Bounds<Pixels>, x: Pixels) -> Option<f64> {
    let p = m.params().iter().find(|p| p.id == id)?;
    let width = f64::from(f32::from(track.size.width));
    let at = f64::from(f32::from(x - track.origin.x));
    let share = if width > 0. {
        (at / width).clamp(0., 1.)
    } else {
        0.
    };
    // By the parameter's taper (spec §10): a log slider is geometric.
    Some(PluginWindowModel::plain_at(share, p))
}

/// What the header shows.
struct Header {
    /// The slot's bypass, when it has a row.
    bypass: Option<bool>,
    learn_help: String,
    /// A parameter was touched: Learn learns it.
    can_learn: bool,
    reason: Option<String>,
    /// The document's waiting learn: its banner text.
    banner: Option<(DocId, String)>,
    presets: Arc<PresetMenu>,
    /// The Preset menu is open, and this submenu of it.
    preset_open: bool,
    preset_sub: Option<OwnAct>,
    /// A preset is still loading into the slot, and takes a while.
    preset_loading: Option<bool>,
    /// The plug-in has a panel: whether it shows (else its list).
    panel: Option<bool>,
}

/// How a parameter row is drawn.
enum Shape {
    /// A slider.
    Slider,
    /// A pop-up menu of its value names, the current one checked.
    Choice {
        names: Vec<String>,
        current: Option<usize>,
        open: bool,
    },
    /// A level bar from the range's least to its most: what the plug-in
    /// reports (Gain Reduction).
    Level,
}

/// One parameter row.
struct Line {
    id: u64,
    name: String,
    value: String,
    accessibility: String,
    editable: bool,
    share: f64,
    shape: Shape,
}

impl Line {
    fn of(p: &ParamRow, menu: Option<Menu>) -> Line {
        let shape = if p.read_only {
            Shape::Level
        } else if PluginWindowModel::is_choice(p) {
            Shape::Choice {
                names: p.choices.clone(),
                current: PluginWindowModel::choice_index(p),
                open: menu == Some(Menu::Choice(p.id)),
            }
        } else {
            Shape::Slider
        };
        Line {
            id: p.id,
            name: p.name.clone(),
            value: PluginWindowModel::value_text(p),
            accessibility: PluginWindowModel::accessibility_value(p),
            editable: PluginWindowModel::is_editable(p),
            share: PluginWindowModel::normalised(p.value, p),
            shape,
        }
    }
}

/// What a plug-in window's body shows.
enum Body {
    Editor {
        size: (f64, f64),
        view: Option<gpui::AnyElement>,
    },
    Params(Vec<Line>),
    Panel(PanelKind, Vec<ParamRow>),
    /// The looper's panel, and what changed on it last.
    Looper(Arc<LooperPanel>, String),
    Empty(String),
}

/// The plug-in trace's GPUI focus listeners on `handle` (named `which`:
/// `root` or `editor`): one line when focus comes in, one when it goes
/// out. Made only while the trace is on.
fn trace_focus_listeners(
    slot: u64,
    which: &'static str,
    handle: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Vec<Subscription> {
    vec![
        window.on_focus_in(handle, cx, move |_, _| {
            core_host::plugin_trace!("window", "slot={slot} gpui-focus in={which}");
        }),
        window.on_focus_out(handle, cx, move |_, _, _| {
            core_host::plugin_trace!("window", "slot={slot} gpui-focus out={which}");
        }),
    ]
}

/// The same for the editor's `NativeView` handle.
pub(super) fn trace_editor_focus(
    slot: u64,
    handle: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Vec<Subscription> {
    trace_focus_listeners(slot, "editor", handle, window, cx)
}

impl Render for PluginWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.looper_panel(cx).is_none() {
            // Stop went away under the pointer.
            self.end_hold(cx);
        }
        let mut scope = RegistryScope::root(&self.registry);
        let token = self.token;
        let weak = cx.entity().downgrade();
        let root = crate::co_producer::probe::watch_input(div())
            .id("plugin-window")
            .track_focus(&self.focus)
            .key_context(PLUGIN_WINDOW_CONTEXT)
            .on_action(move |_: &CloseWindow, _, cx| later(cx, move |cx| close(token, "cmd-w", cx)))
            // The looper's keys and the preset commands': the only ones
            // bound here.
            .on_action(cx.listener(|this, a: &RunCommand, window, cx| {
                let entry = this.app.read(cx).plugin_windows.entry(this.token);
                match entry.map(|e| e.doc) {
                    Some(doc) if vizdaw_app::looper::is_command(&a.id) => {
                        crate::looper_keys::down(&a.id, doc, cx);
                    }
                    Some(doc) if a.id.as_ref() == SHOW_PRESETS_FOLDER => {
                        crate::control::show_presets_folder(this.slot(), doc, cx);
                    }
                    Some(doc) if presets::IDS.contains(&a.id.as_ref()) => {
                        if let Err(e) = this.preset_key(&a.id, window, cx) {
                            this.app.update(cx, |s, cx| {
                                s.store
                                    .with_document(doc, |d, _| d.set_status(Some(e.message)));
                                cx.notify();
                            });
                        }
                    }
                    _ => cx.propagate(),
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let esc = e.keystroke.key == "escape" && !e.keystroke.modifiers.modified();
                if esc && this.escape_menu(cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_up(|e, _, cx| crate::press_time::up(e, cx))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(colors::background()))
            .text_color(rgb(colors::text()))
            .text_size(px(12.));
        let s = self.app.read(cx);
        let Some(e) = s.plugin_windows.entry(token) else {
            return root.into_any_element();
        };
        let doc = e.doc;
        let banner = crate::learn_banner::banner_text(doc, cx).map(|t| (doc, t));
        let (header, body) = match &e.model {
            Model::Synth(m) => {
                let sound = m.sound();
                return root
                    .child(synth_body(&self.app, token, sound, &mut scope))
                    .into_any_element();
            }
            Model::Plugin(m) => {
                let header = Header {
                    bypass: m.row().map(|r| r.bypass),
                    learn_help: m.learn_help(),
                    can_learn: m.can_learn(),
                    reason: m.placeholder_reason().map(str::to_owned),
                    banner,
                    presets: m.preset_menu().clone(),
                    preset_open: self.menu == Some(Menu::Preset),
                    preset_sub: self.preset_sub,
                    preset_loading: (s.plugin_windows.preset_load(doc, m.slot())).map(|l| l.slow),
                    panel: m.has_panel().map(|_| m.panel().is_some()),
                };
                let body = match m.editor_size() {
                    Some(ed) => Body::Editor {
                        size: (f64::from(ed.width), f64::from(ed.height)),
                        view: e
                            .host
                            .as_ref()
                            .and_then(EditorHost::native_view)
                            .map(|v| v.clone().into_any_element()),
                    },
                    None if let Some(panel) = m.looper_panel() => {
                        Body::Looper(panel.clone(), m.looper_news().to_owned())
                    }
                    None if let Some(kind) = m.panel() => Body::Panel(kind, m.params().to_vec()),
                    None => {
                        let menu = self.menu;
                        let lines: Vec<Line> = m
                            .visible_params()
                            .into_iter()
                            .map(|p| Line::of(p, menu))
                            .collect();
                        if lines.is_empty() {
                            Body::Empty(m.empty_text().to_owned())
                        } else {
                            Body::Params(lines)
                        }
                    }
                };
                (header, body)
            }
        };
        let header = header_view(&self.app, &weak, token, header, &mut scope);
        let body = match body {
            Body::Editor { size, view } => {
                let area = div().flex_none().w(px(size.0 as f32)).h(px(size.1 as f32));
                match view {
                    Some(v) => area.child(v),
                    None => area,
                }
                .into_any_element()
            }
            Body::Panel(kind, params) => self.panel_view(kind, params, &mut scope, window, cx),
            Body::Looper(panel, news) => {
                self.looper_view((*panel).clone(), &news, &mut scope, window, cx)
            }
            Body::Params(lines) => params_view(&weak, lines, &mut scope),
            Body::Empty(text) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .text_color(rgb(colors::dim()))
                        .child(text.clone())
                        .child(scope.control("text", &text, true)),
                )
                .into_any_element(),
        };
        root.child(header)
            .child(body)
            .child(drag_listeners(weak))
            .into_any_element()
    }
}

/// The header: Bypass, Learn, the Preset menu, the placeholder's reason.
fn header_view(
    app: &Entity<AppState>,
    view: &WeakEntity<PluginWindowView>,
    token: WindowToken,
    h: Header,
    scope: &mut RegistryScope,
) -> AnyElement {
    let on = h.bypass.unwrap_or(false);
    let enabled = h.bypass.is_some();
    let toggling = app.clone();
    let mut bypass = div()
        .id("plugin-bypass")
        .relative()
        .flex_none()
        .h(px(22.))
        .px(px(10.))
        .flex()
        .items_center()
        .round_px(4.)
        .bg(rgb(if on { colors::on() } else { colors::button() }))
        .child(BYPASS)
        .child(scope.control_selected("checkbox", BYPASS, enabled, None, on));
    if enabled {
        bypass = bypass.cursor_pointer().on_click(move |_, _, cx| {
            toggling.update(cx, |s, cx| {
                s.plugin_windows
                    .with_plugin(token, &mut s.store, |m, d| m.toggle_bypass(d));
                cx.notify();
            });
        });
    }
    let can_learn = h.can_learn;
    let mut learn = div()
        .id("plugin-learn")
        .relative()
        .flex_none()
        .h(px(22.))
        .px(px(10.))
        .flex()
        .items_center()
        .round_px(4.)
        .bg(rgb(colors::button()))
        .opacity(if can_learn { 1. } else { 0.45 })
        .child(LEARN)
        .child(scope.control_with("button", LEARN, can_learn, Some(&h.learn_help), false));
    if can_learn {
        let learning = app.clone();
        learn = learn.cursor_pointer().on_click(move |_, _, cx| {
            learning.update(cx, |s, cx| {
                s.plugin_windows
                    .with_plugin(token, &mut s.store, |m, d| m.learn_last_touched(d));
                cx.notify();
            });
        });
    }
    let learn = crate::sheet_host::with_help(learn, h.learn_help.clone());
    let preset = preset_menu::popup(
        view,
        &h.presets,
        h.preset_open,
        h.preset_sub,
        h.preset_loading,
        scope,
    );
    // A waiting learn's banner takes the reason's place
    // (`S/PluginWindows.swift:271-275`).
    let text = |t: String, colour: u32, scope: &mut RegistryScope| {
        div()
            .relative()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(rgb(colour))
            .child(t.clone())
            .child(scope.control("text", &t, true))
            .into_any_element()
    };
    let trailing: Vec<AnyElement> = match (h.banner, h.reason) {
        (Some((doc, b)), _) => vec![
            text(b, colors::text(), scope),
            crate::learn_banner::cancel_button(doc, scope),
        ],
        (None, Some(r)) => vec![text(r, colors::dim(), scope)],
        (None, None) => vec![],
    };
    let app = app.clone();
    let switch = h.panel.map(|on| {
        let picked = usize::from(!on);
        segments(VIEW, &[PANEL, LIST], Some(picked), scope, move |i, cx| {
            app.update(cx, |s, cx| {
                s.set_show_panels(i == 0);
                cx.notify();
            });
        })
    });
    div()
        .flex_none()
        .w_full()
        .h(px(HEADER_HEIGHT as f32))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .bg(rgb(colors::header()))
        .border_b_1()
        .border_color(colors::divider())
        .child(bypass)
        .child(learn)
        .children(preset)
        .children(trailing)
        .child(div().flex_1())
        .children(switch)
        .into_any_element()
}

/// A pop-up's face: its text and a ▾, opening its menu (`menu`) below it,
/// or grey without one; a text that is cut is whole in its help tip.
/// Recorded as a `button` labelled `label` valued with `value`.
pub(super) fn popup_face(
    view: &WeakEntity<PluginWindowView>,
    id: gpui::ElementId,
    label: &str,
    text: &str,
    value: &str,
    menu: Option<Menu>,
    scope: &mut RegistryScope,
) -> gpui::Stateful<gpui::Div> {
    let cut = CutText::default();
    let face = div()
        .id(id)
        .relative()
        .flex_none()
        .h(px(22.))
        .px(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .round_px(4.)
        .bg(rgb(colors::button()))
        .opacity(if menu.is_some() { 1. } else { 0.45 })
        .child(cut.text(text))
        .child(
            div()
                .flex_none()
                .text_color(rgb(colors::dim()))
                .child("\u{25BE}"),
        );
    let Some(menu) = menu else {
        return face.child(scope.control_with("button", label, false, Some(value), false));
    };
    let (opening, pressed) = (view.clone(), view.clone());
    cut.with_help(face, text)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            pressed.update(cx, |v, cx| v.face_pressed(window, cx)).ok();
        })
        .child(scope.control_valued_doing("button", label, true, Some(value), Does::Opens))
        .on_click(move |_, _, cx| {
            opening.update(cx, |v, cx| v.toggle_menu(menu, cx)).ok();
        })
}

/// The pop-up's list, under its face: `entries`, closing on a pick or a
/// click outside.
pub(super) fn popup_menu(
    view: &WeakEntity<PluginWindowView>,
    id: &'static str,
    entries: Vec<CascadeEntry>,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    popup_cascade(view, id, entries, &[], Rc::new(|_, _, _| {}), scope)
}

/// [`popup_menu`] for a face low in the window: the list opens above the
/// top left corner of what holds it, at most `tall`.
pub(super) fn popup_menu_above(
    view: &WeakEntity<PluginWindowView>,
    id: &'static str,
    entries: Vec<CascadeEntry>,
    tall: Pixels,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    let (stay, close) = (Rc::new(|_, _: &mut Window, _: &mut App| {}), closing(view));
    cascade_above(id, entries, &[], Some(tall), stay, close, scope)
}

/// Closes the pop-up menu.
fn closing(view: &WeakEntity<PluginWindowView>) -> Pick {
    let view = view.clone();
    Rc::new(move |_, cx: &mut App| {
        view.update(cx, |v, cx| v.close_menu(cx)).ok();
    })
}

/// [`popup_menu`] with the submenu along `open` open; `on_open` opens one.
pub(super) fn popup_cascade(
    view: &WeakEntity<PluginWindowView>,
    id: &'static str,
    entries: Vec<CascadeEntry>,
    open: &[usize],
    on_open: OnOpen,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    cascade(id, entries, open, None, on_open, closing(view), scope)
}

/// The parameter rows, scrolling down when they do not fit.
fn params_view(
    view: &WeakEntity<PluginWindowView>,
    lines: Vec<Line>,
    scope: &mut RegistryScope,
) -> AnyElement {
    let mut list = scope.container();
    let rows: Vec<AnyElement> = lines
        .into_iter()
        .map(|l| param_row(view, l, &mut list))
        .collect();
    div()
        .id("plugin-params")
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(
            div()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(rows),
        )
        .child(list.clip())
        .into_any_element()
}

/// One parameter: its name, its slider and its value.
fn param_row(
    view: &WeakEntity<PluginWindowView>,
    l: Line,
    scope: &mut RegistryScope,
) -> AnyElement {
    let name = div()
        .relative()
        .flex_none()
        .w(px(NAME_WIDTH as f32))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(l.name.clone())
        .child(scope.control("text", &l.name, true));
    let slider = match &l.shape {
        Shape::Slider => slider(view, &l, scope),
        Shape::Level => level(&l, scope),
        Shape::Choice {
            names,
            current,
            open,
        } => div()
            .flex_1()
            .min_w(px(40.))
            .child(popup_of(view, &l, names, *current, *open, scope))
            .into_any_element(),
    };
    let value = div()
        .relative()
        .flex_none()
        .w(px(VALUE_WIDTH as f32))
        .flex()
        .justify_end()
        .font_family(MONO)
        .text_size(px(11.))
        .child(l.value.clone())
        .child(scope.control("text", &l.value, true));
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .h(px(22.))
        .child(name)
        .child(slider)
        .child(value)
        .into_any_element()
}

/// A parameter's slider: the track, its filled part and the thumb; a
/// press takes the value under the pointer and drags (not while
/// read-only).
fn slider(view: &WeakEntity<PluginWindowView>, l: &Line, scope: &mut RegistryScope) -> AnyElement {
    let track = Rc::new(Cell::new(Bounds::default()));
    let drawn = track.clone();
    let share = l.share as f32;
    let id = l.id;
    let mut el = div()
        .id(gpui::ElementId::Name(format!("plugin-param:{id}").into()))
        .relative()
        .flex_1()
        .min_w(px(40.))
        .h(px(20.))
        .opacity(if l.editable { 1. } else { 0.45 })
        .child(
            canvas(move |b, _, _| drawn.set(b), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(9.))
                .h(px(2.))
                .rounded(px(1.))
                .bg(colors::track()),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(9.))
                .h(px(2.))
                .w(relative(share))
                .rounded(px(1.))
                .bg(rgb(colors::fill())),
        )
        .child(
            div()
                .absolute()
                .top(px(3.))
                .left(relative(share))
                .ml(px(-7.))
                .size(px(14.))
                .rounded_full()
                .bg(rgb(colors::thumb())),
        )
        .child(scope.control_with("slider", &l.name, l.editable, Some(&l.accessibility), false));
    if l.editable {
        let view = view.clone();
        el = el.on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            let at = track.get();
            view.update(cx, |v, cx| v.param_down(id, at, e.position.x, cx))
                .ok();
            cx.stop_propagation();
        });
    }
    el.into_any_element()
}

/// A choice parameter's pop-up: its value's name; each row sets that
/// value, one undo step.
pub(super) fn choice_popup(
    view: &WeakEntity<PluginWindowView>,
    p: &ParamRow,
    menu: Option<Menu>,
    scope: &mut RegistryScope,
) -> AnyElement {
    let l = Line::of(p, menu);
    match &l.shape {
        Shape::Choice {
            names,
            current,
            open,
        } => popup_of(view, &l, names, *current, *open, scope),
        _ => div().into_any_element(),
    }
}

fn popup_of(
    view: &WeakEntity<PluginWindowView>,
    l: &Line,
    names: &[String],
    current: Option<usize>,
    open: bool,
    scope: &mut RegistryScope,
) -> AnyElement {
    let id = l.id;
    let face = popup_face(
        view,
        gpui::ElementId::Name(format!("plugin-choice:{id}").into()),
        &l.name,
        &l.value,
        &l.value,
        Some(Menu::Choice(id)),
        scope,
    );
    if !open {
        return face.into_any_element();
    }
    let entries = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let picking = view.clone();
            CascadeEntry::item(name.clone(), move |_, cx: &mut App| {
                picking.update(cx, |v, cx| v.pick_choice(id, i, cx)).ok();
            })
            .checked(current == Some(i))
        })
        .collect();
    let menu = popup_menu(view, "plugin-choice-menu", entries, scope);
    face.children(menu).into_any_element()
}

/// A read-only parameter's level bar, filled from the range's least to its
/// value (recorded as a disabled `slider` valued with its text).
fn level(l: &Line, scope: &mut RegistryScope) -> AnyElement {
    let share = l.share as f32;
    div()
        .relative()
        .flex_1()
        .min_w(px(40.))
        .h(px(20.))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(6.))
                .h(px(8.))
                .rounded(px(2.))
                .bg(colors::track()),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(6.))
                .h(px(8.))
                .w(relative(share))
                .rounded(px(2.))
                .bg(rgb(colors::fill())),
        )
        .child(scope.control_with("slider", &l.name, false, Some(&l.accessibility), false))
        .into_any_element()
}

/// The window's pointer listeners for a slider's drag, registered on every
/// paint and checked at the event: GPUI dispatches against the last frame
/// drawn, so a release before the frame after the press still finds them.
fn drag_listeners(view: WeakEntity<PluginWindowView>) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let moved = view.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    moved.update(cx, |v, cx| v.param_moved(e, cx)).ok();
                }
            });
            let released = view.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                    released.update(cx, |v, cx| v.param_up(cx)).ok();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// The Built-in Synth window's content: the sounds, then the caption.
fn synth_body(
    app: &Entity<AppState>,
    token: WindowToken,
    sound: Option<BuiltinSound>,
    scope: &mut RegistryScope,
) -> AnyElement {
    let mut group = scope.container();
    let radios: Vec<AnyElement> = SOUNDS
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let on = sound == Some(s);
            let title = sound_title(s);
            let app = app.clone();
            div()
                .id(("synth-sound", i))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .child(if on { "\u{25C9}" } else { "\u{25CB}" })
                .child(title)
                .child(group.control_selected("radio", title, true, None, on))
                .on_click(move |_, _, cx| {
                    app.update(cx, |st, cx| {
                        st.plugin_windows
                            .with_synth(token, &mut st.store, |m, d| m.set_sound(d, s));
                        cx.notify();
                    });
                })
                .into_any_element()
        })
        .collect();
    let sounds = div()
        .relative()
        .flex()
        .flex_row()
        .gap(px(12.))
        .child(div().flex_none().child(format!("{SOUND}:")))
        .child(div().flex().flex_col().gap(px(4.)).children(radios))
        .child(group.this("radiogroup", SOUND, true));
    let caption = div()
        .relative()
        .text_size(px(11.))
        .text_color(rgb(colors::dim()))
        .child(CAPTION)
        .child(scope.control("text", CAPTION, true));
    div()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(sounds)
        .child(caption)
        .into_any_element()
}
