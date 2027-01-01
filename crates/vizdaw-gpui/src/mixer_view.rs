//! The mixer (Swift `MixerView`, `MixerBar`, `ChannelStrips`,
//! `ChannelStrip`): the bar (the DSP load, Add Bus and the Add Track and
//! Instruments menus, `mixer_bar_menus`) over the strips,
//! side by side in the model's order with master after a divider. Every
//! strip shares the rows above its fader (`StripGrid`, explicit heights,
//! Decision M8), so faders, level boxes and buttons line up. Top to
//! bottom: the header (colour bar, name, kind; a click selects, ⌘- or
//! ⇧-click adds or removes, a double-click renames, its menu holds
//! Rename…, Set All Strips to ▸, Remove Bus, Colour ▸ and the group and
//! VCA items), the instrument slot, the EQ slot, the inserts (each with
//! its dot and menu, dragged to reorder), the sends (name, PRE chip,
//! knob and level box, their menu; the Send menu and New Bus), the output
//! menu, the pan, the fader with its scale and meter, the level, M S R I
//! and the automation mode. Master has no sends, output, pan or solo (a
//! blank keeps the row). A strip silent because others solo dims to
//! half; the selected strip's edge is the accent. "Open" and a slot's
//! double-click (the EQ slot's click) open its plug-in window, and the
//! Built-in Synth slot's double-click its sound window. "+" and "EQ ＋"
//! open the plug-in browser (`plugin_browser`, the effects) under them
//! for the end of the inserts or the EQ, as does the EQ menu's
//! "Replace…"; a pick goes there, and one that adds an insert opens the
//! new insert's plug-in window (the EQ's pick opens none). A click on an
//! instrument strip's own slot, or on the Built-in Synth's, opens the
//! instrument menu at the pointer; its pick replaces the instrument and
//! opens the new slot's plug-in window. Esc or a press outside closes the
//! browser and the menu.
//!
//! A grouped strip shows its group tag under its kind (its menu: Link
//! Mutes, Link Solos, Remove from Group, Ungroup); a drag of its fader is
//! the core's group drag, ⌥ at the press moving it alone. While the mixer
//! has a VCA every strip has the VCA offset row under its level box (a
//! member's fader shows its own level). External MIDI destinations'
//! strips (`midi_strip`) sit before the first bus and the VCA columns
//! (`vca_strip`) after the strips; all of them share the strips' rows.
//!
//! The strips scroll across (and down, when even the shortest fader does
//! not fit); only the strips in view are drawn and recorded.
//!
//! One [`MixerView`] per placement (the Mix view's centre, the bottom
//! pane, the Mixer window, and the left pane's Channel Strip, which
//! shows only the focused track's strip, centred, with no bar; a press
//! whose column goes ends): it says it appeared when made and that it
//! went when dropped (the last placement's going releases every open
//! touch), and the window losing the keyboard cancels its drag.
//!
//! While a placement shows it polls the mixer every 30 Hz period (Swift's
//! `MixerView` task: `tick` reads the levels, the automation state and,
//! while playing, the heard values, at most once per period however many
//! placements ask); every placement redraws when a tick changed what it
//! shows. Between two reads a meter above silence asks for every frame
//! and is drawn fallen by the time since the read (`level_at`).

use crate::appearance::ThemedCorners as _;
use crate::midi_fx::FxLane;
use crate::midi_fx::settings::{FxPicker, HeldSlider};
use crate::popup_list::{PopupList, popup_anchor};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Bounds, ClickEvent, Context, DispatchPhase, Entity, Focusable,
    FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Rgba, ScrollDelta, ScrollEvent,
    StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window, anchored, canvas,
    deferred, div, point, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::builtin_synth_window::builtin_synth_destination;
use vizdaw_app::input_fx::SettingsSlot;
use vizdaw_app::lane_inputs::LaneInputs;
use vizdaw_app::mixer::layout::{
    BAND_PADDING, BandShade, RowHeights, StripGrid, StripLayout, StripRowKind, band_of, banded,
    midi_rows, rows_of, vca_rows,
};
use vizdaw_app::mixer::meters::{METER_PERIOD, POLL_INTERVAL};
use vizdaw_app::mixer::{
    AutomationModes, BrowserTarget, GroupLabels, InstrumentChoice, InstrumentMenu,
    InstrumentMenuItem, InstrumentRow, LOUDNESS_HELP, Loudness, MeterLevel, MidiControl,
    MidiStripLabels, MidiStripMath, MixerColumn, MixerModel, MixerPlacement, SendLabels,
    SlotLabels, SlotMenuItem, SlotPlace, SlotState, StripPalette, VcaStripLabels, midi_fx_key,
};
use vizdaw_app::plugin_browser::SEARCH;
use vizdaw_app::theme::{PanelBands, Theme, TypeScale};
use vizdaw_app::track_routing::{self, RoutingPick, RoutingRow, destination_menu};
use vizdaw_app::view::StripFocus;
use vizdaw_ffi::PluginKindTag;
use vizdaw_ffi::automation::AutomationModeRow;
use vizdaw_ffi::edit::MonitorModeRow;
use vizdaw_ffi::events::AutomationTargetRow as Target;
use vizdaw_ffi::input_fx::InputFxRow;
use vizdaw_ffi::mixer::{DestRow, StripKindRow, StripRow, SwatchRow};
use vizdaw_ffi::snapshot::{LaneRow, PluginRefRow, SlotRow};

use crate::arrangement::colors;
use crate::controls::{
    self, ControlBinding, Entry, Grip, KnobSize, MixerRef, NumberBinding, NumberBox, Toggle, fader,
};
use crate::frame_stats;
use crate::icons;
use crate::input_picker;
use crate::legend::Typed;
use crate::menus::{MixerMenuItem, MixerOp, RunCommand};
use crate::mixer_bar_menus::BarMenu;
use crate::plugin_browser;
use crate::plugin_windows::{self, Subject};
use crate::registry::{Does, RegistryScope};
use crate::strip_palette::{KnobFunction, tokens};
use crate::text_input::{TextInput, TextInputEvent};

/// What a placement shows when the mixer cannot be read (Swift's
/// `ContentUnavailableView`).
pub const UNAVAILABLE: &str = "Mixer Unavailable";
pub const UNAVAILABLE_NOTE: &str = "The mixer of this document could not be read.";
/// The bar's button.
pub const ADD_BUS: &str = "Add Bus";
/// The padding around the strips (`spacing.s`).
pub const PADDING: f64 = 8.;
/// The bar's height.
pub const BAR_HEIGHT: f64 = 32.;
/// A strip silenced by another's solo is drawn at this opacity, all of it
/// but its edge (Swift's `StripPanel` factor, `S/ChannelStrip.swift:230`,
/// which Swift gave the panel's fill alone).
pub const SOLO_DIMMED: f32 = 0.5;
/// How many frames [`MixerView::fits`] keeps.
const FITS_KEPT: usize = 32;
/// The rename field's label.
pub const NAME: &str = "Name";
/// The header's parts: the colour bar, the name and the kind, 2 apart.
const NAME_TOP: f64 = StripLayout::COLOUR_BAR + 2.;
const NAME_HEIGHT: f64 = 16.;
const KIND_TOP: f64 = NAME_TOP + NAME_HEIGHT + 2.;
const KIND_HEIGHT: f64 = 14.;
/// A wheel line in points.
const LINE: f32 = 20.;
/// How often a shown placement polls (Swift sleeps 33 ms between ticks;
/// `tick` reads at most every 30 ms).
pub const POLL_EVERY: Duration = METER_PERIOD;

/// A column of the mixer: an audio strip, a VCA, or an external MIDI
/// destination's strip; in the left pane, a MIDI track with no
/// destination (its track).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColumnKey {
    Strip(u64),
    Vca(u64),
    Dest(u64),
    Track(u64),
}

/// The destination the disabled controls of a MIDI track with no
/// destination name (they never act on it).
const NO_DEST: u64 = u64::MAX;

/// A column's typed box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum BoxKind {
    /// The level (a MIDI strip's volume).
    Level,
    Pan,
    /// Send `n`'s (from 0).
    Send(usize),
}

/// A strip's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripMenu {
    Output,
    Automation,
    /// The name's menu (Rename…, Colour ▸, …).
    Strip,
    /// The sends' "Send" menu: the buses, then New Bus.
    AddSend,
    /// Send `n`'s (from 0) menu: Pre-Fader, On, Remove Send.
    Send(usize),
    /// A slot's menu (the slot's ID).
    Slot(u64),
    /// An instrument strip's (or the Built-in Synth's) instrument menu,
    /// at the pointer (Swift `InstrumentMenu`).
    Instrument,
    /// A grouped strip's group tag: Link Mutes, Link Solos, Remove from
    /// Group, Ungroup.
    GroupTag,
    /// A strip's "VCA" mark: Remove from each VCA that holds it.
    VcaMark,
    /// A VCA's name menu (its ID with it): Rename VCA…, Delete VCA.
    Vca,
    /// A VCA's automation mode menu (its ID with it).
    VcaMode,
    /// The input picker of an audio path's input track.
    Input,
    /// The fader's and its level box's menu: MIDI Learn
    /// (`S/ChannelStrip.swift:929`).
    Fader,
    /// The pan knob's and its box's menu: MIDI Learn (`:882`).
    Pan,
    /// M's menu: MIDI Learn (`:1007`).
    Mute,
    /// S's menu: MIDI Learn (`:1013`); master has no S.
    Solo,
    /// The MIDI FX section's effect menu, under its "+"; the key is the
    /// strip's (`midi_fx_key` for a MIDI strip).
    MidiFx,
    /// MIDI effect `n`'s (from 0) menu: Change To, Bypass, Remove; keyed
    /// as [`StripMenu::MidiFx`].
    MidiFxSlot(usize),
    /// The left pane's MIDI strip's name, the focused track's
    /// destination menu; the key is the strip's (`midi_fx_key`), and
    /// [`DestMenu`] says which track it was opened on.
    MidiDest,
    /// A key's VCA picker under the first selected strip's name: Assign
    /// to VCA's (each VCA, then New VCA) or, `remove`, Remove from VCA's
    /// (the VCAs holding the selection).
    VcaPicker {
        remove: bool,
    },
}

/// The left strip's destination menu as it opened (read once): the shown
/// sequence and track it belongs to, and its rows. It is drawn, and a pick
/// applies, only while the strip shows that track of that sequence.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DestMenu {
    pub(crate) seq: u64,
    pub(crate) lane: u64,
    pub(crate) rows: Vec<RoutingRow>,
}

impl StripMenu {
    /// The column the menu belongs to: `id` names a VCA for a VCA's
    /// menus, else a strip.
    fn column(self, id: u64) -> ColumnKey {
        match self {
            StripMenu::Vca | StripMenu::VcaMode => ColumnKey::Vca(id),
            // A MIDI strip's section keys by `midi_fx_key`: a destination
            // (top bits 10) or, with none, its track (11).
            StripMenu::MidiFx | StripMenu::MidiFxSlot(_) | StripMenu::MidiDest => match id >> 62 {
                2 => ColumnKey::Dest(id & !(1 << 63)),
                3 => ColumnKey::Track(id & !(3 << 62)),
                _ => ColumnKey::Strip(id),
            },
            _ => ColumnKey::Strip(id),
        }
    }
}

/// The gap between two inserts and their height: a drag moves an insert
/// one place per this many points.
const INSERT_PITCH: f64 = RowHeights::SLOT + RowHeights::PART_GAP;
/// How far the pointer moves before a press on an insert drags it.
const DRAG_START: f32 = 2.;

/// An insert dragged to another place among its strip's inserts (Swift's
/// drag and drop of a slot): nothing is sent until the drop, which is one
/// `move_insert`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InsertDrag {
    pub strip: u64,
    pub slot: u64,
    /// Its place now (from 0).
    pub from: usize,
    /// The strip's inserts.
    count: usize,
    /// Where the press went down (window y).
    origin: f32,
    /// Where it drops, once the pointer moved: its new place (from 0).
    pub over: Option<usize>,
}

/// A MIDI effect dragged to another place in its track's chain (Swift
/// `MidiFxSlot`'s drag and drop), as an insert's: nothing is sent until
/// the drop, which is one `midi_fx_reorder`, and only while the track's
/// chain is still the one at the press (slice 10r pre-flight F4).
#[derive(Debug, Clone, PartialEq)]
pub struct FxDrag {
    /// The section's key (`midi_fx_key` for a MIDI strip).
    pub key: u64,
    pub lane: u64,
    /// Its place now (from 0).
    pub from: usize,
    /// The chain's effects.
    count: usize,
    /// Where the press went down (window y).
    origin: f32,
    /// Where it drops, once the pointer moved: its new place (from 0).
    pub over: Option<usize>,
    /// The track's chain at the press, as the document held it.
    chain: Vec<InputFxRow>,
}

/// The place a slot pressed at place `from` of `count` is over after the
/// pointer moved `dy` from the press: a place per [`INSERT_PITCH`], within
/// the chain.
fn drag_place(from: usize, count: usize, dy: f32) -> usize {
    let places = (f64::from(dy) / INSERT_PITCH).round();
    let last = count.saturating_sub(1) as f64;
    (from as f64 + places).clamp(0., last) as usize
}

/// `lane`'s chain as the document holds it (no draft); `None` when the
/// shown sequence has no such track.
fn committed_chain(d: &DocumentModel, lane: u64) -> Option<Vec<InputFxRow>> {
    d.lanes()
        .iter()
        .find(|l| l.id == lane)
        .map(|l| l.input_fx.clone())
}

/// The mark of where a dragged slot (insert or MIDI effect) at place
/// `from` drops at `to`: above the slot it moves before, below the one it
/// moves after; slot `i` of the column starts at `top(i)`.
pub(crate) fn drop_mark(from: usize, to: usize, top: impl Fn(usize) -> f64) -> gpui::Div {
    let gap = RowHeights::PART_GAP;
    let y = if to < from {
        top(to) - gap / 2.
    } else {
        top(to) + RowHeights::SLOT + gap / 2.
    };
    at(0., y - 1., StripLayout::inner(), 2.)
        .rounded(px(1.))
        .bg(rgb(tokens().accent))
}

/// How a strip was drawn last frame: its dimming, its edge, its meter and
/// its legends.
#[derive(Debug, Clone, PartialEq)]
pub struct StripLook {
    pub strip: u64,
    /// Silent because other strips solo: the strip at [`SOLO_DIMMED`].
    pub dimmed: bool,
    /// Selected: the 2-point accent edge.
    pub selected: bool,
    /// The meter as drawn (the last read fallen by the time since).
    pub meter: MeterLevel,
    /// The name and the kind as drawn, in the theme's label case.
    pub legends: (String, String),
}

/// What a rename field renames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameTarget {
    /// A strip, in its header: losing the keyboard commits.
    Strip(u64),
    /// A VCA, in a popover under its name: dismissing it cancels.
    Vca(u64),
}

impl RenameTarget {
    fn renaming(self, m: &MixerModel, p: MixerPlacement) -> bool {
        match self {
            RenameTarget::Strip(s) => m.is_renaming(s, p),
            RenameTarget::Vca(v) => m.is_renaming_vca(v, p),
        }
    }

    /// Ends it in the mixer (still renaming here), with the field's text
    /// when `commit`.
    fn end(
        self,
        m: &mut MixerModel,
        d: &mut DocumentModel,
        p: MixerPlacement,
        text: String,
        commit: bool,
    ) {
        if !self.renaming(m, p) {
            return;
        }
        match (self, commit) {
            (RenameTarget::Strip(_), true) => {
                m.rename_draft = text;
                m.commit_rename(d);
            }
            (RenameTarget::Strip(_), false) => m.cancel_rename(),
            (RenameTarget::Vca(_), true) => {
                m.rename_draft = text;
                m.commit_vca_rename(d);
            }
            (RenameTarget::Vca(_), false) => m.cancel_vca_rename(),
        }
    }
}

/// An open rename field.
pub(crate) struct RenameField {
    pub(crate) target: RenameTarget,
    pub(crate) field: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

/// The open plug-in browser's search field (one per placement).
pub(crate) struct BrowserField {
    target: BrowserTarget,
    field: Entity<TextInput>,
    /// The field's text as last drawn for.
    search: String,
    _subscriptions: Vec<Subscription>,
}

/// The instrument menu, opened at the pointer: what it was made with.
struct PointerMenu {
    /// Where the click went down (window).
    at: gpui::Point<Pixels>,
    menu: InstrumentMenu,
    /// The slot "Open Editor" opens.
    slot: Option<u64>,
    /// What the click's second press opens (the double-click's window:
    /// the slot's, or the Built-in Synth's sounds).
    double: Option<Subject>,
}

/// A hidden strip a surface leads to, and the first strip shown then
/// ([`MixerView::led`]): each with its place among the audio strips.
type Led = ((u64, usize), Option<(u64, usize)>);

/// One placement of a document's mixer: its scroll, its typed boxes, its
/// open menu, plug-in browser and rename field.
pub struct MixerView {
    pub(crate) mixer: MixerRef,
    /// The strips' scroll (x, y), in points.
    scroll: (f64, f64),
    /// The first audio strip last told to the document (outer `None`:
    /// never told).
    reported: Option<Option<(u64, usize)>>,
    /// A surface asked for a hidden strip: that strip and its place, and
    /// the first strip shown in its stead. It counts as the first until
    /// the strips scroll.
    led: Option<Led>,
    /// A hand scroll (wheel or `scroll_to`) since the last draw: it wins
    /// over a surface's request that frame.
    hand: bool,
    /// How far the strips scrolled last frame at most (x, y).
    room: (f64, f64),
    /// The strips' area, as last drawn.
    area: Rc<Cell<Bounds<Pixels>>>,
    boxes: HashMap<(ColumnKey, BoxKind), Entity<NumberBox>>,
    pub(crate) menu: Option<(u64, StripMenu)>,
    /// The open destination menu's rows, read as it opened.
    pub(crate) dest_rows: Option<DestMenu>,
    /// The track the open input or MIDI effect menu acts on.
    pub(crate) menu_lane: Option<u64>,
    /// The open submenus of the open menu: each depth's row.
    submenu: Vec<usize>,
    insert_drag: Option<InsertDrag>,
    fx_drag: Option<FxDrag>,
    /// The last MIDI effect drag moved: the click its release may make
    /// (back over its own slot) opens nothing. Cleared at the next press.
    fx_dragged: bool,
    pub(crate) rename: Option<RenameField>,
    /// The instrument menu's state while it is the open menu.
    pointer_menu: Option<PointerMenu>,
    /// The bar's open menu (no strip's menu is open meanwhile).
    bar_menu: Option<BarMenu>,
    /// The open plug-in browser's field.
    browser: Option<BrowserField>,
    /// The MIDI FX popover's open list and the popover it belongs to: it
    /// shows, and Escape closes it, only while that popover shows.
    pub(crate) fx_picker: Option<(SettingsSlot, FxPicker)>,
    /// The MIDI FX popover's slider held.
    pub(crate) fx_slider: Option<HeldSlider>,
    /// Where the open browser's opener was drawn: a press on it is its
    /// own toggle, not a press outside.
    browser_opener: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The placement told the mixer it shows.
    appeared: bool,
    /// The mixer was asked for (to show, or to be read again) less than
    /// [`POLL_INTERVAL`] ago: a busy core is not asked again until this
    /// ends, which draws a frame.
    hold: Option<Task<()>>,
    drawn: Vec<StripLook>,
    /// Each frame's strips' height (padding included) and the height of
    /// the area they were made for, the last [`FITS_KEPT`] frames.
    fits: Vec<(f64, f64)>,
    /// The MIDI strips drawn last frame: each destination and the note
    /// activity its meter showed.
    midi_drawn: Vec<(u64, f64)>,
    /// The VCAs drawn last frame: each one's name and kind line as drawn.
    vca_legends: Vec<(u64, (String, String))>,
    /// The MIDI strips drawn last frame: each destination's name and kind
    /// as drawn.
    midi_legends: Vec<(u64, (String, String))>,
    /// The mixer's `shown_version` this placement last drew for.
    seen: Option<u64>,
    /// When the placement came (the synthetic meters' clock).
    started: Instant,
    /// Polls every [`POLL_EVERY`] while the placement lives.
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl MixerView {
    /// The placement `mixer` names, in `window`.
    pub fn new(mixer: MixerRef, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let p = mixer.placement;
        let gone = mixer.clone();
        cx.on_release(move |v: &mut MixerView, cx| {
            // A placement that goes (its window closed) shows no strip.
            if p != MixerPlacement::Strip {
                gone.app.update(cx, |s, _| {
                    s.store
                        .with_document(gone.doc, |d, _| d.set_mixer_shown(p, None))
                });
            }
            if let Some(r) = v.rename.take() {
                let owner = rename_owner(p);
                let text = r.field.read(cx).text().to_owned();
                gone.app.update(cx, |s, cx| {
                    s.store
                        .with_document(gone.doc, |d, _| d.end_text_editing(&owner));
                    cx.notify();
                });
                // The field goes with its placement (the bottom pane hidden
                // for a frame): a strip's rename commits, as a field
                // losing the keyboard does (Swift's `endPaneEdits`); a
                // VCA's popover goes with it, cancelled.
                let target = r.target;
                let commit = matches!(target, RenameTarget::Strip(_));
                gone.with(cx, |m, d| target.end(m, d, p, text, commit));
                drop(r);
            }
            if v.browser.take().is_some() {
                gone.with(cx, |m, d| {
                    d.end_text_editing(&browser_owner(p));
                    if m.shows_browser(p) {
                        m.close_browser();
                    }
                });
            }
            // A MIDI FX slider held as the placement goes: one edit.
            if let Some(held) = v.fx_slider.take() {
                gone.with(cx, |_, d| held.commit(d));
            }
            if v.appeared {
                gone.with(cx, |m, d| m.disappeared(d, p, Instant::now()));
            }
        })
        .detach();
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                if this.update(cx, |v, cx| v.poll(cx)).is_err() {
                    break;
                }
            }
        });
        let mut v = MixerView {
            _subscriptions: vec![controls::watch_activation(mixer.clone(), window, cx)],
            seen: None,
            started: cx.background_executor().now(),
            _poll: poll,
            mixer,
            scroll: (0., 0.),
            reported: None,
            led: None,
            hand: false,
            room: (0., 0.),
            area: Rc::default(),
            boxes: HashMap::new(),
            menu: None,
            dest_rows: None,
            menu_lane: None,
            submenu: vec![],
            insert_drag: None,
            fx_drag: None,
            fx_dragged: false,
            rename: None,
            pointer_menu: None,
            bar_menu: None,
            browser: None,
            fx_picker: None,
            fx_slider: None,
            browser_opener: Rc::default(),
            appeared: false,
            hold: None,
            drawn: vec![],
            fits: vec![],
            midi_drawn: vec![],
            vca_legends: vec![],
            midi_legends: vec![],
        };
        // Now, so the frame that shows the placement has its strips; a
        // busy core is asked again when the hold ends.
        if !v.appear(cx) && !v.refused(cx) {
            v.may_ask(cx);
        }
        v
    }

    /// Tells the mixer (made first if need be) this placement shows; true
    /// when it could. Nothing redraws for it: the caller draws next.
    fn appear(&mut self, cx: &mut Context<Self>) -> bool {
        if self.appeared {
            return true;
        }
        let (doc, p) = (self.mixer.doc, self.mixer.placement);
        let (shown, alerted) = self.mixer.app.update(cx, |s, _| {
            let shown = s
                .store
                .with_document(doc, |d, _| d.with_mixer(|m, _| m.appeared(p)).is_some())
                .unwrap_or(false);
            (shown, s.store.alert().is_some())
        });
        self.appeared = shown;
        // An alert the read raised shows at the next frame.
        if !shown && alerted {
            let app = self.mixer.app.clone();
            cx.defer(move |cx| app.update(cx, |_, cx| cx.notify()));
        }
        shown
    }

    /// The mixer was refused at this document version (not Busy): it is
    /// not asked again until the document moves, which draws anyway.
    fn refused(&self, cx: &App) -> bool {
        self.mixer
            .app
            .read(cx)
            .store
            .document(self.mixer.doc)
            .is_some_and(DocumentModel::mixer_refused)
    }

    /// Whether the mixer may be asked for now: not within
    /// [`POLL_INTERVAL`] of the last ask. Asking holds it that long, and
    /// the hold's end draws a frame (which asks again if still needed).
    fn may_ask(&mut self, cx: &mut Context<Self>) -> bool {
        if self.hold.is_some() {
            return false;
        }
        self.hold = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(POLL_INTERVAL).await;
            this.update(cx, |v, cx| {
                v.hold = None;
                cx.notify();
            })
            .ok();
        }));
        true
    }

    pub fn placement(&self) -> MixerPlacement {
        self.mixer.placement
    }

    /// One poll of the shown placement (Swift `MixerModel.tick`): a
    /// release waiting on Busy is retried; at most once per period the
    /// mixer is read again if the document moved, and the levels, the
    /// automation state and the heard values are read. The placement
    /// redraws when that changed what it shows (another placement's tick
    /// counts too); the app redraws when the document or its alert moved.
    fn poll(&mut self, cx: &mut Context<Self>) {
        if !self.appeared {
            return;
        }
        self.drop_lost_browser(cx);
        let now = cx.background_executor().now();
        let (doc, started) = (self.mixer.doc, self.started);
        let shown = self.mixer.app.update(cx, |s, cx| {
            let alert = s.store.alert().map(|a| a.id);
            let ticked = s.store.with_document(doc, |d, _| {
                let seen =
                    |d: &DocumentModel| (d.snapshot().version, d.alert.as_ref().map(|a| a.id));
                let before = seen(d);
                let shown = d.with_mixer(|m, d| {
                    if m.tick(d, now) && frame_stats::synthetic_meters() {
                        let strips = m.snapshot().strips.iter().map(|s| s.id);
                        let l = frame_stats::synthetic_levels(strips, started, now);
                        m.take_levels(&l, now);
                    }
                    m.shown_version()
                });
                (shown, seen(d) != before)
            });
            let (shown, moved) = ticked.unwrap_or((None, false));
            if moved || s.store.alert().map(|a| a.id) != alert {
                cx.notify();
            }
            shown
        });
        if shown.is_some() && shown != self.seen {
            self.seen = shown;
            cx.notify();
        }
    }

    /// The strips drawn last frame, left to right.
    pub fn drawn(&self) -> &[StripLook] {
        &self.drawn
    }

    /// The last frames' strips: each one's height (padding included) and
    /// the height of the area it was made for, oldest first.
    pub fn fits(&self) -> &[(f64, f64)] {
        &self.fits
    }

    /// The MIDI strips drawn last frame, left to right: each destination
    /// and the note activity (0…1) its meter showed.
    pub fn midi_drawn(&self) -> &[(u64, f64)] {
        &self.midi_drawn
    }

    /// The VCAs drawn last frame, left to right: each one and its name and
    /// kind line as drawn.
    pub fn vca_legends(&self) -> &[(u64, (String, String))] {
        &self.vca_legends
    }

    /// The MIDI strips drawn last frame, left to right: each destination
    /// and its name and kind as drawn.
    pub fn midi_legends(&self) -> &[(u64, (String, String))] {
        &self.midi_legends
    }

    /// The strips' scroll (x, y).
    pub fn scroll(&self) -> (f64, f64) {
        self.scroll
    }

    /// How far the strips scrolled at most last frame (x, y).
    pub fn room(&self) -> (f64, f64) {
        self.room
    }

    /// Scrolls the strips to (x, y) (kept inside them at the next draw).
    pub fn scroll_to(&mut self, x: f64, y: f64, cx: &mut Context<Self>) {
        self.scroll = (x.max(0.), y.max(0.));
        self.hand = true;
        cx.notify();
    }

    /// The open menu: its strip and which.
    pub fn menu(&self) -> Option<(u64, StripMenu)> {
        self.menu
    }

    /// Starts the rename of `strip` in this placement: a field holding the
    /// name, focused. Return commits (blank or unchanged sends nothing),
    /// Escape cancels, the field losing the keyboard commits. A rename
    /// already open commits first.
    pub fn begin_rename(&mut self, strip: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_field(RenameTarget::Strip(strip), window, cx);
    }

    /// Starts the rename of VCA `vca` in this placement (Swift's popover
    /// under its name): Return commits, Escape cancels, and the popover
    /// going (a click elsewhere, the field losing the keyboard) cancels.
    pub fn begin_vca_rename(&mut self, vca: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_field(RenameTarget::Vca(vca), window, cx);
    }

    /// The open rename field's target.
    pub fn renaming(&self) -> Option<RenameTarget> {
        self.rename.as_ref().map(|r| r.target)
    }

    fn begin_field(&mut self, target: RenameTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.end_rename(true, cx);
        let p = self.mixer.placement;
        let Some(name) = self.mixer.with(cx, |m, _| {
            match target {
                RenameTarget::Strip(strip) => {
                    m.strip(strip)?;
                    m.begin_rename(strip, p);
                }
                RenameTarget::Vca(vca) => {
                    m.vca(vca)?;
                    m.begin_vca_rename(vca, p);
                }
            }
            Some(m.rename_draft.clone())
        }) else {
            return;
        };
        let Some(name) = name else { return };
        let label = match target {
            RenameTarget::Strip(_) => NAME,
            RenameTarget::Vca(_) => VcaStripLabels::RENAME_FIELD,
        };
        let field = cx.new(|cx| TextInput::new(label, cx).with_text(&name));
        let focus = field.focus_handle(cx);
        // A strip's field losing the keyboard commits; a VCA's popover
        // going cancels (Swift).
        let blur_commits = matches!(target, RenameTarget::Strip(_));
        let subscriptions = vec![
            cx.subscribe_in(
                &field,
                window,
                |this, _, e: &TextInputEvent, _, cx| match e {
                    TextInputEvent::Confirm => this.end_rename(true, cx),
                    TextInputEvent::Cancel => this.end_rename(false, cx),
                    TextInputEvent::Tab | TextInputEvent::BackTab => {}
                },
            ),
            cx.on_blur(&focus, window, move |this, _, cx| {
                this.end_rename(blur_commits, cx)
            }),
            // The mixer holds what is typed, so a commit from elsewhere (a
            // view change, Save) takes it.
            cx.observe(&field, move |this, field, cx| {
                let text = field.read(cx).text().to_owned();
                let p = this.mixer.placement;
                // Only a changed text reaches the mixer: `with` redraws
                // every window, and the field notifies on every caret
                // move and blink.
                let changed = this
                    .mixer
                    .read(cx, |m, _| target.renaming(m, p) && m.rename_draft != text)
                    .unwrap_or(false);
                if changed {
                    this.mixer.with(cx, |m, _| m.rename_draft = text);
                }
            }),
        ];
        window.focus(&focus, cx);
        let owner = rename_owner(p);
        let doc = self.mixer.doc;
        self.mixer.app.update(cx, |s, cx| {
            s.store
                .with_document(doc, |d, _| d.begin_text_editing(&owner));
            cx.notify();
        });
        self.rename = Some(RenameField {
            target,
            field,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// Ends the open rename field: the strip or VCA is renamed to its
    /// text when `commit` and the mixer still renames it here.
    pub fn end_rename(&mut self, commit: bool, cx: &mut Context<Self>) {
        let Some(r) = self.rename.take() else { return };
        let text = r.field.read(cx).text().to_owned();
        let p = self.mixer.placement;
        let (doc, owner) = (self.mixer.doc, rename_owner(p));
        self.mixer.app.update(cx, |s, cx| {
            s.store
                .with_document(doc, |d, _| d.end_text_editing(&owner));
            cx.notify();
        });
        let target = r.target;
        self.mixer
            .with(cx, |m, d| target.end(m, d, p, text, commit));
        cx.notify();
    }

    /// The open menu's open submenus: each depth's row.
    pub fn submenu(&self) -> &[usize] {
        &self.submenu
    }

    pub(crate) fn toggle_menu(&mut self, strip: u64, which: StripMenu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some((strip, which)) {
            None
        } else {
            Some((strip, which))
        };
        self.submenu.clear();
        self.pointer_menu = None;
        self.bar_menu = None;
        cx.notify();
    }

    /// Opens the left strip's destination menu of `lane` (the strip's
    /// `key`), reading its rows now, once; or closes it when it is open.
    pub(crate) fn toggle_dest_menu(&mut self, key: u64, lane: u64, cx: &mut Context<Self>) {
        if self.menu == Some((key, StripMenu::MidiDest)) {
            self.close_menu(cx);
            return;
        }
        let rows = self
            .mixer
            .with(cx, |_, d| {
                let seq = d.selected_seq()?;
                let row = d.lanes().iter().find(|l| l.id == lane)?.clone();
                Some(DestMenu {
                    seq,
                    lane,
                    rows: destination_menu(d, &row),
                })
            })
            .flatten();
        self.close_menu(cx);
        if rows.is_some() {
            self.menu = Some((key, StripMenu::MidiDest));
            self.dest_rows = rows;
        }
    }

    /// The strip name's menu (a right-click): a strip outside the
    /// selection is selected first, so the menu acts on it alone; inside
    /// it, the menu acts on the selection (mixer channel menu slice,
    /// design point 1).
    pub(crate) fn open_strip_menu(&mut self, strip: u64, cx: &mut Context<Self>) {
        self.mixer.with(cx, |m, d| {
            if !d.selected_strips().contains(&strip) {
                m.select(d, strip, false);
            }
        });
        self.open_menu(strip, StripMenu::Strip, cx);
    }

    /// Opens a context menu (a right-click).
    pub(crate) fn open_menu(&mut self, strip: u64, which: StripMenu, cx: &mut Context<Self>) {
        self.menu = Some((strip, which));
        self.submenu.clear();
        self.pointer_menu = None;
        self.bar_menu = None;
        cx.notify();
    }

    /// Opens a MIDI effect menu of track `lane`'s.
    pub(crate) fn open_fx_menu(
        &mut self,
        key: u64,
        which: StripMenu,
        lane: u64,
        cx: &mut Context<Self>,
    ) {
        self.open_menu(key, which, cx);
        self.menu_lane = Some(lane);
    }

    /// A key's Assign to VCA (`remove` false) or Remove from VCA: the VCA
    /// picker under the first selected strip's name. False (nothing
    /// opened) with no selected strip here, or, for Remove, with no VCA
    /// holding the selection.
    pub fn open_vca_picker(&mut self, remove: bool, cx: &mut Context<Self>) -> bool {
        let first = self
            .mixer
            .read(cx, |m, d| {
                let strips = m.selected_members(d);
                let first = *strips.first()?;
                (!remove || !m.vcas_holding(&strips).is_empty()).then_some(first)
            })
            .flatten();
        let Some(strip) = first else {
            return false;
        };
        self.open_menu(strip, StripMenu::VcaPicker { remove }, cx);
        true
    }

    /// The bar's open menu.
    pub fn bar_menu(&self) -> Option<BarMenu> {
        self.bar_menu
    }

    /// Opens the bar's menu `which`, or closes it when it is open.
    pub(crate) fn toggle_bar_menu(&mut self, which: BarMenu, cx: &mut Context<Self>) {
        let open = self.bar_menu != Some(which);
        self.close_menu(cx);
        if open {
            self.bar_menu = Some(which);
        }
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.dest_rows = None;
        self.submenu.clear();
        self.pointer_menu = None;
        self.bar_menu = None;
        cx.notify();
    }

    /// A press on an open menu's backdrop: the menu closes. The second
    /// press of a double-click on the slot whose click opened the
    /// instrument menu opens what the double-click opens (Swift held the
    /// click back until the double-click failed).
    fn backdrop_press(&mut self, clicks: usize, cx: &mut Context<Self>) {
        let double = self
            .pointer_menu
            .as_ref()
            .and_then(|p| p.double)
            .filter(|_| clicks >= 2);
        self.close_menu(cx);
        if let Some(subject) = double {
            plugin_windows::show_later(self.mixer.doc, subject, cx);
        }
    }

    /// Whether there is something [`Self::escape`] closes.
    pub(crate) fn popup_open(&self, cx: &App) -> bool {
        if self.menu.is_some() || self.bar_menu.is_some() || self.browser.is_some() {
            return true;
        }
        let picker = self.fx_picker.as_ref().map(|(slot, _)| *slot);
        let p = self.mixer.placement;
        let shown = self.mixer.read(cx, |_, d| {
            let s = d.input_fx().settings();
            s.is_some_and(|s| s.placement == p || Some(s) == picker)
        });
        shown.unwrap_or(false)
    }

    /// Escape: each press closes one thing of this placement and answers
    /// true. First an open menu (a strip's or the bar's, with its
    /// submenus), then the plug-in browser, then the MIDI FX popover's open
    /// list, then the MIDI FX settings popover shown here (another
    /// placement's stays).
    pub(crate) fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.menu.is_some() || self.bar_menu.is_some() {
            self.close_menu(cx);
            return true;
        }
        if self.browser.is_some() {
            self.close_browser(cx);
            return true;
        }
        if let Some((slot, _)) = self.fx_picker.take() {
            cx.notify();
            let shown = self
                .mixer
                .read(cx, |_, d| d.input_fx().settings() == Some(slot))
                .unwrap_or(false);
            if shown {
                return true;
            }
        }
        let p = self.mixer.placement;
        let shown = self.mixer.with(cx, |_, d| {
            let shown = d.input_fx().settings().is_some_and(|s| s.placement == p);
            if shown {
                d.midi_fx_close_settings();
            }
            shown
        });
        let shown = shown.unwrap_or(false);
        if shown {
            cx.notify();
        }
        shown
    }

    /// A click on `strip`'s own instrument slot, or on the Built-in
    /// Synth's, at `at`: the instrument menu there (Swift
    /// `InstrumentMenu.popUp`, `S/MixerView.swift:356-391`). "Open
    /// Editor" opens the slot's window (disabled for the Built-in Synth
    /// and a plug-in with no editor); each format's submenu has its
    /// makers', which list the usable plug-in instruments, the loaded one
    /// checked. For the Built-in Synth strip the destination is the focused
    /// track's when it plays a Built-in Synth (Swift's `synthFocus`), else
    /// the first.
    fn open_instrument_menu(
        &mut self,
        strip: u64,
        at: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let rows = self
            .mixer
            .app
            .read(cx)
            .app_plugins
            .browser(PluginKindTag::Instrument);
        let made = self
            .mixer
            .with(cx, |m, d| {
                let s = m.strip(strip)?.clone();
                match s.kind {
                    StripKindRow::Instrument { .. } => {
                        let x = s.instrument.as_ref()?;
                        let mut menu = MixerModel::instrument_menu(&rows, Some(&x.plugin));
                        menu.open_editor &= x.has_editor;
                        Some((menu, Some(x.id), Some(Subject::Plugin(x.id))))
                    }
                    StripKindRow::BuiltinSynth => {
                        m.synth_focus = d.focus_lanes().first().and_then(|l| l.midi_dest);
                        let dest = m.instrument_destination(&s);
                        let menu = MixerModel::instrument_menu(&rows, None);
                        Some((menu, None, dest.map(Subject::BuiltinSynth)))
                    }
                    _ => None,
                }
            })
            .flatten();
        let Some((menu, slot, double)) = made else {
            return;
        };
        self.menu = Some((strip, StripMenu::Instrument));
        self.bar_menu = None;
        self.submenu.clear();
        self.pointer_menu = Some(PointerMenu {
            at,
            menu,
            slot,
            double,
        });
        cx.notify();
    }

    /// Where the open plug-in browser's pick goes, if it is open here.
    pub fn browser_target(&self) -> Option<BrowserTarget> {
        self.browser.as_ref().map(|b| b.target)
    }

    /// Opens the plug-in browser for `target` under its button (Swift
    /// `openBrowser`), its search field taking the keyboard. Its list is
    /// the catalog's usable plug-ins of the target's kind, read now.
    pub fn open_browser(
        &mut self,
        target: BrowserTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        let (doc, p) = (self.mixer.doc, self.mixer.placement);
        let opened = self.mixer.app.update(cx, |s, cx| {
            cx.notify();
            let plugins = &s.app_plugins;
            s.store
                .with_document(doc, |d, _| {
                    let opened = d
                        .with_mixer(|m, _| m.open_browser(target, p, plugins))
                        .is_some();
                    if opened {
                        d.begin_text_editing(&browser_owner(p));
                    }
                    opened
                })
                .unwrap_or(false)
        });
        if !opened {
            return;
        }
        let field = cx.new(|cx| TextInput::new(SEARCH, cx));
        let focus = field.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &field,
                window,
                |this, _, e: &TextInputEvent, _, cx| match e {
                    TextInputEvent::Confirm => this.confirm_browser(cx),
                    TextInputEvent::Cancel => this.close_browser(cx),
                    TextInputEvent::Tab | TextInputEvent::BackTab => {}
                },
            ),
            // The list follows the search (not the caret's blink).
            cx.observe(&field, |this, field, cx| {
                let text = field.read(cx).text().to_owned();
                if let Some(b) = this.browser.as_mut()
                    && b.search != text
                {
                    b.search = text;
                    cx.notify();
                }
            }),
        ];
        window.focus(&focus, cx);
        self.browser = Some(BrowserField {
            target,
            field,
            search: String::new(),
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// The browser's button: it opens the browser for `target`, or closes
    /// it when it is open for it.
    fn toggle_browser(
        &mut self,
        target: BrowserTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.browser_target() == Some(target) {
            self.close_browser(cx);
        } else {
            self.open_browser(target, window, cx);
        }
    }

    /// Closes the plug-in browser with no pick.
    pub fn close_browser(&mut self, cx: &mut Context<Self>) {
        if self.browser.take().is_none() {
            return;
        }
        let p = self.mixer.placement;
        self.mixer.with(cx, |m, d| {
            d.end_text_editing(&browser_owner(p));
            if m.shows_browser(p) {
                m.close_browser();
            }
        });
        cx.notify();
    }

    /// A press at `at` outside the browser: it closes, unless the press is
    /// on its button (which toggles it).
    fn press_outside_browser(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        if self.browser_opener.get().is_some_and(|b| b.contains(&at)) {
            return;
        }
        self.close_browser(cx);
    }

    /// `plugin` picked in the browser: it goes where the browser was
    /// opened (the end of the inserts, or the EQ slot) and the browser
    /// closes. A pick that adds an insert opens the new insert's editor, as
    /// the instrument menu's pick does (a deliberate change from the Swift
    /// app, whose browser pick opened no window; owner, 2026-12-04); a
    /// refused pick, or one for the EQ or an instrument, opens none.
    fn pick_browser(&mut self, plugin: &PluginRefRow, cx: &mut Context<Self>) {
        let Some(b) = self.browser.take() else {
            return;
        };
        let p = self.mixer.placement;
        let doc = self.mixer.doc;
        let slot = self
            .mixer
            .with(cx, |m, d| {
                d.end_text_editing(&browser_owner(p));
                // Not another placement's browser.
                if m.shows_browser(p) && m.browser_target() == Some(b.target) {
                    m.pick(d, plugin)
                } else {
                    None
                }
            })
            .flatten()
            .filter(|_| matches!(b.target, BrowserTarget::Insert { .. }));
        if let Some(slot) = slot {
            plugin_windows::show_later(doc, Subject::Plugin(slot), cx);
        }
        cx.notify();
    }

    /// The browser open here went elsewhere (another placement opened
    /// one) or lost its strip (an undo): its field goes, so the transport
    /// keys work again.
    fn drop_lost_browser(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.browser_target() else {
            return;
        };
        let strip = match target {
            BrowserTarget::Insert { strip } | BrowserTarget::Eq { strip } => Some(strip),
            BrowserTarget::Instrument | BrowserTarget::Destination(_) => None,
        };
        let p = self.mixer.placement;
        let kept = self
            .mixer
            .read(cx, |m, _| {
                m.shows_browser(p)
                    && m.browser_target() == Some(target)
                    && strip.is_none_or(|s| m.strip(s).is_some())
            })
            .unwrap_or(false);
        if !kept {
            self.close_browser(cx);
        }
    }

    /// Return in the search: picks the one plug-in it leaves.
    fn confirm_browser(&mut self, cx: &mut Context<Self>) {
        let Some(b) = &self.browser else { return };
        let text = b.field.read(cx).text().to_owned();
        let only = self
            .mixer
            .read(cx, |m, _| {
                m.browser()
                    .and_then(|x| plugin_browser::only_match(x, &text, cx))
            })
            .flatten();
        if let Some(plugin) = only {
            self.pick_browser(&plugin, cx);
        }
    }

    fn open_submenu(&mut self, path: Vec<usize>, cx: &mut Context<Self>) {
        if self.submenu != path {
            self.submenu = path;
            cx.notify();
        }
    }

    /// The insert being dragged.
    pub fn insert_drag(&self) -> Option<InsertDrag> {
        self.insert_drag
    }

    /// A press on insert `slot` at place `from` of `strip`'s `count`.
    fn press_insert(&mut self, strip: u64, slot: u64, from: usize, count: usize, y: Pixels) {
        self.insert_drag = Some(InsertDrag {
            strip,
            slot,
            from,
            count,
            origin: f32::from(y),
            over: None,
        });
    }

    /// The pointer moved while an insert may be dragged: past
    /// [`DRAG_START`] it drags, a place per [`INSERT_PITCH`]; a move
    /// without the button (its up went elsewhere) ends the drag, moving
    /// nothing.
    fn drag_insert(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(d) = self.insert_drag.as_mut() else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.insert_drag = None;
            cx.notify();
            return;
        }
        let dy = f32::from(e.position.y) - d.origin;
        if d.over.is_none() && dy.abs() < DRAG_START {
            return;
        }
        let over = drag_place(d.from, d.count, dy);
        if d.over != Some(over) {
            d.over = Some(over);
            cx.notify();
        }
    }

    /// A press while an insert drag is open: its mouse-up never came, so
    /// it ends where it started.
    fn cancel_insert_drag(&mut self, cx: &mut Context<Self>) {
        if self.insert_drag.take().is_some() {
            cx.notify();
        }
    }

    /// The mouse-up: a dragged insert lands at its new place (one core
    /// call); back where it was, or never dragged, nothing is sent.
    fn drop_insert(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.insert_drag.take() else {
            return;
        };
        cx.notify();
        let p = self.mixer.placement;
        if let Some(to) = d.over.filter(|to| *to != d.from) {
            self.mixer.with(cx, |m, doc| {
                // Not when its channel hid since the last draw.
                if !m.hides_strip(d.strip, p) {
                    m.move_insert(doc, d.slot, d.strip, to);
                }
            });
        }
    }

    /// The MIDI effect being dragged.
    pub fn fx_drag(&self) -> Option<FxDrag> {
        self.fx_drag.clone()
    }

    /// A press on slot `from` of `lane`'s section `key`: it may be
    /// dragged. The chain is the document's at the press.
    pub(crate) fn press_fx(&mut self, key: u64, lane: u64, from: usize, y: Pixels, cx: &App) {
        self.fx_drag = self
            .mixer
            .read(cx, |_, d| committed_chain(d, lane))
            .flatten()
            .filter(|chain| from < chain.len())
            .map(|chain| FxDrag {
                key,
                lane,
                from,
                count: chain.len(),
                origin: f32::from(y),
                over: None,
                chain,
            });
    }

    /// The pointer moved while an effect may be dragged: as an insert's.
    fn drag_fx(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(d) = self.fx_drag.as_mut() else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.fx_drag = None;
            cx.notify();
            return;
        }
        let dy = f32::from(e.position.y) - d.origin;
        if d.over.is_none() && dy.abs() < DRAG_START {
            return;
        }
        let over = drag_place(d.from, d.count, dy);
        if d.over != Some(over) {
            d.over = Some(over);
            cx.notify();
        }
    }

    /// A press: an effect drag whose mouse-up never came ends where it
    /// started, and the last drag's release is over (a guard: a press on a
    /// slot starts a drag whose own drop sets the flag again).
    fn cancel_fx_drag(&mut self, cx: &mut Context<Self>) {
        self.fx_dragged = false;
        if self.fx_drag.take().is_some() {
            cx.notify();
        }
    }

    /// The mouse-up: a dragged effect lands at its new place (one edit),
    /// unless its track's chain changed since the press (an Undo, the
    /// Co-Producer: the place would name another effect). Back where it
    /// was, or never dragged, nothing is sent.
    fn drop_fx(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.fx_drag.take() else {
            return;
        };
        cx.notify();
        self.fx_dragged = d.over.is_some();
        let Some(to) = d.over.filter(|to| *to != d.from) else {
            return;
        };
        let p = self.mixer.placement;
        self.mixer.with(cx, |m, doc| {
            // Not when its channel hid since the last draw.
            let key = StripMenu::MidiFx.column(d.key);
            let shown =
                p == MixerPlacement::Strip || m.columns().iter().any(|c| column_key(c) == key);
            if shown && committed_chain(doc, d.lane).as_ref() == Some(&d.chain) {
                doc.midi_fx_reorder(d.lane, d.from, to);
            }
        });
    }

    /// Whether this release ends a drag, not a click: true once, for the
    /// release of a drag that moved.
    pub(crate) fn take_fx_dragged(&mut self) -> bool {
        std::mem::take(&mut self.fx_dragged)
    }

    fn wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let (dx, dy) = match e.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(p) => (p.x * LINE, p.y * LINE),
        };
        // ⇧, or no room down: a vertical wheel scrolls across.
        let across = e.modifiers.shift || self.room.1 <= 0.;
        let (dx, dy) = if across && dx == 0. {
            (dy, 0.)
        } else {
            (dx, dy)
        };
        self.scroll = (
            (self.scroll.0 - f64::from(dx)).max(0.),
            (self.scroll.1 - f64::from(dy)).max(0.),
        );
        self.hand = true;
        cx.notify();
    }

    /// The box `key`, made once and kept while its strip is there.
    pub(crate) fn number_box(
        &mut self,
        key: (ColumnKey, BoxKind),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<NumberBox> {
        self.boxes
            .entry(key)
            .or_insert_with(|| cx.new(|cx| NumberBox::new(window, cx)))
            .clone()
    }
}

fn rename_owner(p: MixerPlacement) -> String {
    format!("mixer rename {p:?}")
}

fn browser_owner(p: MixerPlacement) -> String {
    format!("mixer plug-in browser {p:?}")
}

/// An output menu choice: its title and its bus (`None`: master).
type OutputChoice = (String, Option<u64>);

/// What a slot row shows.
struct SlotPart {
    id: u64,
    /// The plugin's name.
    name: String,
    /// Its record's label ("Comp", "Pad, instrument").
    label: String,
    /// Its hover help ("Comp (CLAP)").
    help: String,
    dot: Rgba,
    bypass: bool,
    /// It passes audio through (a placeholder, faulted): the name dims.
    dim: bool,
}

/// What a strip's instrument row shows.
enum InstrumentPart {
    Plugin(SlotPart),
    BuiltinSynth,
}

/// What one send shows.
struct SendPart {
    index: usize,
    /// The bus it feeds.
    name: String,
    enabled: bool,
    pre_fader: bool,
    knob: ControlBinding,
    level: NumberBinding,
}

/// What one strip in view shows.
struct StripParts {
    index: usize,
    id: u64,
    name: String,
    /// Co-Producer added it: its name row shows the badge.
    co_producer: bool,
    kind_label: String,
    /// The name and the kind as drawn (the theme's label case).
    drawn_name: String,
    drawn_kind: String,
    instrument: Option<InstrumentPart>,
    eq: Option<SlotPart>,
    inserts: Vec<SlotPart>,
    /// The sends (none for master).
    sends: Option<Vec<SendPart>>,
    bar: Rgba,
    cap: Rgba,
    dimmed: bool,
    selected: bool,
    fader: ControlBinding,
    level: NumberBinding,
    pan: Option<(ControlBinding, NumberBinding)>,
    mute: Toggle,
    solo: Option<Toggle>,
    arm: Toggle,
    monitor: Toggle,
    /// The input row: the input track's picker and monitor button.
    input: Option<InputParts>,
    /// The output menu's face and its choices (title, bus).
    output: Option<(String, Vec<OutputChoice>)>,
    mode: AutomationModeRow,
    meter: MeterLevel,
    /// Master's readings.
    loudness: Option<Loudness>,
    /// Its group's tag, when grouped.
    group: Option<GroupTag>,
    /// The VCA offset row, while the mixer has a VCA.
    offset: Option<OffsetParts>,
    /// The MIDI FX section, on a strip that has one.
    midi_fx: Option<crate::midi_fx::Fx>,
}

/// A strip's input row (Swift `StripInputView`): the input track's picker
/// and its monitor button.
struct InputParts {
    lane: LaneRow,
    /// The picker's face (Swift `pickerTitle`).
    title: String,
    /// "Input of <track>[, recording ⇠ <synth>]".
    help: String,
    /// The monitor button, `<track>: <help>`.
    monitor: Toggle,
    monitor_help: &'static str,
}

/// A grouped strip's tag (Swift `StripGroupTag`).
struct GroupTag {
    id: u64,
    name: String,
    colour: Rgba,
    link_mute: bool,
    link_solo: bool,
}

/// A strip's VCA offset row (Swift `StripVcaOffset`).
struct OffsetParts {
    /// "VCA −3.0"; none at 0.0.
    text: Option<String>,
    /// The "VCA" mark, lit while a VCA mutes or solos it; none for a
    /// strip in no VCA.
    mark: Option<bool>,
}

/// What a VCA column shows (Swift `VcaStripCells`).
pub(crate) struct VcaParts {
    pub(crate) index: usize,
    pub(crate) id: u64,
    /// Its label: "VCA <name>".
    pub(crate) title: String,
    /// "VCA · 3 members".
    pub(crate) kind_line: String,
    /// The name and the kind line as drawn (the theme's label case).
    pub(crate) drawn_name: String,
    pub(crate) drawn_kind: String,
    pub(crate) colour: Rgba,
    /// Co-Producer made it: it shows the Co-Producer mark.
    pub(crate) co_producer: bool,
    pub(crate) fader: ControlBinding,
    pub(crate) level: NumberBinding,
    pub(crate) mute: Toggle,
    pub(crate) solo: Toggle,
    pub(crate) mode: AutomationModeRow,
}

/// What an external MIDI destination's strip shows (Swift
/// `MidiStripCells`); in the left pane a MIDI track's, which may have no
/// destination ("No Destination": only R works).
pub(crate) struct MidiParts {
    pub(crate) index: usize,
    /// The destination; `None` for a track with none.
    pub(crate) id: Option<u64>,
    pub(crate) key: ColumnKey,
    pub(crate) name: String,
    pub(crate) kind_label: String,
    /// The name and the kind as drawn (the theme's label case).
    pub(crate) drawn_name: String,
    pub(crate) drawn_kind: String,
    pub(crate) cap: Rgba,
    pub(crate) pan: ControlBinding,
    pub(crate) pan_box: NumberBinding,
    /// The pan is set (unset values are dimmed).
    pub(crate) pan_set: bool,
    pub(crate) fader: ControlBinding,
    pub(crate) volume: NumberBinding,
    pub(crate) volume_set: bool,
    pub(crate) mute: Toggle,
    pub(crate) arm: Toggle,
    /// The track R arms.
    pub(crate) lane: Option<u64>,
    /// The note activity, 0…1.
    pub(crate) activity: f64,
    /// A focused track plays it (in the mixer's placements).
    pub(crate) selected: bool,
    /// The MIDI FX section: the track R arms, or none.
    pub(crate) midi_fx: crate::midi_fx::Fx,
    /// The name is the track's destination menu (the left pane's strip
    /// with a track): the track's name, for "Destination of <track>".
    /// Every other placement shows the name as text.
    pub(crate) dest_menu: Option<String>,
}

/// One column in view (made and drawn once a frame each, so not boxed).
#[allow(clippy::large_enum_variant)]
enum ColumnParts {
    Audio(StripParts),
    Vca(VcaParts),
    Midi(MidiParts),
}

impl ColumnParts {
    fn index(&self) -> usize {
        match self {
            ColumnParts::Audio(s) => s.index,
            ColumnParts::Vca(v) => v.index,
            ColumnParts::Midi(m) => m.index,
        }
    }
}

/// What the placement draws this frame.
struct Gathered {
    grid: StripGrid,
    /// The theme draws bands behind the rows (its grid has them).
    banded: bool,
    columns: usize,
    divider_before: Option<usize>,
    scroll: (f64, f64),
    /// How far right the columns are drawn (the left pane centres its
    /// strip).
    shift: f64,
    /// The most it scrolls (x, y).
    room: (f64, f64),
    strips: Vec<ColumnParts>,
    /// Every column, drawn or not.
    keys: HashSet<ColumnKey>,
    renaming: Option<(u64, MixerPlacement)>,
    renaming_vca: Option<(u64, MixerPlacement)>,
    /// The column whose control this placement's press holds.
    pressed: Option<ColumnKey>,
    /// The first audio strip (not master) in view, and its place among the
    /// audio strips, hidden ones counted; none in the left pane.
    first_audio: Option<(u64, usize)>,
}

/// A column a placement shows: one of the mixer's, or (the left pane) a
/// MIDI track's strip, with or without its external destination.
#[derive(Clone, Copy)]
enum Column<'a> {
    Mixer(MixerColumn<'a>),
    Track {
        lane: &'a LaneRow,
        dest: Option<&'a DestRow>,
    },
}

/// The left pane has a column to show for the focused track.
pub(crate) fn has_focused_column(m: &MixerModel, d: &DocumentModel) -> bool {
    !focused_column(m, d).is_empty()
}

/// The left pane's column (Swift `LeftStripPane`): the strip the focused
/// track plays through, or its MIDI strip; none for the inspector or
/// nothing focused (the pane shows its note).
fn focused_column<'a>(m: &'a MixerModel, d: &'a DocumentModel) -> Vec<Column<'a>> {
    match d.left_strip(&m.snapshot().strips, m.destinations()) {
        StripFocus::Strip(id) => m
            .strip(id)
            .map(|s| Column::Mixer(MixerColumn::Audio(s)))
            .into_iter()
            .collect(),
        StripFocus::Midi { dest, lane } => d
            .lanes()
            .iter()
            .find(|l| l.id == lane)
            .map(|lane| Column::Track {
                lane,
                dest: dest.and_then(|x| m.destinations().iter().find(|r| r.id == x)),
            })
            .into_iter()
            .collect(),
        StripFocus::Inspector | StripFocus::Nothing => vec![],
    }
}

fn column_key(c: &MixerColumn<'_>) -> ColumnKey {
    match c {
        MixerColumn::Audio(s) => ColumnKey::Strip(s.id),
        MixerColumn::Midi(d) => ColumnKey::Dest(d.id),
        MixerColumn::Vca(v) => ColumnKey::Vca(v.id),
    }
}

/// The left edge of strip `strip`'s column, in the strips' content; a
/// hidden one's is the next strip's shown.
fn column_left(m: &MixerModel, strip: u64) -> Option<f64> {
    let strip = m.stand_in(strip)?;
    let cols = m.columns();
    let index = cols
        .iter()
        .position(|c| matches!(c, MixerColumn::Audio(s) if s.id == strip))?;
    let divider_before = m.master().map(|_| cols.len());
    Some(PADDING + StripGrid::x(index, divider_before))
}

#[allow(clippy::too_many_arguments)]
fn gather(
    m: &MixerModel,
    d: &DocumentModel,
    mixer: &MixerRef,
    view: (f64, f64),
    scroll: (f64, f64),
    now: Instant,
) -> Gathered {
    let p = mixer.placement;
    // The columns (strips, MIDI strips before the first bus, VCAs), then
    // master after the divider; the left pane's one strip (no divider).
    let (all, divider_before) = if p == MixerPlacement::Strip {
        (focused_column(m, d), None)
    } else {
        let mut all: Vec<Column<'_>> = m.columns().into_iter().map(Column::Mixer).collect();
        let divider_before = m.master().map(|_| all.len());
        all.extend(m.master().map(|s| Column::Mixer(MixerColumn::Audio(s))));
        (all, divider_before)
    };
    let rows: Vec<BTreeMap<StripRowKind, f64>> = all
        .iter()
        .map(|c| match c {
            Column::Mixer(MixerColumn::Audio(s)) => rows_of(
                s,
                m.input_lane(d, s).is_some(),
                m.shows_midi_fx(s)
                    .then(|| m.midi_fx_lane(d, s, p).map_or(0, |l| l.input_fx.len())),
            ),
            Column::Mixer(MixerColumn::Vca(_)) => vca_rows(),
            Column::Mixer(MixerColumn::Midi(x)) => {
                let lane = m.midi_strip_fx_target(d, x.id, p);
                midi_rows(lane.map_or(0, |l| l.input_fx.len()))
            }
            Column::Track { lane, .. } => midi_rows(lane.input_fx.len()),
        })
        .collect();
    // In a banded theme each banded row is taller by its band's padding.
    let banded_rows = crate::appearance::current().styles.panel_bands == PanelBands::Banded;
    let rows: Vec<BTreeMap<StripRowKind, f64>> = if banded_rows {
        rows.into_iter().map(banded).collect()
    } else {
        rows
    };
    let has_vcas = !m.vcas().is_empty();
    let grid = StripGrid::with_offset(&rows, (view.1 - 2. * PADDING).max(0.), has_vcas);
    let content = (
        2. * PADDING + StripGrid::width(all.len(), divider_before),
        2. * PADDING + grid.total,
    );
    let room = ((content.0 - view.0).max(0.), (content.1 - view.1).max(0.));
    let scroll = (scroll.0.clamp(0., room.0), scroll.1.clamp(0., room.1));
    // The left pane's strip is centred across a pane wider than it.
    let shift = if p == MixerPlacement::Strip {
        ((view.0 - content.0) / 2.).max(0.)
    } else {
        0.
    };
    let selected = d.selected_strips();
    use vizdaw_ffi::events::AutomationTargetRow as Target;
    let pressed = m
        .pressed(p)
        .and_then(|t| match t {
            Target::StripFader { strip }
            | Target::StripPan { strip }
            | Target::SendLevel { strip, .. } => Some(ColumnKey::Strip(strip)),
            Target::VcaFader { vca } => Some(ColumnKey::Vca(vca)),
            _ => None,
        })
        .or_else(|| m.midi_pressed(p).map(|(dest, _)| ColumnKey::Dest(dest)));
    let key_of = |c: &Column<'_>| match c {
        Column::Mixer(c) => column_key(c),
        Column::Track { dest: Some(x), .. } => ColumnKey::Dest(x.id),
        Column::Track { lane, dest: None } => ColumnKey::Track(lane.id),
    };
    let mut strips = vec![];
    let mut first_audio = None;
    for (index, c) in all.iter().enumerate() {
        let left = PADDING + StripGrid::x(index, divider_before);
        let in_view = left + StripLayout::WIDTH > scroll.0 && left < scroll.0 + view.0;
        if let Column::Mixer(MixerColumn::Audio(s)) = c
            && p != MixerPlacement::Strip
            && divider_before != Some(index)
            && first_audio.is_none()
            && left + StripLayout::WIDTH / 2. >= scroll.0
            && in_view
        {
            let at = m.strips().position(|x| x.id == s.id);
            first_audio = Some((s.id, at.unwrap_or(0)));
        }
        // A column whose control the mouse holds is drawn wherever it is,
        // so a scroll does not end the drag.
        if !in_view && pressed != Some(key_of(c)) {
            continue;
        }
        let part = match c {
            Column::Mixer(MixerColumn::Audio(s)) => {
                audio_parts(m, d, mixer, s, index, selected, has_vcas, now).map(ColumnParts::Audio)
            }
            Column::Mixer(MixerColumn::Vca(v)) => {
                vca_parts(m, mixer, v.id, index).map(ColumnParts::Vca)
            }
            Column::Mixer(MixerColumn::Midi(x)) => midi_parts(
                m,
                d,
                mixer,
                Some(x),
                m.midi_lane(d, x.id, p),
                m.is_midi_selected(d, x.id),
                index,
            )
            .map(ColumnParts::Midi),
            // The left pane's own MIDI strip is not marked: it shows by
            // focus.
            Column::Track { lane, dest } => {
                midi_parts(m, d, mixer, *dest, Some(lane), false, index).map(ColumnParts::Midi)
            }
        };
        strips.extend(part);
    }
    Gathered {
        grid,
        banded: banded_rows,
        columns: all.len(),
        divider_before,
        scroll,
        shift,
        room,
        strips,
        keys: all.iter().map(key_of).collect(),
        renaming: m.renaming(),
        renaming_vca: m.renaming_vca(),
        pressed,
        first_audio,
    }
}

/// Audio strip `s` (column `index`), as it shows.
#[allow(clippy::too_many_arguments)]
fn audio_parts(
    m: &MixerModel,
    d: &DocumentModel,
    mixer: &MixerRef,
    s: &StripRow,
    index: usize,
    selected: &std::collections::BTreeSet<u64>,
    has_vcas: bool,
    now: Instant,
) -> Option<StripParts> {
    let t = tokens();
    let master = s.kind == StripKindRow::Master;
    let fader = ControlBinding::fader(mixer, m, s.id)?;
    let level = NumberBinding::level(mixer, m, s.id)?;
    let mute = Toggle::mute(m, s.id)?;
    let lane = m.input_lane(d, s);
    // R works on a hidden track too: arming it shows it.
    let arms = m.arm_lane(d, s);
    let monitor = lane.map_or(MonitorModeRow::Off, |l| l.monitor);
    let output = (!master).then(|| {
        let mut choices = vec![("Master".to_owned(), None)];
        choices.extend(m.targets(s).iter().map(|b| (b.name.clone(), Some(b.id))));
        (format!("\u{2192} {}", m.output_name(s)), choices)
    });
    let slot = |x: &SlotRow, place| slot_part(m, x, place);
    let sends = (!master).then(|| {
        (0..s.sends.len())
            .filter_map(|i| {
                let send = &s.sends[i];
                Some(SendPart {
                    index: i,
                    name: m.send_name(send),
                    enabled: send.enabled,
                    pre_fader: send.pre_fader,
                    knob: ControlBinding::send(mixer, m, s.id, i)?,
                    level: NumberBinding::send(mixer, m, s.id, i)?,
                })
            })
            .collect()
    });
    let group = m.group_of(s).map(|g| GroupTag {
        id: g.id,
        name: g.name.clone(),
        colour: t.swatch(g.colour),
        link_mute: g.link_mute,
        link_solo: g.link_solo,
    });
    let offset = has_vcas.then(|| OffsetParts {
        text: MixerModel::vca_offset_text(m.vca_offset_db(s)),
        mark: (!s.vcas.is_empty()).then(|| m.vca_mark(s)),
    });
    Some(StripParts {
        index,
        id: s.id,
        name: s.name.clone(),
        co_producer: s.co_producer,
        kind_label: s.kind_label.clone(),
        drawn_name: drawn(&s.name),
        drawn_kind: drawn(&s.kind_label),
        instrument: MixerModel::instrument_row(s).map(|r| match r {
            InstrumentRow::Plugin(x) => InstrumentPart::Plugin(slot(x, SlotPlace::Instrument)),
            InstrumentRow::BuiltinSynth => InstrumentPart::BuiltinSynth,
        }),
        eq: s.eq.as_ref().map(|x| slot(x, SlotPlace::Eq)),
        inserts: s
            .inserts
            .iter()
            .enumerate()
            .map(|(i, x)| slot(x, SlotPlace::Insert(i)))
            .collect(),
        sends,
        bar: t.bar(s),
        cap: t.cap(s.kind_colour),
        dimmed: s.solo_muted,
        selected: selected.contains(&s.id),
        fader,
        level,
        pan: if master {
            None
        } else {
            ControlBinding::pan(mixer, m, s.id).zip(NumberBinding::pan(mixer, m, s.id))
        },
        mute,
        solo: if master { None } else { Toggle::solo(m, s.id) },
        arm: Toggle {
            letter: "R",
            on: arms.is_some_and(|l| l.arm),
            colour: t.state_record,
            label: format!("Record arm {}", s.name),
            enabled: arms.is_some(),
            touched: false,
        },
        monitor: Toggle {
            letter: "I",
            on: monitor != MonitorModeRow::Off,
            colour: if monitor == MonitorModeRow::Input {
                t.state_warning
            } else {
                t.state_play
            },
            label: format!("Input monitor {}", s.name),
            enabled: lane.is_some(),
            touched: false,
        },
        input: lane.map(|l| input_parts(d, l)),
        output,
        mode: s.automation,
        meter: m.meters().level_at(s.id, now),
        loudness: master.then(|| m.loudness().clone()),
        group,
        offset,
        midi_fx: m.shows_midi_fx(s).then(|| crate::midi_fx::Fx {
            lane: m
                .midi_fx_target(d, s, mixer.placement)
                .map(|l| FxLane::of(d, l)),
            key: s.id,
            name: s.name.clone(),
        }),
    })
}

/// The strip input picker's help (Swift `StripInputView`): "Input of
/// <track>", then ", recording ⇠ <synth>" for a synth's return.
pub fn input_help(d: &DocumentModel, lane: &LaneRow) -> String {
    match d.input_badge(lane) {
        Some(b) => format!("Input of {}, recording {b}", lane.name),
        None => format!("Input of {}", lane.name),
    }
}

/// The input row of a strip whose input track is `lane` (Swift
/// `StripInputView`).
fn input_parts(d: &DocumentModel, lane: &LaneRow) -> InputParts {
    let help = LaneInputs::monitor_help(lane.monitor);
    InputParts {
        lane: lane.clone(),
        title: d.input_picker_title(lane),
        help: input_help(d, lane),
        monitor: Toggle {
            letter: LaneInputs::monitor_label(lane.monitor),
            on: lane.monitor != MonitorModeRow::Off,
            colour: if lane.monitor == MonitorModeRow::Input {
                tokens().state_warning
            } else {
                tokens().state_play
            },
            label: format!("{}: {help}", lane.name),
            enabled: true,
            touched: false,
        },
        monitor_help: help,
    }
}

/// VCA `vca` (column `index`), as it shows (Swift `VcaStripCells`).
fn vca_parts(m: &MixerModel, mixer: &MixerRef, vca: u64, index: usize) -> Option<VcaParts> {
    let t = tokens();
    let v = m.vca(vca)?;
    let kind_line = VcaStripLabels::kind_line(v.members.len());
    Some(VcaParts {
        index,
        id: v.id,
        title: VcaStripLabels::title(&v.name),
        drawn_name: drawn(&v.name),
        drawn_kind: drawn(&kind_line),
        kind_line,
        colour: t.swatch(v.colour),
        co_producer: v.co_producer,
        fader: ControlBinding::vca(mixer, m, vca)?,
        level: NumberBinding::vca(mixer, m, vca)?,
        mute: Toggle {
            letter: "M",
            on: v.mute,
            colour: t.state_mute,
            label: VcaStripLabels::mute(&v.name),
            enabled: true,
            touched: false,
        },
        solo: Toggle {
            letter: "S",
            on: v.solo,
            colour: t.state_solo,
            label: VcaStripLabels::solo(&v.name),
            enabled: true,
            touched: false,
        },
        mode: v.automation,
    })
}

/// MIDI strip `x` (column `index`), as it shows (Swift
/// `MidiStripCells`): an external destination's, R arming `lane`; with no
/// destination (a MIDI track's in the left pane) "No Destination", its
/// pan, fader, volume and M off and R still arming the track.
fn midi_parts(
    m: &MixerModel,
    d: &DocumentModel,
    mixer: &MixerRef,
    x: Option<&DestRow>,
    lane: Option<&LaneRow>,
    selected: bool,
    index: usize,
) -> Option<MidiParts> {
    let t = tokens();
    let (name, mix) = match x {
        Some(x) => (x.name.clone(), Some(m.midi_mix(x.id)?)),
        None => (MidiStripMath::NO_DESTINATION.to_owned(), None),
    };
    let dest = x.map(|x| x.id);
    let off = |b: ControlBinding| ControlBinding {
        enabled: false,
        ..b
    };
    let off_box = |b: NumberBinding| NumberBinding {
        enabled: false,
        ..b
    };
    let (pan, pan_box, fader, volume) = match dest {
        Some(dest) => (
            ControlBinding::midi(mixer, m, dest, MidiControl::Pan)?,
            NumberBinding::midi_pan(mixer, m, dest)?,
            ControlBinding::midi(mixer, m, dest, MidiControl::Volume)?,
            NumberBinding::midi_volume(mixer, m, dest)?,
        ),
        None => {
            let grip = |control| ControlBinding {
                mixer: mixer.clone(),
                target: Grip::Midi {
                    dest: NO_DEST,
                    control,
                },
                label: String::new(),
                value: String::new(),
                position: 0.,
                enabled: false,
                touched: false,
            };
            let entry = |entry| NumberBinding {
                mixer: mixer.clone(),
                entry,
                label: String::new(),
                value: String::new(),
                enabled: false,
            };
            (
                off(ControlBinding {
                    label: MidiStripLabels::pan_knob(&name),
                    value: MidiStripMath::pan_label(None),
                    position: MidiStripMath::pan_position(None),
                    ..grip(MidiControl::Pan)
                }),
                off_box(NumberBinding {
                    label: MidiStripLabels::pan_box(&name),
                    value: MidiStripMath::pan_label(None),
                    ..entry(Entry::MidiPan { dest: NO_DEST })
                }),
                off(ControlBinding {
                    label: MidiStripLabels::fader(&name),
                    value: MidiStripMath::volume_label(None),
                    position: MidiStripMath::position(None),
                    ..grip(MidiControl::Volume)
                }),
                off_box(NumberBinding {
                    label: MidiStripLabels::volume_box(&name),
                    value: MidiStripMath::volume_label(None),
                    ..entry(Entry::MidiVolume { dest: NO_DEST })
                }),
            )
        }
    };
    let key = match (dest, lane) {
        (Some(dest), _) => ColumnKey::Dest(dest),
        (None, Some(l)) => ColumnKey::Track(l.id),
        (None, None) => return None,
    };
    let kind_label =
        MidiStripMath::kind_label(x.and_then(|x| x.channel), x.and_then(|x| x.mpe.as_ref()));
    Some(MidiParts {
        index,
        id: dest,
        key,
        drawn_name: drawn(&name),
        drawn_kind: drawn(&kind_label),
        kind_label,
        cap: t.cap(vizdaw_ffi::mixer::StripColourRow::Instrument),
        pan,
        pan_box,
        pan_set: mix.as_ref().is_some_and(|x| x.pan.is_some()),
        fader,
        volume,
        volume_set: mix.as_ref().is_some_and(|x| x.volume.is_some()),
        mute: Toggle {
            letter: "M",
            on: mix.as_ref().is_some_and(|x| x.mute),
            colour: t.state_mute,
            label: MidiStripLabels::mute(&name),
            enabled: dest.is_some(),
            touched: false,
        },
        arm: Toggle {
            letter: "R",
            on: lane.is_some_and(|l| l.arm),
            colour: t.state_record,
            label: MidiStripLabels::arm(lane.map_or(name.as_str(), |l| l.name.as_str())),
            enabled: lane.is_some(),
            touched: false,
        },
        lane: lane.map(|l| l.id),
        activity: dest.map_or(0., |dest| m.midi_activity(dest)),
        selected,
        midi_fx: crate::midi_fx::Fx {
            lane: match dest.filter(|_| mixer.placement != MixerPlacement::Strip) {
                Some(dest) => m.midi_strip_fx_target(d, dest, mixer.placement),
                None => lane.ok_or(MidiStripLabels::NO_TRACK_HELP),
            }
            .map(|l| FxLane::of(d, l)),
            key: midi_fx_key(dest, lane.map_or(0, |l| l.id)),
            name: name.clone(),
        },
        dest_menu: lane
            .filter(|_| mixer.placement == MixerPlacement::Strip)
            .map(|l| l.name.clone()),
        name,
    })
}

/// A strip legend (a name or kind) as the current theme draws it.
fn drawn(text: &str) -> String {
    crate::appearance::current().legend(text).into_owned()
}

/// The current theme's type scale.
pub(crate) fn type_scale() -> TypeScale {
    crate::appearance::current().type_scale
}

/// Slot `x` at `place`, as its row shows it.
fn slot_part(m: &MixerModel, x: &SlotRow, place: SlotPlace) -> SlotPart {
    SlotPart {
        id: x.id,
        name: x.plugin.name.clone(),
        label: SlotLabels::slot(x, place),
        help: m.slot_help(x),
        dot: dot(m.slot_state(x)),
        bypass: x.bypass,
        dim: m.slot_reason(x).is_some(),
    }
}

/// A slot's dot (Swift `SlotView.dot`): faulted, live, bypassed, loading
/// or a placeholder.
fn dot(state: SlotState) -> Rgba {
    let t = tokens();
    match state {
        SlotState::Faulted => rgb(t.state_error),
        SlotState::Live => rgb(t.state_play),
        SlotState::Bypassed => rgb(t.text_disabled),
        SlotState::Loading => rgb(t.state_offline),
        SlotState::Placeholder => rgb(t.state_warning),
    }
}

/// The placement `view` draws: the bar (not in the left pane), then the
/// strips. `scope` is the mixer's own container.
pub fn render(
    view: &Entity<MixerView>,
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // The legends' family: the installed list is read once, here.
    crate::legend::prepare(window);
    let (mixer, appeared) = {
        let v = view.read(cx);
        (v.mixer.clone(), v.appeared)
    };
    // A MIDI FX list belongs to the popover it was opened in: once that
    // closed, a popover opened later starts with its lists closed.
    let settings = mixer.read(cx, |_, d| d.input_fx().settings()).flatten();
    if view
        .read(cx)
        .fx_picker
        .is_some_and(|(s, _)| Some(s) != settings)
    {
        view.update(cx, |v, _| v.fx_picker = None);
    }
    // The poll's clock (the test platform's is its own).
    let now = cx.background_executor().now();
    let doc = mixer.doc;
    let sample_rate = mixer
        .app
        .read(cx)
        .transport(doc)
        .map_or(0., |t| t.state().sample_rate);
    // A mixer that could not be made when the placement came: asked again
    // (at most every poll interval), and the placement registers then.
    if !appeared {
        view.update(cx, |v, cx| {
            if !v.refused(cx) && v.may_ask(cx) {
                v.appear(cx);
            }
        });
    }
    let stale = mixer.read(cx, |m, d| m.needs_refresh(d)).unwrap_or(false);
    if stale && view.update(cx, |v, cx| v.may_ask(cx)) {
        // Not while drawing: the next turn reads it again.
        let again = mixer.clone();
        cx.defer(move |cx| {
            again.with(cx, |m, d| m.refresh_if_needed(d));
        });
    }
    let Some(load) = mixer.read(cx, |m, _| m.load_text(sample_rate)) else {
        view.update(cx, |v, _| v.drawn.clear());
        // A busy core is quiet (asked again); a refusal says so.
        let refused = mixer
            .app
            .read(cx)
            .store
            .document(doc)
            .is_some_and(DocumentModel::mixer_refused);
        return unavailable(refused, scope);
    };
    let weak = view.downgrade();
    // The left pane's strip has no bar.
    let bar = (mixer.placement != MixerPlacement::Strip)
        .then(|| crate::mixer_bar_menus::bar(view, &load, &mut scope.container(), window, cx));
    // A waiting learn's banner, below the bar (`S/MixerView.swift:78`).
    let banner = (mixer.placement != MixerPlacement::Strip)
        .then(|| crate::learn_banner::learn_banner(doc, &mut scope.container(), cx))
        .flatten();
    let area_scope = scope.container();
    let clip = area_scope.clip();
    let t = tokens();
    let dragging = weak.clone();
    // An insert's drag, and a MIDI FX slider's, follow the pointer
    // anywhere in the window: these listeners are registered on every
    // paint and see at the event whether one is pressed (the mouse-up may
    // come before the frame after the press). They listen in the capture
    // phase, so no element that stops the event can keep the drop from
    // them; and a press while a drag is still open (its mouse-up was lost)
    // ends that drag first: an insert moves nothing, a slider edits once.
    let listeners = canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let pressed = dragging.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    pressed
                        .update(cx, |v, cx| {
                            v.cancel_insert_drag(cx);
                            v.cancel_fx_drag(cx);
                            v.release_fx_slider(cx);
                        })
                        .ok();
                }
            });
            let moved = dragging.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    moved
                        .update(cx, |v, cx| {
                            v.drag_insert(e, cx);
                            v.drag_fx(e, cx);
                            v.move_fx_slider(e, cx);
                        })
                        .ok();
                }
            });
            let dropped = dragging.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                    dropped
                        .update(cx, |v, cx| {
                            v.drop_insert(cx);
                            v.drop_fx(cx);
                            v.release_fx_slider(cx);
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
    // The strips are made once the area's bounds are known, in this frame:
    // they never fit an area measured a frame before (a status line that
    // came or went, a pane resized, a placement just made).
    let shown = view.clone();
    let strips = crate::fit::fitted(move |bounds, window, cx| {
        strips_in(&shown, bounds, area_scope, now, window, cx)
    });
    let wheel = weak.clone();
    let strips_area = div()
        .id("mixer-strips")
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(listeners)
        .child(strips)
        .child(clip)
        .on_scroll(move |e, _, cx| {
            wheel.update(cx, |v, cx| v.wheel(e, cx)).ok();
            cx.stop_propagation();
        });
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .bg(rgb(t.surface_panel))
        .text_color(rgb(t.text_primary))
        .when_some(bar, |d, bar| {
            d.child(bar)
                .child(div().h(px(1.)).flex_none().bg(t.separator))
        })
        .children(banner)
        .child(strips_area)
        .into_any_element()
}

/// The strips of `view` for its area's `bounds` this frame (made while
/// the area is laid out): the columns in view and master's divider, as
/// large as the area.
fn strips_in(
    view: &Entity<MixerView>,
    bounds: Bounds<Pixels>,
    mut area_scope: RegistryScope,
    now: Instant,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (mixer, mut scroll, area) = {
        let v = view.read(cx);
        (v.mixer.clone(), v.scroll, v.area.clone())
    };
    // A surface's request to start at a strip (slice s88 Task 6b), taken
    // before this frame's hand scroll counts: a hand scroll wins, and the
    // report below goes out once, from this draw.
    let hand = view.update(cx, |v, _| std::mem::take(&mut v.hand));
    let mut led_to = None;
    if mixer.placement != MixerPlacement::Strip {
        let (p, doc) = (mixer.placement, mixer.doc);
        let asked = mixer.app.update(cx, |s, _| {
            s.store
                .with_document(doc, |d, _| d.take_mixer_scroll(p))
                .flatten()
        });
        if let Some(x) = asked
            && !hand
            && let Some(left) = mixer.read(cx, |m, _| column_left(m, x)).flatten()
        {
            scroll.0 = (left - PADDING).max(0.);
            led_to = Some(x);
        }
    }
    area.set(bounds);
    let size = (
        f64::from(f32::from(bounds.size.width)),
        f64::from(f32::from(bounds.size.height)),
    );
    let Some(g) = mixer.read(cx, |m, d| gather(m, d, &mixer, size, scroll, now)) else {
        return div().into_any_element();
    };
    // The core hears the first strip in view when it (or its place) changes.
    if mixer.placement != MixerPlacement::Strip {
        // A surface that asked for a hidden strip stays at it, though the
        // next strip shown stands there: it keeps every channel.
        let hidden = led_to.and_then(|x| {
            mixer
                .read(cx, |m, _| {
                    let at = m.strips().position(|s| s.id == x)?;
                    m.hides_strip(x, mixer.placement).then_some((x, at))
                })
                .flatten()
        });
        let first = view.update(cx, |v, _| {
            if led_to.is_some() {
                v.led = hidden.map(|h| (h, g.first_audio));
            }
            v.led = v.led.filter(|(_, stands)| *stands == g.first_audio);
            v.led.map(|(h, _)| h).or(g.first_audio)
        });
        if view.read(cx).reported != Some(first) {
            view.update(cx, |v, _| v.reported = Some(first));
            let (p, doc) = (mixer.placement, mixer.doc);
            mixer.app.update(cx, |s, _| {
                s.store.with_document(doc, |d, _| {
                    d.set_mixer_shown_at(p, first.map(|f| f.0), first.map_or(0, |f| f.1));
                })
            });
        }
    }
    // The chain of a dragged effect's track, as the document holds it now.
    let fx_chain = view
        .read(cx)
        .fx_drag
        .as_ref()
        .and_then(|f| mixer.read(cx, |_, d| committed_chain(d, f.lane)).flatten());
    let fx_settings = mixer.read(cx, |_, d| d.input_fx().settings()).flatten();
    let weak = view.downgrade();
    // The shown sequence, for the destination menu's owner.
    let shown_seq = mixer.read(cx, |_, d| d.selected_seq()).flatten();
    // Boxes of strips that went are dropped (an edit in one ends).
    view.update(cx, |v, cx| {
        v.scroll = g.scroll;
        v.room = g.room;
        let drawn_in = f64::from(f32::from(bounds.size.height));
        v.fits.push((g.grid.total + 2. * PADDING, drawn_in));
        if v.fits.len() > FITS_KEPT {
            v.fits.remove(0);
        }
        v.boxes.retain(|(key, _), _| g.keys.contains(key));
        v.drawn = g
            .strips
            .iter()
            .filter_map(|c| match c {
                ColumnParts::Audio(s) => Some(StripLook {
                    strip: s.id,
                    dimmed: s.dimmed,
                    selected: s.selected,
                    meter: s.meter,
                    legends: (s.drawn_name.clone(), s.drawn_kind.clone()),
                }),
                _ => None,
            })
            .collect();
        v.midi_drawn = g
            .strips
            .iter()
            .filter_map(|c| match c {
                ColumnParts::Midi(x) => x.id.map(|id| (id, x.activity)),
                _ => None,
            })
            .collect();
        v.vca_legends = g
            .strips
            .iter()
            .filter_map(|c| match c {
                ColumnParts::Vca(x) => Some((x.id, (x.drawn_name.clone(), x.drawn_kind.clone()))),
                _ => None,
            })
            .collect();
        v.midi_legends = g
            .strips
            .iter()
            .filter_map(|c| match c {
                ColumnParts::Midi(x) => {
                    x.id.map(|id| (id, (x.drawn_name.clone(), x.drawn_kind.clone())))
                }
                _ => None,
            })
            .collect();
        if v.menu
            .is_some_and(|(id, which)| !g.keys.contains(&which.column(id)))
        {
            v.menu = None;
            v.submenu.clear();
        }
        // An input or MIDI effect menu belongs to the track it opened on:
        // one left open when that hid (the strip stays for another track's
        // sake) would come back with it.
        // (A strip scrolled out of view is not among these.)
        let owner = v.menu.and_then(|(key, which)| {
            let fx = matches!(which, StripMenu::MidiFx | StripMenu::MidiFxSlot(_));
            g.strips.iter().find_map(|c| match c {
                ColumnParts::Audio(s) if which == StripMenu::Input && s.id == key => {
                    Some(s.input.as_ref().map(|i| i.lane.id))
                }
                ColumnParts::Audio(s) if fx => {
                    let section = s.midi_fx.as_ref().filter(|f| f.key == key);
                    section.map(|f| f.lane_id())
                }
                ColumnParts::Midi(x) if fx && x.midi_fx.key == key => Some(x.midi_fx.lane_id()),
                _ => None,
            })
        });
        if owner.is_some_and(|lane| lane != v.menu_lane) {
            v.menu = None;
            v.submenu.clear();
        }
        // The destination menu belongs to the track it opened on: once the
        // strip shows another track (or sequence), it closes.
        if let Some((key, StripMenu::MidiDest)) = v.menu {
            let owner = v.dest_rows.as_ref();
            let shows = g.strips.iter().any(|c| match c {
                ColumnParts::Midi(x) => {
                    x.midi_fx.key == key
                        && x.dest_menu.is_some()
                        && owner.is_some_and(|o| Some(o.lane) == x.lane && Some(o.seq) == shown_seq)
                }
                _ => false,
            });
            if !shows {
                v.menu = None;
                v.dest_rows = None;
                v.submenu.clear();
            }
        }
        // The column a press holds went (the left pane's focus moved): its
        // drag ends, released once, not left touching.
        if g.pressed.is_some_and(|k| !g.keys.contains(&k)) {
            let gone = v.mixer.clone();
            cx.defer(move |cx| gone.cancel_drags(cx));
        }
        // The strip of a dragged insert went: the drag ends.
        if v.insert_drag
            .is_some_and(|d| !g.keys.contains(&ColumnKey::Strip(d.strip)))
        {
            v.insert_drag = None;
        }
        // The strip of an open MIDI FX settings popover hid: the popover
        // closes, a slider still held in it as its release does; unsent
        // when an Undo or Redo hid it, or the steps to redo would go.
        if fx_settings.is_some_and(|s| {
            s.placement == v.mixer.placement
                && s.placement != MixerPlacement::Strip
                && !g.keys.contains(&StripMenu::MidiFx.column(s.strip))
        }) {
            v.fx_slider = None;
            v.fx_picker = None;
            let gone = v.mixer.clone();
            cx.defer(move |cx| {
                gone.with(cx, |_, d| {
                    // Still the same popover.
                    if d.input_fx().settings() == fx_settings {
                        if d.can_redo() {
                            d.midi_fx_drop_draft();
                        }
                        d.midi_fx_close_settings();
                    }
                });
            });
        }
        // A dragged effect's strip went, or its track's chain changed (an
        // Undo, the Co-Producer): the drag ends.
        // The shared strip may show another track under the same key.
        let shows_other = |d: &FxDrag| {
            let shown = g.strips.iter().find_map(|c| match c {
                ColumnParts::Midi(x) if x.midi_fx.key == d.key => Some(&x.midi_fx),
                ColumnParts::Audio(s) => s.midi_fx.as_ref().filter(|f| f.key == d.key),
                _ => None,
            });
            shown.is_some_and(|f| f.lane_id() != Some(d.lane))
        };
        if v.fx_drag.as_ref().is_some_and(|d| {
            !g.keys.contains(&StripMenu::MidiFx.column(d.key))
                || fx_chain.as_ref() != Some(&d.chain)
                || shows_other(d)
        }) {
            v.fx_drag = None;
        }
        // The mixer ended the rename (a pane change committed it, the
        // strip or VCA went): the field goes.
        let p = v.mixer.placement;
        let still = |t: RenameTarget| match t {
            RenameTarget::Strip(s) => g.renaming == Some((s, p)),
            RenameTarget::Vca(x) => g.renaming_vca == Some((x, p)),
        };
        if let Some(r) = &v.rename
            && !still(r.target)
        {
            let w = weak.clone();
            cx.defer(move |cx| {
                w.update(cx, |v, cx| v.end_rename(false, cx)).ok();
            });
        }
    });
    let mut strips = vec![];
    let mut parts = g.strips.into_iter().peekable();
    for index in 0..g.columns {
        // Every column takes its place in the tree, drawn or not, so a
        // strip's controls keep their IDs as the strips scroll.
        let mut strip_scope = area_scope.container();
        let Some(c) = parts.next_if(|c| c.index() == index) else {
            continue;
        };
        let place = Place {
            grid: &g.grid,
            banded: g.banded,
            divider_before: g.divider_before,
            scroll: (g.scroll.0 - g.shift, g.scroll.1),
        };
        strips.push(match c {
            ColumnParts::Audio(s) => strip(view, s, &place, &mut strip_scope, window, cx),
            ColumnParts::Vca(v) => {
                crate::vca_strip::vca_strip(view, v, &place, &mut strip_scope, window, cx)
            }
            ColumnParts::Midi(x) => {
                crate::midi_strip::midi_strip(view, x, &place, &mut strip_scope, window, cx)
            }
        });
    }
    let t = tokens();
    let divider = g.divider_before.map(|d| {
        div()
            .absolute()
            .left(px(
                (PADDING + StripGrid::divider_x(d) + g.shift - g.scroll.0) as f32,
            ))
            .top(px((PADDING - g.scroll.1) as f32))
            .w(px(1.))
            .h(px(g.grid.total as f32))
            .bg(t.separator)
    });
    div()
        .relative()
        .w(bounds.size.width)
        .h(bounds.size.height)
        .children(divider)
        .children(strips)
        .into_any_element()
}

/// The note when the mixer could not be read (`refused`; nothing while
/// a busy core is asked again).
fn unavailable(refused: bool, scope: &mut RegistryScope) -> AnyElement {
    let t = tokens();
    let mut note = div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .bg(rgb(t.surface_panel));
    if refused {
        note = note
            .child(icons::placeholder(scope, AppIcon::Mixer, t.text_secondary))
            .child(
                div()
                    .relative()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text_primary))
                    .child(UNAVAILABLE)
                    .child(scope.control("text", UNAVAILABLE, true)),
            )
            .child(
                div()
                    .relative()
                    .text_xs()
                    .text_color(rgb(t.text_secondary))
                    .child(UNAVAILABLE_NOTE)
                    .child(scope.control("text", UNAVAILABLE_NOTE, true)),
            );
    }
    note.into_any_element()
}

/// A part of a strip at (`x`, `y`) inside it, `w` × `h`.
pub(crate) fn at(x: f64, y: f64, w: f64, h: f64) -> gpui::Div {
    div()
        .absolute()
        .left(px(x as f32))
        .top(px(y as f32))
        .w(px(w as f32))
        .h(px(h as f32))
}

/// Where the columns go: the shared rows, the divider, the scroll.
pub(crate) struct Place<'a> {
    pub(crate) grid: &'a StripGrid,
    /// The grid's banded rows are taller by their bands' padding.
    pub(crate) banded: bool,
    pub(crate) divider_before: Option<usize>,
    pub(crate) scroll: (f64, f64),
}

impl Place<'_> {
    /// Row `k`'s content: its top and height, when a column has it. In a
    /// banded theme a banded row's content is inside its band's padding.
    pub(crate) fn row(&self, k: StripRowKind) -> (Option<f64>, Option<f64>) {
        let pad = if self.banded && band_of(k).is_some() {
            BAND_PADDING
        } else {
            0.
        };
        (
            self.grid.tops.get(&k).map(|y| y + pad),
            self.grid.rows.get(&k).map(|h| h - 2. * pad),
        )
    }

    /// Row `k`'s band, behind it the strip's full width and the row's
    /// whole height, when the theme is banded, the row has a band and the
    /// column `has` the row (Swift `StripBand`; a strip without sends has
    /// no sends band). It is dimmed with the strip.
    pub(crate) fn band(&self, k: StripRowKind, has: bool) -> Option<gpui::Div> {
        let shade = band_of(k).filter(|_| self.banded && has)?;
        let (y, h) = (*self.grid.tops.get(&k)?, *self.grid.rows.get(&k)?);
        let t = crate::appearance::current();
        let colour = match shade {
            BandShade::Dark => t.band.dark,
            BandShade::Light => t.band.light,
        };
        Some(at(0., y, StripLayout::WIDTH, h).bg(colors::paint(colour)))
    }

    /// Column `index`'s place in the scrolled area, empty.
    pub(crate) fn column(&self, index: usize) -> gpui::Div {
        let left = PADDING + StripGrid::x(index, self.divider_before) - self.scroll.0;
        let top = PADDING - self.scroll.1;
        div()
            .absolute()
            .left(px(left as f32))
            .top(px(top as f32))
            .w(px(StripLayout::WIDTH as f32))
            .h(px(self.grid.total as f32))
    }

    /// Column `index`'s panel, in the scrolled area.
    pub(crate) fn panel(&self, index: usize) -> gpui::Div {
        self.column(index).child(fill())
    }
}

/// A panel's fill, as large as its column.
fn fill() -> gpui::Div {
    let t = crate::appearance::current();
    div()
        .absolute()
        .size_full()
        .round_px(t.radius.m)
        .bg(panel_fill(t))
}

/// A panel's fill (Swift `StripPanel`): the theme's relief gradient from
/// `panelTop` to `panelBottom` where those aren't clear (Console), else
/// `surface.raised`. A solo-muted strip dims it with the rest of the
/// strip ([`SOLO_DIMMED`]).
pub fn panel_fill(t: &Theme) -> gpui::Background {
    let (top, bottom) = (t.relief.panel_top, t.relief.panel_bottom);
    if top.alpha > 0 || bottom.alpha > 0 {
        controls::relief::down(top, bottom)
    } else {
        colors::paint(t.surface.raised).into()
    }
}

/// A panel's edge, over every row and band: the accent when `selected`.
pub(crate) fn edge(selected: bool) -> gpui::Div {
    let t = tokens();
    let (edge, width) = if selected {
        (gpui::Hsla::from(rgb(t.accent)), 2.)
    } else {
        (gpui::Hsla::from(t.separator), 1.)
    };
    div()
        .absolute()
        .size_full()
        .round_px(crate::appearance::current().radius.m)
        .border(px(width))
        .border_color(edge)
}

/// Master's loudness: a line per reading. A click starts it afresh.
fn loudness(l: &Loudness, scope: &mut RegistryScope) -> AnyElement {
    let t = tokens();
    let mut lines = div().size_full().flex().flex_col().justify_between();
    for (i, (name, value)) in l.lines.iter().enumerate() {
        let over = l.over && i + 1 == l.lines.len();
        lines = lines.child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .text_size(px(10.))
                .line_height(px(14.))
                .whitespace_nowrap()
                .child(div().text_color(rgb(t.text_secondary)).child(*name))
                .child(
                    div()
                        .font_features(crate::legend::digits_features())
                        .text_color(rgb(if over { t.state_record } else { t.text_primary }))
                        .child(value.clone()),
                ),
        );
    }
    let face = div()
        .id("mixer-loudness")
        .relative()
        .size_full()
        .cursor_pointer()
        .child(lines)
        .child(scope.control_doing(
            "button",
            &l.label(),
            true,
            false,
            Some(Does::Command("mixer.reset_loudness")),
        ))
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(RunCommand::new("mixer.reset_loudness")), cx);
        });
    crate::sheet_host::with_help(face, LOUDNESS_HELP).into_any_element()
}

/// One strip, placed in the scrolled area.
fn strip(
    view: &Entity<MixerView>,
    s: StripParts,
    place: &Place<'_>,
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = tokens();
    let mixer = view.read(cx).mixer.clone();
    let g = place.grid;
    let side = StripLayout::SIDE_PADDING;
    let inner = StripLayout::inner();
    let row = |k: StripRowKind| place.row(k);
    // The panel, its bands and its rows; the edge goes over them, outside
    // the solo dimming.
    let mut out = div().absolute().size_full().child(fill());
    // The bands, behind the rows this strip has.
    for (k, has) in [
        (StripRowKind::Eq, true),
        (StripRowKind::Inserts, true),
        (StripRowKind::MidiFx, s.midi_fx.is_some()),
        (StripRowKind::Sends, s.sends.is_some()),
        (StripRowKind::Pan, s.pan.is_some()),
    ] {
        out = out.children(place.band(k, has));
    }
    // The header.
    if let (Some(y), Some(h)) = row(StripRowKind::Header) {
        out = out.child(header(view, &s, (side, y, inner, h), scope, window, cx));
    }
    // The instrument, the EQ, the inserts and the sends.
    if let (Some(part), (Some(y), Some(_))) = (&s.instrument, row(StripRowKind::Instrument)) {
        let el = match part {
            InstrumentPart::Plugin(x) => slot_holder(view, s.id, x, None, scope, window, cx),
            InstrumentPart::BuiltinSynth => builtin_synth_slot(view, s.id, scope, window, cx),
        };
        out = out.child(at(side, y, inner, RowHeights::SLOT).child(el));
    }
    if let (Some(part), (Some(y), Some(h))) = (&s.input, row(StripRowKind::Input)) {
        let el = input_row(view, s.id, part, scope, window, cx);
        out = out.child(at(side, y, inner, h.min(controls::menu_face::HEIGHT)).child(el));
    }
    if let (Some(y), Some(_)) = row(StripRowKind::Eq) {
        let el = eq_slot(view, &s, scope, window, cx);
        out = out.child(at(side, y, inner, RowHeights::EQ).child(el));
    }
    if let (Some(y), Some(h)) = row(StripRowKind::Inserts) {
        let el = inserts(view, &s, scope, window, cx);
        out = out.child(at(side, y, inner, h).child(el));
    }
    if let (Some(fx), (Some(y), Some(h))) = (&s.midi_fx, row(StripRowKind::MidiFx)) {
        let el = crate::midi_fx::section(fx, view, scope, window, cx);
        out = out.child(at(side, y, inner, h).child(el));
    }
    if let (Some(sends), (Some(y), Some(h))) = (&s.sends, row(StripRowKind::Sends)) {
        let el = sends_row(view, &s, sends, scope, window, cx);
        out = out.child(at(side, y, inner, h).child(el));
    }
    // The output menu.
    if let (Some((face, choices)), (Some(y), Some(h))) = (&s.output, row(StripRowKind::Output)) {
        let label = format!("Output of {}", s.name);
        let open = view.read(cx).menu == Some((s.id, StripMenu::Output));
        let w = view.downgrade();
        let id = s.id;
        let face_el = controls::menu_face(&label, face, None, true, scope, move |_, cx| {
            w.update(cx, |v, cx| v.toggle_menu(id, StripMenu::Output, cx))
                .ok();
        });
        let mut holder = at(side, y, inner, h.min(controls::menu_face::HEIGHT)).child(face_el);
        if open {
            let items = choices
                .iter()
                .map(|(title, bus)| {
                    let (mx, bus) = (mixer.clone(), *bus);
                    MenuEntry::item(title.clone(), move |_, cx| {
                        mx.with(cx, |m, d| m.set_output(d, id, bus));
                    })
                })
                .collect();
            holder = holder.children(popup(view, "mixer-output-menu", items, scope, window, cx));
        }
        out = out.child(holder);
    }
    // Master's loudness, where the others have an output and a pan.
    if let (Some(l), (Some(top), _), (Some(y), Some(h))) = (
        &s.loudness,
        row(StripRowKind::Output),
        row(StripRowKind::Pan),
    ) {
        out = out.child(at(side, top, inner, y + h - top).child(loudness(l, scope)));
    }
    // The pan.
    if let (Some((knob, text)), (Some(y), Some(h))) = (&s.pan, row(StripRowKind::Pan)) {
        let nb = view.update(cx, |v, cx| {
            v.number_box((ColumnKey::Strip(s.id), BoxKind::Pan), window, cx)
        });
        let knob_el = controls::knob(
            knob,
            KnobSize::Medium,
            t.knob(KnobFunction::Pan),
            0.5,
            scope,
            window,
            cx,
        );
        let box_el = controls::number_box(&nb, text.clone(), scope, cx);
        let target = Target::StripPan { strip: s.id };
        let menu = learn_popup(view, s.id, StripMenu::Pan, target, scope, window, cx);
        out = out.child(
            at(side, y, inner, h)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(knob_el)
                .child(box_el)
                .on_mouse_down(MouseButton::Right, learn_press(view, s.id, StripMenu::Pan))
                .children(menu),
        );
    }
    // The fader, its scale and the meter, centred.
    let throw = g.throw;
    let fader_el = controls::fader(&s.fader, throw, s.cap, scope, window, cx);
    let meter_el = controls::meter(s.meter, throw + 2. * StripLayout::METER_OVERHANG, window);
    let fader_target = Target::StripFader { strip: s.id };
    let fader_menu = learn_popup(
        view,
        s.id,
        StripMenu::Fader,
        fader_target,
        scope,
        window,
        cx,
    );
    out = out.child(
        at(side, g.fader_top, inner, throw + StripLayout::FADER_CAP)
            .flex()
            .flex_row()
            .justify_center()
            .items_start()
            .gap(px(4.))
            .child(div().flex_none().child(fader_el).on_mouse_down(
                MouseButton::Right,
                learn_press(view, s.id, StripMenu::Fader),
            ))
            .child(
                div()
                    .pt(px((fader::CAP.1 / 2. - StripLayout::METER_OVERHANG) as f32))
                    .child(meter_el),
            )
            .children(fader_menu),
    );
    // The level.
    let level_box = view.update(cx, |v, cx| {
        v.number_box((ColumnKey::Strip(s.id), BoxKind::Level), window, cx)
    });
    let level_el = controls::number_box(&level_box, s.level.clone(), scope, cx);
    out = out.child(
        at(side, g.level_top, inner, StripLayout::LEVEL_BOX)
            .flex()
            .justify_center()
            .child(div().flex_none().child(level_el).on_mouse_down(
                MouseButton::Right,
                learn_press(view, s.id, StripMenu::Fader),
            )),
    );
    // The VCA offset and mark, while the mixer has a VCA.
    if let Some(o) = &s.offset {
        out = out.child(
            at(side, g.offset_top, inner, g.offset)
                .child(vca_offset(view, s.id, &s.name, o, scope, window, cx)),
        );
    }
    // M S R I; master keeps the solo's place blank.
    let strip_id = s.id;
    let mut buttons = at(side, g.buttons_top, inner, StripLayout::TOGGLE_ROW)
        .flex()
        .flex_row()
        .justify_center()
        .gap(px(4.));
    let mute = controls::toggle(
        s.mute.clone(),
        scope,
        controls::toggle::toggle_mute(&mixer, strip_id),
    );
    let mute_target = Target::StripMute { strip: strip_id };
    buttons = buttons.child(learn_holder(
        view,
        strip_id,
        StripMenu::Mute,
        mute_target,
        mute,
        scope,
        window,
        cx,
    ));
    buttons = match &s.solo {
        Some(solo) => {
            let el = controls::toggle(
                solo.clone(),
                scope,
                controls::toggle::toggle_solo(&mixer, strip_id),
            );
            let target = Target::StripSolo { strip: strip_id };
            buttons.child(learn_holder(
                view,
                strip_id,
                StripMenu::Solo,
                target,
                el,
                scope,
                window,
                cx,
            ))
        }
        None => buttons.child(
            div()
                .flex_none()
                .w(px(controls::toggle::SIDE as f32))
                .h(px(controls::toggle::SIDE as f32)),
        ),
    };
    let (armed, monitored) = (mixer.clone(), mixer.clone());
    buttons = buttons
        .child(controls::toggle(s.arm.clone(), scope, move |_, cx| {
            armed.with(cx, |m, d| m.toggle_arm(d, strip_id));
        }))
        .child(controls::toggle(s.monitor.clone(), scope, move |_, cx| {
            monitored.with(cx, |m, d| m.cycle_monitor(d, strip_id));
        }));
    out = out.child(buttons);
    // The automation mode.
    let mode_label = format!("Automation of {}", s.name);
    let open = view.read(cx).menu == Some((s.id, StripMenu::Automation));
    let w = view.downgrade();
    let face = controls::menu_face(
        &mode_label,
        AutomationModes::title(s.mode),
        Some(t.automation(s.mode)),
        true,
        scope,
        move |_, cx| {
            w.update(cx, |v, cx| {
                v.toggle_menu(strip_id, StripMenu::Automation, cx)
            })
            .ok();
        },
    );
    let mut mode = at(side, g.mode_top, inner, StripLayout::MODE_MENU).child(face);
    if open {
        let items = AutomationModes::ALL
            .iter()
            .map(|&m| {
                let mx = mixer.clone();
                MenuEntry::item(AutomationModes::title(m), move |_, cx| {
                    mx.with(cx, |mm, d| mm.set_mode(d, strip_id, m));
                })
                .checked(m == s.mode)
            })
            .collect();
        mode = mode.children(popup(view, "mixer-mode-menu", items, scope, window, cx));
    }
    out = out.child(mode);
    // Silent because other strips solo: the whole strip is dimmed (Swift
    // dimmed the panel only, which Console's gradient hid and the light
    // themes hardly showed; Ruling 3).
    let out = if s.dimmed {
        out.opacity(SOLO_DIMMED)
    } else {
        out
    };
    place
        .column(s.index)
        .child(out)
        .child(edge(s.selected))
        .children(s.co_producer.then(|| crate::co_producer_badge::edge(scope)))
        .into_any_element()
}

/// A strip's VCA offset row (Swift `StripVcaOffset`): "VCA −3.0" while its
/// VCAs change what is heard, and the "VCA" mark, lit while a VCA mutes
/// or solos it. A click or a right-click on the mark opens its menu:
/// Remove from each VCA that holds the strip.
fn vca_offset(
    view: &Entity<MixerView>,
    strip: u64,
    name: &str,
    o: &OffsetParts,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = tokens();
    let mut row = div()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .type_size(type_scale().caption);
    if let Some(text) = &o.text {
        row = row.child(
            div()
                .relative()
                .whitespace_nowrap()
                .digits()
                .text_color(rgb(t.text_secondary))
                .child(text.clone())
                .child(scope.control("text", &VcaStripLabels::offset(text), true)),
        );
    }
    if let Some(lit) = o.mark {
        let (fill, legend) = if lit {
            (rgb(t.state_mute), t.legend_on(t.state_mute))
        } else {
            (rgb(t.surface_inset), rgb(t.text_disabled))
        };
        let open = |weak: WeakEntity<MixerView>| {
            move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                weak.update(cx, |v, cx| v.open_menu(strip, StripMenu::VcaMark, cx))
                    .ok();
            }
        };
        let menu = if view.read(cx).menu == Some((strip, StripMenu::VcaMark)) {
            let items = mixer_entries(view, cx, |mx, m, _| vca_mark_entries(mx, m, strip));
            popup(view, "mixer-vca-mark-menu", items, scope, window, cx)
        } else {
            vec![]
        };
        row = row.child(
            div()
                .relative()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, open(view.downgrade()))
                .on_mouse_down(MouseButton::Right, open(view.downgrade()))
                .px(px(2.))
                .rounded(px(t.radius))
                .bg(fill)
                // On the word alone: the menu below would inherit them.
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(legend)
                        .child(VcaStripLabels::MARK_TEXT),
                )
                .child(scope.control_with(
                    "text",
                    &VcaStripLabels::mark(name),
                    true,
                    Some(if lit { "on" } else { "off" }),
                    false,
                ))
                .child(scope.control("menu", &VcaStripLabels::menu(name), true))
                .children(menu),
        );
    }
    row.into_any_element()
}

/// The header: the colour bar, the name (or its rename field) and the
/// kind. A click on the name selects the strip (⌘ or ⇧ adds or removes
/// it); a double-click renames it.
fn header(
    view: &Entity<MixerView>,
    s: &StripParts,
    (x, y, w, h): (f64, f64, f64, f64),
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = tokens();
    let field = view
        .read(cx)
        .rename
        .as_ref()
        .filter(|r| r.target == RenameTarget::Strip(s.id))
        .map(|r| r.field.clone());
    let name: AnyElement = match field {
        Some(field) => {
            let text = field.read(cx).text().to_owned();
            let focused = field.focus_handle(cx).is_focused(window);
            div()
                .relative()
                .size_full()
                .child(field)
                .child(scope.control_with("textfield", NAME, true, Some(&text), focused))
                .into_any_element()
        }
        None => {
            let id = s.id;
            let weak: WeakEntity<MixerView> = view.downgrade();
            div()
                .id(gpui::ElementId::Name(
                    format!("mixer-strip-name:{id}").into(),
                ))
                .relative()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .legend_type(type_scale().body, Some(FontWeight::SEMIBOLD))
                .text_color(rgb(t.text_primary))
                .gap(px(2.))
                .child(s.drawn_name.clone())
                .child(scope.control("text", &s.name, true))
                .on_mouse_down(MouseButton::Right, {
                    let weak = weak.clone();
                    move |_, _, cx| {
                        weak.update(cx, |v, cx| v.open_strip_menu(id, cx)).ok();
                        cx.stop_propagation();
                    }
                })
                .on_click(move |e: &ClickEvent, window, cx| {
                    let Some(v) = weak.upgrade() else { return };
                    if e.click_count() >= 2 {
                        v.update(cx, |v, cx| v.begin_rename(id, window, cx));
                        return;
                    }
                    let mods = e.modifiers();
                    let adding = mods.secondary(cx) || mods.shift;
                    let mixer = v.read(cx).mixer.clone();
                    mixer.with(cx, |m, d| m.select(d, id, adding));
                })
                .into_any_element()
        }
    };
    let mut name_holder = at(0., NAME_TOP, w, NAME_HEIGHT).child(name);
    if view.read(cx).menu == Some((s.id, StripMenu::Strip)) {
        let weak = view.downgrade();
        let items = mixer_entries(view, cx, |mx, m, d| strip_entries(&weak, mx, m, d, s.id));
        name_holder =
            name_holder.children(popup(view, "mixer-strip-menu", items, scope, window, cx));
    }
    if let Some((strip, StripMenu::VcaPicker { remove })) = view.read(cx).menu
        && strip == s.id
    {
        let items = mixer_entries(view, cx, |_, m, d| {
            vca_entries(m, &m.selected_members(d), remove)
        });
        name_holder =
            name_holder.children(popup(view, "mixer-vca-picker", items, scope, window, cx));
    }
    let tag = s
        .group
        .as_ref()
        .map(|g| group_tag(view, s.id, g, w, scope, window, cx));
    at(x, y, w, h)
        // Show channel colour bars (Swift `appearancePreferences.colourBars`).
        .children(crate::appearance::colour_bars().then(|| {
            at(0., 0., w, StripLayout::COLOUR_BAR)
                .rounded(px(t.radius))
                .bg(s.bar)
        }))
        .child(name_holder)
        .children(tag)
        .child(
            at(0., KIND_TOP, w, KIND_HEIGHT)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .legend_type(type_scale().caption, None)
                .text_color(rgb(t.text_secondary))
                .gap(px(4.))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(s.drawn_kind.clone()),
                )
                .children(
                    s.co_producer
                        .then(|| crate::co_producer_badge::label(scope)),
                )
                .child(scope.control("text", &s.kind_label, true)),
        )
        .into_any_element()
}

/// A grouped strip's group tag under its kind (Swift `StripGroupTag`):
/// the group's colour and name, `menu` "Group <name>"; its menu holds Link
/// Mutes and Link Solos (checked while on), Remove from Group (this
/// strip) and Ungroup.
fn group_tag(
    view: &Entity<MixerView>,
    strip: u64,
    g: &GroupTag,
    w: f64,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let label = VcaStripLabels::group(&g.name);
    let opening = view.downgrade();
    let face = controls::legend_menu_face(
        &label,
        &g.name,
        Some(g.colour),
        true,
        scope,
        move |_, cx| {
            opening
                .update(cx, |v, cx| v.toggle_menu(strip, StripMenu::GroupTag, cx))
                .ok();
        },
    );
    let top = RowHeights::HEADER + RowHeights::PART_GAP;
    let mut holder = at(0., top, w, RowHeights::GROUP_TAG)
        .id(gpui::ElementId::Name(
            format!("mixer-group-tag:{strip}").into(),
        ))
        .child(face);
    if view.read(cx).menu == Some((strip, StripMenu::GroupTag)) {
        let mixer = view.read(cx).mixer.clone();
        let (group, mute, solo) = (g.id, g.link_mute, g.link_solo);
        let (a, b, c, e) = (mixer.clone(), mixer.clone(), mixer.clone(), mixer);
        let items = vec![
            MenuEntry::item(GroupLabels::LINK_MUTES, move |_, cx| {
                a.with(cx, |m, d| m.set_group_links(d, group, Some(!mute), None));
            })
            .checked(mute),
            MenuEntry::item(GroupLabels::LINK_SOLOS, move |_, cx| {
                b.with(cx, |m, d| m.set_group_links(d, group, None, Some(!solo)));
            })
            .checked(solo),
            MenuEntry::Separator,
            MenuEntry::item(GroupLabels::REMOVE, move |_, cx| {
                c.with(cx, |m, d| m.remove_from_group(d, group, &[strip]));
            }),
            MenuEntry::item(GroupLabels::UNGROUP, move |_, cx| {
                e.with(cx, |m, d| m.delete_group(d, group));
            }),
        ];
        holder = holder.children(popup(view, "mixer-group-menu", items, scope, window, cx));
    }
    holder.into_any_element()
}

/// A pick of the left strip's destination menu for track `lane` of `seq`,
/// judged against the track's destination as it is now (not as the menu
/// was read): a pick of the current one edits nothing (Swift
/// `MidiStrip.swift:236`). Answers whether it edited.
pub fn pick_destination(d: &mut DocumentModel, seq: u64, lane: u64, pick: &RoutingPick) -> bool {
    // The sequence the pick edits, read now: the shown one's tracks may
    // be another sequence's.
    let current = d
        .session()
        .lanes(seq)
        .ok()
        .and_then(|ls| ls.into_iter().find(|l| l.id == lane))
        .map(|l| l.midi_dest);
    if matches!(pick, RoutingPick::Dest(x) if current == Some(*x)) {
        return false;
    }
    track_routing::pick(d, seq, lane, pick)
}

/// The left strip's open destination menu under its name (`key` is the
/// strip's, `lane` the track it shows): the rows read as it opened; a
/// pick closes it, then edits the track and sequence it opened on, and the
/// checked row (the track's own) edits nothing (Swift
/// `MidiStrip.swift:236`). Nothing while it is not open for `lane`.
pub(crate) fn dest_popup(
    view: &Entity<MixerView>,
    key: u64,
    lane: Option<u64>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> Vec<AnyElement> {
    let v = view.read(cx);
    let open = match (&v.dest_rows, v.menu) {
        (Some(o), Some((k, StripMenu::MidiDest))) if k == key && Some(o.lane) == lane => o.clone(),
        _ => return vec![],
    };
    let mixer = v.mixer.clone();
    let closing = view.downgrade();
    let close: crate::input_picker::Close = Rc::new(move |_, cx| {
        closing.update(cx, |v, cx| v.close_menu(cx)).ok();
    });
    let (seq, lane) = (open.seq, open.lane);
    let choose = Rc::new(move |pick: &RoutingPick, _: &mut Window, cx: &mut App| {
        mixer.with(cx, |_, d| pick_destination(d, seq, lane, pick));
    });
    crate::routing_picker::rows_popup("mixer-dest-menu", &open.rows, scope, window, close, choose)
}

/// A strip section's small heading (Swift `StripHeading`; not in the
/// tree, as Swift hides it from VoiceOver).
fn heading(text: &str) -> gpui::Div {
    heading_lit(text, false)
}

/// A heading as the current theme draws it (Swift `stripHeading`).
pub fn heading_text(text: &str) -> String {
    crate::appearance::current().heading(text)
}

/// [`heading`], in the accent while `lit` (Swift `StripHeading(lit:)`).
pub(crate) fn heading_lit(text: &str, lit: bool) -> gpui::Div {
    let t = tokens();
    div()
        .h(px(RowHeights::HEADING as f32))
        .flex()
        .items_center()
        .type_size(type_scale().caption)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if lit { t.accent } else { t.text_secondary }))
        .child(heading_text(text))
}

/// A slot row's face (Swift `SlotView`): its dot, then the plugin's name
/// (struck through while bypassed, dimmed while it passes audio through).
fn slot_face(dot: Rgba, name: &str, bypass: bool, dim: bool) -> gpui::Div {
    let t = tokens();
    let mut text = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .type_size(type_scale().caption)
        .text_color(rgb(if dim {
            t.text_secondary
        } else {
            t.text_primary
        }))
        .child(name.to_owned());
    if bypass {
        text = text.line_through();
    }
    div()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .px(px(4.))
        .rounded(px(t.radius))
        .bg(rgb(t.surface_inset))
        .border_1()
        .border_color(t.separator)
        .child(div().flex_none().size(px(6.)).rounded_full().bg(dot))
        .child(text)
}

/// A right-click opens `strip`'s menu `which` (a control's MIDI Learn).
fn learn_press(
    view: &Entity<MixerView>,
    strip: u64,
    which: StripMenu,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let menu = view.downgrade();
    move |_, _, cx| {
        menu.update(cx, |v, cx| v.open_menu(strip, which, cx)).ok();
        cx.stop_propagation();
    }
}

/// `strip`'s menu `which`, while open: one item, MIDI Learn for `target`
/// (Swift `LearnItem`, `S/MixerView.swift:344-351`).
fn learn_popup(
    view: &Entity<MixerView>,
    strip: u64,
    which: StripMenu,
    target: Target,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> Vec<AnyElement> {
    if view.read(cx).menu != Some((strip, which)) {
        return vec![];
    }
    let mixer = view.read(cx).mixer.clone();
    let items = vec![learn_entry(&mixer, target)];
    popup(view, "mixer-learn-menu", items, scope, window, cx)
}

/// `el` (M or S) with its MIDI Learn menu on a right-click.
#[allow(clippy::too_many_arguments)]
fn learn_holder(
    view: &Entity<MixerView>,
    strip: u64,
    which: StripMenu,
    target: Target,
    el: AnyElement,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let menu = learn_popup(view, strip, which, target, scope, window, cx);
    div()
        .relative()
        .flex_none()
        .child(el)
        .on_mouse_down(MouseButton::Right, learn_press(view, strip, which))
        .children(menu)
        .into_any_element()
}

/// "MIDI Learn" for `target`: the next control moved drives it.
fn learn_entry(mixer: &MixerRef, target: Target) -> MenuEntry {
    let mx = mixer.clone();
    MenuEntry::item(crate::learn_banner::MIDI_LEARN, move |_, cx| {
        mx.with(cx, |_, d| d.learn_target(target));
    })
}

/// The open menu `which` of `strip`, if it is this one: its entries.
fn open_entries(
    view: &Entity<MixerView>,
    strip: u64,
    which: StripMenu,
    cx: &App,
    f: impl FnOnce(&MixerRef, &MixerModel, &DocumentModel) -> Vec<MenuEntry>,
) -> Option<Vec<MenuEntry>> {
    (view.read(cx).menu == Some((strip, which))).then(|| mixer_entries(view, cx, f))
}

/// A slot of `strip` (the instrument's, or insert `place` of `count`):
/// `button` in the tree, its label the plugin ("<plugin>, instrument" for
/// an instrument). A right-click opens its menu; a double-click opens its
/// plug-in window (an insert's arms no drag); an insert's single press is
/// pressed to be dragged. An instrument strip's own slot's single click
/// opens the instrument menu at the pointer (its second press, a
/// double-click, goes to the menu's backdrop, which opens the window).
fn slot_holder(
    view: &Entity<MixerView>,
    strip: u64,
    x: &SlotPart,
    insert: Option<(usize, usize)>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let slot = x.id;
    let menu = view.downgrade();
    let mut el = div()
        .id(gpui::ElementId::Name(format!("mixer-slot:{slot}").into()))
        .relative()
        .size_full()
        .child(slot_face(x.dot, &x.name, x.bypass, x.dim))
        .child(scope.control_with("button", &x.label, true, Some(&x.help), false))
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            menu.update(cx, |v, cx| v.open_menu(strip, StripMenu::Slot(slot), cx))
                .ok();
            cx.stop_propagation();
        });
    let doc = view.read(cx).mixer.doc;
    let pressed = view.downgrade();
    el = el.on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
        if e.click_count >= 2 {
            // The window, not a drag: the first click's up ended its press.
            pressed.update(cx, |v, _| v.insert_drag = None).ok();
            plugin_windows::show_later(doc, Subject::Plugin(slot), cx);
            cx.stop_propagation();
        } else if let Some((place, count)) = insert {
            pressed
                .update(cx, |v, _| {
                    v.press_insert(strip, slot, place, count, e.position.y)
                })
                .ok();
            cx.stop_propagation();
        } else {
            pressed
                .update(cx, |v, cx| v.open_instrument_menu(strip, e.position, cx))
                .ok();
            cx.stop_propagation();
        }
    });
    let el = crate::sheet_host::with_help(el, x.help.clone());
    let mut holder = div().relative().size_full().child(el);
    let weak = view.downgrade();
    if let Some(items) = open_entries(view, strip, StripMenu::Slot(slot), cx, |mx, m, _| {
        slot_entries(&weak, mx, m, slot)
    }) {
        holder = holder.children(popup(view, "mixer-slot-menu", items, scope, window, cx));
    }
    if insert.is_none() {
        holder = holder.children(instrument_menu(view, strip, scope, window, cx));
    }
    holder.into_any_element()
}

/// `strip`'s instrument menu, if it is the open menu: its backdrop and
/// list at the pointer.
fn instrument_menu(
    view: &Entity<MixerView>,
    strip: u64,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> Vec<AnyElement> {
    let v = view.read(cx);
    if v.menu != Some((strip, StripMenu::Instrument)) {
        return vec![];
    }
    let Some(pm) = v.pointer_menu.as_ref() else {
        return vec![];
    };
    // A format switched off while the menu is open goes from it.
    let plugins = &v.mixer.app.read(cx).plugins;
    let mut menu = pm.menu.clone();
    menu.folders.retain(|f| plugins.format_on(f.format));
    let items = instrument_entries(&v.mixer, strip, &menu, pm.slot);
    let at = pm.at;
    popup_at(
        view,
        "mixer-instrument-menu",
        items,
        Some(at),
        scope,
        window,
        cx,
    )
}

/// The instrument menu's entries: Open Editor, a separator, then a
/// submenu per format, with one per maker in it (the loaded plug-in
/// checked), or the disabled "No Plugin Instruments". A pick replaces the
/// strip's instrument and opens the new slot's plug-in window
/// (`S/MixerView.swift:379`).
fn instrument_entries(
    mixer: &MixerRef,
    strip: u64,
    menu: &InstrumentMenu,
    slot: Option<u64>,
) -> Vec<MenuEntry> {
    let doc = mixer.doc;
    menu.items()
        .into_iter()
        .map(|item| match item {
            InstrumentMenuItem::OpenEditor { enabled } => {
                MenuEntry::item(item.title(), move |_, cx| {
                    if let Some(slot) = slot {
                        plugin_windows::show_later(doc, Subject::Plugin(slot), cx);
                    }
                })
                .enabled(enabled && slot.is_some())
            }
            InstrumentMenuItem::Separator => MenuEntry::Separator,
            InstrumentMenuItem::NoInstruments => {
                MenuEntry::item(item.title(), |_, _| {}).enabled(false)
            }
            InstrumentMenuItem::Folder(ref folder) => {
                let makers = folder
                    .makers
                    .iter()
                    .map(|maker| {
                        let choices = maker.choices.iter();
                        let choices = choices.map(|c| instrument_choice(mixer, strip, c));
                        MenuEntry::submenu(maker.vendor.clone(), true, choices.collect())
                    })
                    .collect();
                MenuEntry::submenu(item.title(), true, makers)
            }
        })
        .collect()
}

/// One plug-in of `strip`'s instrument menu.
fn instrument_choice(mixer: &MixerRef, strip: u64, c: &InstrumentChoice) -> MenuEntry {
    let (mx, plugin) = (mixer.clone(), c.plugin.clone());
    let doc = mixer.doc;
    MenuEntry::item(c.plugin.name.clone(), move |_, cx| {
        let slot = mx
            .with(cx, |m, d| {
                let s = m.strip(strip)?.clone();
                m.pick_instrument(d, &plugin, &s)
            })
            .flatten();
        if let Some(slot) = slot {
            plugin_windows::show_later(doc, Subject::Plugin(slot), cx);
        }
    })
    .checked(c.checked)
}

/// The Built-in Synth's slot (Swift `BuiltinSynthSlotView`): a click
/// opens the instrument menu at the pointer; a double-click opens the
/// sound window of the Built-in Synth the focused track plays (else the
/// first).
fn builtin_synth_slot(
    view: &Entity<MixerView>,
    strip: u64,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = tokens();
    let mixer = view.read(cx).mixer.clone();
    let menu = view.downgrade();
    let face = div()
        .id(gpui::ElementId::Name(
            format!("mixer-builtin-synth:{strip}").into(),
        ))
        .relative()
        .size_full()
        .child(slot_face(
            rgb(t.state_play),
            SlotLabels::BUILTIN_SYNTH,
            false,
            false,
        ))
        .child(scope.control("button", SlotLabels::BUILTIN_SYNTH_LABEL, true))
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            if e.click_count < 2 {
                menu.update(cx, |v, cx| v.open_instrument_menu(strip, e.position, cx))
                    .ok();
                cx.stop_propagation();
                return;
            }
            let dest = mixer
                .read(cx, |m, d| {
                    let focus = d.focus_lanes().first().and_then(|l| l.midi_dest);
                    builtin_synth_destination(m.destinations(), focus)
                })
                .flatten();
            if let Some(dest) = dest {
                plugin_windows::show_later(mixer.doc, Subject::BuiltinSynth(dest), cx);
            }
            cx.stop_propagation();
        });
    let face = crate::sheet_host::with_help(face, SlotLabels::BUILTIN_SYNTH_HELP);
    div()
        .relative()
        .size_full()
        .child(face)
        .children(instrument_menu(view, strip, scope, window, cx))
        .into_any_element()
}

/// What an add face shows and opens.
struct AddFace<'a> {
    text: &'a str,
    label: &'a str,
    value: Option<&'a str>,
    help: &'a str,
    target: BrowserTarget,
}

/// A dashed add face (Swift `StripAddFace`: "EQ ＋", the inserts' "+"): a
/// click opens the effect browser for its target under it, or closes it.
fn add_face(
    view: &Entity<MixerView>,
    f: AddFace<'_>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = tokens();
    let target = f.target;
    let weak = view.downgrade();
    let face = div()
        .id(gpui::ElementId::Name(
            format!("mixer-add:{target:?}").into(),
        ))
        .relative()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(t.radius))
        .border_1()
        .border_dashed()
        .border_color(t.separator)
        .cursor_pointer()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(t.text_secondary))
        .child(f.text.to_owned())
        .child(scope.control_with("button", f.label, true, f.value, false))
        .on_click(move |_, window, cx| {
            weak.update(cx, |v, cx| v.toggle_browser(target, window, cx))
                .ok();
            cx.stop_propagation();
        });
    let face = crate::sheet_host::with_help(face, f.help.to_owned());
    div()
        .relative()
        .size_full()
        .child(face)
        .children(browser_popover(view, target, scope, window, cx))
        .into_any_element()
}

/// The plug-in browser, if it is open here for `target`: hung under the
/// element it is a child of (its opener, whose bounds it records).
pub(crate) fn browser_popover(
    view: &Entity<MixerView>,
    target: BrowserTarget,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> Vec<AnyElement> {
    let v = view.read(cx);
    let Some(b) = v.browser.as_ref().filter(|b| b.target == target) else {
        return vec![];
    };
    let p = v.mixer.placement;
    let (picking, outside) = (view.downgrade(), view.downgrade());
    let on_pick: plugin_browser::OnPick = Rc::new(move |plugin, _, cx| {
        picking.update(cx, |v, cx| v.pick_browser(plugin, cx)).ok();
    });
    let on_outside: plugin_browser::OnOutside = Rc::new(move |e, _, cx| {
        outside
            .update(cx, |v, cx| v.press_outside_browser(e.position, cx))
            .ok();
    });
    let panel = v
        .mixer
        .read(cx, |m, _| {
            let shown = m.shows_browser(p) && m.browser_target() == Some(target);
            let model = m.browser().filter(|_| shown)?;
            Some(plugin_browser::view(
                plugin_browser::Fit::Popover,
                model,
                &b.field,
                on_pick,
                on_outside,
                scope,
                window,
                cx,
            ))
        })
        .flatten();
    let Some(panel) = panel else {
        return vec![];
    };
    let opener = v.browser_opener.clone();
    vec![
        canvas(move |b, _, _| opener.set(Some(b)), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        plugin_browser::hang_below(panel),
    ]
}

/// The EQ slot (Swift `EqSlotView`): empty, "EQ ＋" (`EQ of <strip>`,
/// value `empty`), whose click opens the effect browser for the EQ;
/// loaded, a `group` `EQ of <strip>` valued with its plugin: the dot, the
/// name and the bypass button. A click on it (not its bypass) opens its
/// plug-in window; a right-click opens its menu, whose "Replace…" opens
/// the browser for the EQ under it.
fn eq_slot(
    view: &Entity<MixerView>,
    s: &StripParts,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let label = SlotLabels::eq(&s.name);
    let target = BrowserTarget::Eq { strip: s.id };
    let Some(eq) = &s.eq else {
        let face = AddFace {
            text: SlotLabels::EQ_ADD_FACE,
            label: &label,
            value: Some(SlotLabels::EQ_EMPTY),
            help: SlotLabels::EQ_ADD_HELP,
            target,
        };
        return add_face(view, face, scope, window, cx);
    };
    let t = tokens();
    let (strip, slot) = (s.id, eq.id);
    let mut group = scope.container();
    let bypassing = view.read(cx).mixer.clone();
    let bypass_label = SlotLabels::eq_bypass(&s.name, eq.bypass);
    let bypass = div()
        .id(gpui::ElementId::Name(
            format!("mixer-eq-bypass:{slot}").into(),
        ))
        .relative()
        .flex_none()
        .w(px(controls::toggle::SIDE as f32))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(rgb(if eq.bypass {
            t.text_disabled
        } else {
            t.state_play
        }))
        .child(icons::icon(&group, AppIcon::Eq, icons::SIZE))
        .child(group.control("button", &bypass_label, true))
        .on_click(move |_, _, cx| {
            bypassing.with(cx, |m, d| m.toggle_bypass(d, slot));
            cx.stop_propagation();
        });
    let doc = view.read(cx).mixer.doc;
    let menu = view.downgrade();
    let mut holder = div()
        .relative()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .rounded(px(t.radius))
        .bg(rgb(t.surface_inset))
        .child(crate::sheet_host::with_help(
            div()
                .id(gpui::ElementId::Name(
                    format!("mixer-eq-face:{slot}").into(),
                ))
                .flex_1()
                .min_w_0()
                .h(px(RowHeights::SLOT as f32))
                .child(slot_face(eq.dot, &eq.name, eq.bypass, eq.dim).border_0())
                .on_click(move |_, _, cx| {
                    plugin_windows::show_later(doc, Subject::Plugin(slot), cx);
                }),
            eq.help.clone(),
        ))
        .child(bypass)
        .child(scope.control_with("group", &label, true, Some(&eq.name), false))
        .id(gpui::ElementId::Name(format!("mixer-eq:{strip}").into()))
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            menu.update(cx, |v, cx| v.open_menu(strip, StripMenu::Slot(slot), cx))
                .ok();
            cx.stop_propagation();
        });
    let weak = view.downgrade();
    if let Some(items) = open_entries(view, strip, StripMenu::Slot(slot), cx, |mx, m, _| {
        slot_entries(&weak, mx, m, slot)
    }) {
        holder = holder.children(popup(view, "mixer-slot-menu", items, scope, window, cx));
    }
    holder
        .children(browser_popover(view, target, scope, window, cx))
        .into_any_element()
}

/// The inserts (Swift `StripInserts`): the heading, each slot (dragged
/// to reorder: the place it would drop at is marked; dropped on "+" it
/// goes last), then "+", whose click opens the effect browser for the
/// end of the chain.
fn inserts(
    view: &Entity<MixerView>,
    s: &StripParts,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let gap = RowHeights::PART_GAP;
    let count = s.inserts.len();
    let drop = view
        .read(cx)
        .insert_drag
        .filter(|d| d.strip == s.id)
        .and_then(|d| d.over.map(|to| (d.from, to)));
    let mut out = div()
        .relative()
        .size_full()
        .child(heading(SlotLabels::INSERTS));
    let top = |i: usize| RowHeights::HEADING + gap + i as f64 * (RowHeights::SLOT + gap);
    for (i, x) in s.inserts.iter().enumerate() {
        let el = slot_holder(view, s.id, x, Some((i, count)), scope, window, cx);
        out = out.child(at(0., top(i), StripLayout::inner(), RowHeights::SLOT).child(el));
    }
    if let Some((from, to)) = drop.filter(|(from, to)| from != to) {
        out = out.child(drop_mark(from, to, top));
    }
    let label = SlotLabels::add_effect(&s.name);
    let face = AddFace {
        text: SlotLabels::ADD_FACE,
        label: &label,
        value: None,
        help: SlotLabels::ADD_HELP,
        target: BrowserTarget::Insert { strip: s.id },
    };
    out.child(
        at(0., top(count), StripLayout::inner(), RowHeights::ADD)
            .child(add_face(view, face, scope, window, cx)),
    )
    .into_any_element()
}

/// The sends (Swift `SendKnobRow`, `SendKnob`): the heading; each send's
/// bus (struck through while off) and PRE chip over its small knob and
/// level box, a right-click opening its menu; then the "Send" menu and,
/// while the strip has no sends, New Bus's plus.
fn sends_row(
    view: &Entity<MixerView>,
    s: &StripParts,
    sends: &[SendPart],
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = tokens();
    let mixer = view.read(cx).mixer.clone();
    let gap = RowHeights::PART_GAP;
    let inner = StripLayout::inner();
    let strip = s.id;
    let mut out = div()
        .relative()
        .size_full()
        .child(heading(SendLabels::HEADING));
    let top = |i: usize| RowHeights::HEADING + gap + i as f64 * (RowHeights::SEND + gap);
    for send in sends {
        let i = send.index;
        let mut name = div()
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .type_size(type_scale().caption)
            .text_color(rgb(if send.enabled {
                t.text_primary
            } else {
                t.text_disabled
            }))
            .child(send.name.clone())
            .child(scope.control("text", &send.name, true));
        if !send.enabled {
            name = name.line_through();
        }
        let chip = send.pre_fader.then(|| {
            div()
                .relative()
                .flex_none()
                .px(px(4.))
                .rounded(px(t.radius))
                .bg(rgb(t.control_send))
                .type_size(type_scale().caption)
                .font_weight(FontWeight::BOLD)
                .text_color(t.legend_on(t.control_send))
                .child(SendLabels::PRE_CHIP)
                .child(scope.control("text", SendLabels::PRE_CHIP, true))
        });
        let line = div()
            .h(px(RowHeights::SEND_NAME as f32))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(name)
            .children(chip);
        let nb = view.update(cx, |v, cx| {
            v.number_box((ColumnKey::Strip(strip), BoxKind::Send(i)), window, cx)
        });
        let knob = controls::knob(
            &send.knob,
            KnobSize::Small,
            t.knob(KnobFunction::Send),
            0.,
            scope,
            window,
            cx,
        );
        let level = controls::number_box(&nb, send.level.clone(), scope, cx);
        let knobs = div()
            .h(px(RowHeights::SEND_KNOB as f32))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .opacity(if send.enabled { 1. } else { 0.45 })
                    .child(knob),
            )
            .child(level);
        let menu = view.downgrade();
        let mut block = at(0., top(i), inner, RowHeights::SEND)
            .id(gpui::ElementId::Name(
                format!("mixer-send:{strip}:{i}").into(),
            ))
            .flex()
            .flex_col()
            .gap(px(gap as f32))
            .child(line)
            .child(knobs)
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                menu.update(cx, |v, cx| v.open_menu(strip, StripMenu::Send(i), cx))
                    .ok();
                cx.stop_propagation();
            });
        if view.read(cx).menu == Some((strip, StripMenu::Send(i))) {
            let items = send_entries(&mixer, strip, send);
            block = block.children(popup(view, "mixer-send-menu", items, scope, window, cx));
        }
        out = out.child(block);
    }
    // The Send menu and, with no sends yet, the plus.
    let label = SendLabels::add_menu(&s.name);
    let w = view.downgrade();
    let face = controls::menu_face(
        &label,
        SendLabels::MENU_TEXT,
        None,
        true,
        scope,
        move |_, cx| {
            w.update(cx, |v, cx| v.toggle_menu(strip, StripMenu::AddSend, cx))
                .ok();
        },
    );
    let mut menu = div().relative().flex_1().min_w_0().child(face);
    if let Some(items) = open_entries(view, strip, StripMenu::AddSend, cx, |mx, m, _| {
        add_send_entries(mx, m, strip)
    }) {
        menu = menu.children(popup(view, "mixer-send-add-menu", items, scope, window, cx));
    }
    let plus = sends.is_empty().then(|| {
        let mx = mixer.clone();
        div()
            .id(gpui::ElementId::Name(
                format!("mixer-new-bus:{strip}").into(),
            ))
            .relative()
            .flex_none()
            .size(px(RowHeights::ADD as f32))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rgb(t.text_secondary))
            .child(icons::icon(scope, AppIcon::AddBus, icons::SIZE))
            .child(scope.control("button", &SendLabels::new_bus_plus(&s.name), true))
            .on_click(move |_, _, cx| {
                mx.with(cx, |m, d| m.new_bus(d, strip));
            })
    });
    out.child(
        at(0., top(sends.len()), inner, RowHeights::ADD)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(menu)
            .children(plus),
    )
    .into_any_element()
}

/// A strip's input row (Swift `StripInputView`): the picker, its face
/// the input (led by the track's name when the path is shared), then the
/// monitor button. The picker reads the sources again as it opens.
fn input_row(
    view: &Entity<MixerView>,
    strip: u64,
    part: &InputParts,
    scope: &mut RegistryScope,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let mixer = view.read(cx).mixer.clone();
    let lane = part.lane.id;
    let open = view.read(cx).menu == Some((strip, StripMenu::Input));
    let label = format!("Input of {}", part.lane.name);
    let w = view.downgrade();
    let refresh = mixer.clone();
    let face = controls::menu_face(&label, &part.title, None, true, scope, move |_, cx| {
        let opening = w
            .update(cx, |v, cx| {
                v.toggle_menu(strip, StripMenu::Input, cx);
                v.menu_lane = Some(lane);
                v.menu.is_some()
            })
            .unwrap_or(false);
        if opening {
            let doc = refresh.doc;
            refresh.app.update(cx, |s, cx| {
                s.store.refresh_inputs(doc);
                cx.notify();
            });
        }
    });
    let mut picker = crate::sheet_host::with_help(
        div()
            .id(("strip-input", strip))
            .relative()
            .flex_1()
            .min_w_0()
            .child(face),
        part.help.clone(),
    );
    if open {
        let rows = mixer
            .read(cx, |_, d| {
                d.lanes()
                    .iter()
                    .find(|l| l.id == lane)
                    .map(|l| input_picker::rows(d.inputs().input_menu(l), l.input.as_ref()))
            })
            .flatten()
            .unwrap_or_default();
        let closing = view.downgrade();
        let close: input_picker::Close = Rc::new(move |_, cx| {
            closing.update(cx, |v, cx| v.close_menu(cx)).ok();
        });
        let chooser = mixer.clone();
        let choose: input_picker::Choose = Rc::new(move |p: input_picker::Picked, _, cx| {
            let doc = chooser.doc;
            chooser.app.update(cx, |s, cx| {
                s.store.with_document(doc, |d, _| match p {
                    input_picker::Picked::Input(c) => {
                        if let Some(l) = d.lanes().iter().find(|l| l.id == lane).cloned() {
                            d.choose_input(&c, &l);
                        }
                    }
                    // README 251: the strip's input picker has the MPE
                    // Input sections too, over the track's setting now.
                    input_picker::Picked::Mpe(c) => {
                        if let Some(seq) = d.selected_seq() {
                            vizdaw_app::track_routing::mpe::choose_mpe_input(d, seq, lane, &c);
                        }
                    }
                });
                cx.notify();
            });
        });
        picker = picker.children(input_picker::popup(
            "strip-input-picker",
            rows,
            scope,
            window,
            close,
            choose,
        ));
    }
    let cycler = mixer.clone();
    let monitor = crate::sheet_host::with_help(
        div()
            .id(("strip-input-monitor", strip))
            .flex_none()
            .child(controls::icon_toggle(
                part.monitor.clone(),
                AppIcon::of_monitor(part.lane.monitor),
                scope,
                move |_, cx| {
                    let doc = cycler.doc;
                    cycler.app.update(cx, |s, cx| {
                        s.store.with_document(doc, |d, _| {
                            if let Some(l) = d.lanes().iter().find(|l| l.id == lane).cloned() {
                                d.cycle_lane_monitor(&l);
                            }
                        });
                        cx.notify();
                    });
                },
            )),
        part.monitor_help,
    );
    div()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .child(picker)
        .child(monitor)
        .into_any_element()
}

/// What a menu item does when picked (the menu has closed).
pub(crate) type Pick = Box<dyn Fn(&mut Window, &mut App)>;

/// One row of a strip menu.
pub(crate) enum MenuEntry {
    Item {
        title: String,
        /// The current one (checked).
        checked: bool,
        enabled: bool,
        /// A colour swatch before the title (Colour ▸).
        swatch: Option<Rgba>,
        /// A picture before the title.
        icon: Option<AppIcon>,
        /// The registered command its pick runs, when it runs one.
        command: Option<&'static str>,
        pick: Pick,
    },
    Separator,
    /// A submenu, opened by a click or the pointer over it.
    Submenu {
        title: String,
        enabled: bool,
        items: Vec<MenuEntry>,
    },
}

impl MenuEntry {
    pub(crate) fn item(
        title: impl Into<String>,
        pick: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        MenuEntry::Item {
            title: title.into(),
            checked: false,
            enabled: true,
            swatch: None,
            icon: None,
            command: None,
            pick: Box::new(pick),
        }
    }

    /// The same item, saying its pick runs registered command `id`.
    pub(crate) fn runs(mut self, id: &'static str) -> Self {
        if let MenuEntry::Item { command, .. } = &mut self {
            *command = Some(id);
        }
        self
    }

    /// The same item with `icon` before its title (no effect on a
    /// separator or a submenu).
    pub(crate) fn with_icon(mut self, picture: AppIcon) -> Self {
        if let MenuEntry::Item { icon, .. } = &mut self {
            *icon = Some(picture);
        }
        self
    }

    pub(crate) fn submenu(title: impl Into<String>, enabled: bool, items: Vec<MenuEntry>) -> Self {
        MenuEntry::Submenu {
            title: title.into(),
            enabled,
            items,
        }
    }

    pub(crate) fn checked(mut self, on: bool) -> Self {
        if let MenuEntry::Item { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    fn enabled(mut self, on: bool) -> Self {
        match &mut self {
            MenuEntry::Item { enabled, .. } | MenuEntry::Submenu { enabled, .. } => *enabled = on,
            MenuEntry::Separator => {}
        }
        self
    }

    fn swatch(mut self, colour: Rgba) -> Self {
        if let MenuEntry::Item { swatch, .. } = &mut self {
            *swatch = Some(colour);
        }
        self
    }
}

/// The entries `f` builds from the mixer (none without one).
fn mixer_entries(
    view: &Entity<MixerView>,
    cx: &App,
    f: impl FnOnce(&MixerRef, &MixerModel, &DocumentModel) -> Vec<MenuEntry>,
) -> Vec<MenuEntry> {
    let mixer = view.read(cx).mixer.clone();
    mixer.read(cx, |m, d| f(&mixer, m, d)).unwrap_or_default()
}

/// The strip name's menu (Swift `StripHeader.menu`, `StripGroupItems`,
/// `StripColourMenu`): Rename…, Make Mine (a Co-Producer strip), Set All
/// Strips to ▸, Remove Bus (a bus),
/// Colour ▸ (None and the eight colours), then, but on master, Group,
/// Ungroup, New VCA from Selection, Assign to VCA ▸ (each VCA, then New
/// VCA) and Remove from VCA ▸, on the selection (the right-click selected
/// the strip when it was outside it); then MIDI Learn Maps….
fn strip_entries(
    view: &WeakEntity<MixerView>,
    mixer: &MixerRef,
    m: &MixerModel,
    d: &DocumentModel,
    strip: u64,
) -> Vec<MenuEntry> {
    let Some(s) = m.strip(strip) else {
        return vec![];
    };
    let t = tokens();
    let renaming = view.clone();
    let mut out = vec![MenuEntry::item("Rename\u{2026}", move |window, cx| {
        renaming
            .update(cx, |v, cx| v.begin_rename(strip, window, cx))
            .ok();
    })];
    // Only a Co-Producer strip can be made the composer's
    // (`S/ChannelStrip.swift:384-387`).
    if s.co_producer {
        let mx = mixer.clone();
        out.push(MenuEntry::item("Make Mine", move |_, cx| {
            mx.with(cx, |m, d| m.make_mine(d, strip));
        }));
    }
    let modes = AutomationModes::ALL
        .iter()
        .map(|&mode| {
            let mx = mixer.clone();
            MenuEntry::item(AutomationModes::title(mode), move |_, cx| {
                mx.with(cx, |m, d| m.set_all_modes(d, mode));
            })
        })
        .collect();
    out.push(MenuEntry::submenu("Set All Strips to", true, modes));
    if s.kind == StripKindRow::Bus {
        let mx = mixer.clone();
        out.push(MenuEntry::item("Remove Bus", move |_, cx| {
            mx.with(cx, |m, d| m.remove_bus(d, strip));
        }));
    }
    let colour = |c: Option<SwatchRow>| {
        let mx = mixer.clone();
        let title = c.map_or(StripPalette::NO_COLOUR_TITLE, StripPalette::title);
        let item = MenuEntry::item(title, move |_, cx| {
            mx.with(cx, |m, d| m.set_colour(d, strip, c));
        })
        .checked(s.colour == c);
        match c {
            Some(c) => item.swatch(t.swatch(c)),
            None => item,
        }
    };
    let colours = std::iter::once(None)
        .chain(StripPalette::SWATCHES.map(Some))
        .map(colour)
        .collect();
    out.push(MenuEntry::submenu("Colour", true, colours));
    if s.kind != StripKindRow::Master {
        group_entries(m, d, &mut out);
    }
    // Swift `S/ChannelStrip.swift:401-402`: the sheet in the window that
    // holds this mixer.
    out.push(MenuEntry::Separator);
    out.push(MenuEntry::item(
        crate::sheets::learn_maps::ITEM,
        |window, cx| {
            if let Some(Some(root)) = window.root::<crate::shell::DocumentWindow>() {
                root.update(cx, |v, cx| crate::sheets::learn_maps::show(v, window, cx));
            }
        },
    ));
    out
}

/// A selection operation's menu item: a pick dispatches
/// [`MixerMenuItem`], which runs `op` on the selected strips.
fn op_entry(title: impl Into<String>, op: MixerOp) -> MenuEntry {
    MenuEntry::item(title, move |window, cx| {
        window.dispatch_action(Box::new(MixerMenuItem { op }), cx);
    })
    .runs(op.command())
}

/// Assign to VCA's items for `strips` (each VCA, off when it holds them
/// all; a divider; New VCA), or, `remove`, Remove from VCA's (each VCA
/// holding any of them): the channel name menu's submenus and the key's
/// VCA picker alike.
pub(crate) fn vca_entries(m: &MixerModel, strips: &[u64], remove: bool) -> Vec<MenuEntry> {
    if remove {
        return m
            .vcas_holding(strips)
            .into_iter()
            .map(|v| op_entry(v.name.clone(), MixerOp::Unassign { vca: v.id }))
            .collect();
    }
    let mut out: Vec<MenuEntry> = m
        .vcas()
        .iter()
        .map(|v| {
            let enabled = !m.assignable(strips, v).is_empty();
            op_entry(v.name.clone(), MixerOp::Assign { vca: v.id }).enabled(enabled)
        })
        .collect();
    if !out.is_empty() {
        out.push(MenuEntry::Separator);
    }
    out.push(op_entry(NEW_VCA, MixerOp::NewVca));
    out
}

/// The "VCA" mark's items: Remove from each VCA that holds `strip`. They
/// act on that strip alone, whatever is selected.
fn vca_mark_entries(mixer: &MixerRef, m: &MixerModel, strip: u64) -> Vec<MenuEntry> {
    m.vcas_holding(&[strip])
        .into_iter()
        .map(|v| {
            let (mx, vca) = (mixer.clone(), v.id);
            MenuEntry::item(VcaStripLabels::remove(&v.name), move |_, cx| {
                mx.with(cx, |m, d| m.assign(d, &[strip], vca, false));
            })
        })
        .collect()
}

/// Assign to VCA ▸'s last item.
pub const NEW_VCA: &str = "New VCA";

/// The selection's group and VCA items of a strip's name menu (not
/// master's), after a divider: Group, Ungroup, a divider, New VCA from
/// Selection, Assign to VCA ▸ and Remove from VCA ▸. The right-click
/// selected the strip if it was outside the selection, so each acts on
/// the selection, through the one implementation the keys run
/// ([`MixerMenuItem`]).
fn group_entries(m: &MixerModel, d: &DocumentModel, out: &mut Vec<MenuEntry>) {
    let strips = m.selected_members(d);
    out.push(MenuEntry::Separator);
    out.push(op_entry(GROUP, MixerOp::Group).enabled(m.can_group(&strips)));
    out.push(op_entry(UNGROUP, MixerOp::Ungroup).enabled(m.selection_group(d).is_some()));
    out.push(MenuEntry::Separator);
    out.push(op_entry(NEW_VCA_FROM_SELECTION, MixerOp::NewVca));
    let assign = vca_entries(m, &strips, false);
    out.push(MenuEntry::submenu(
        ASSIGN_TO_VCA,
        !strips.is_empty(),
        assign,
    ));
    let holding = vca_entries(m, &strips, true);
    let any = !holding.is_empty();
    out.push(MenuEntry::submenu(REMOVE_FROM_VCA, any, holding));
}

/// The strip name menu's group and VCA items.
pub const GROUP: &str = "Group";
pub const UNGROUP: &str = "Ungroup";
pub const NEW_VCA_FROM_SELECTION: &str = "New VCA from Selection";
pub const ASSIGN_TO_VCA: &str = "Assign to VCA";
pub const REMOVE_FROM_VCA: &str = "Remove from VCA";

/// Slot `slot`'s menu (Swift `SlotView.menu`, `EqSlotView.menu`): Open
/// (its plug-in window), Load (held), Replace… (the EQ: the effect browser
/// for the EQ again, `S/ChannelStrip.swift:657-677`), Bypass or Turn On,
/// Sidechain ▸, Remove (an insert) or Remove EQ.
fn slot_entries(
    view: &WeakEntity<MixerView>,
    mixer: &MixerRef,
    m: &MixerModel,
    slot: u64,
) -> Vec<MenuEntry> {
    let Some((s, x, place)) = m.slot(slot) else {
        return vec![];
    };
    let strip = s.id;
    m.slot_menu(s, x, place)
        .into_iter()
        .map(|item| {
            let mx = mixer.clone();
            match item {
                SlotMenuItem::Divider => MenuEntry::Separator,
                SlotMenuItem::Open => {
                    let doc = mixer.doc;
                    MenuEntry::item(item.title(), move |_, cx| {
                        plugin_windows::show_later(doc, Subject::Plugin(slot), cx);
                    })
                }
                SlotMenuItem::Replace => {
                    let view = view.clone();
                    MenuEntry::item(item.title(), move |window, cx| {
                        let target = BrowserTarget::Eq { strip };
                        view.update(cx, |v, cx| v.open_browser(target, window, cx))
                            .ok();
                    })
                }
                SlotMenuItem::Sidechain(ref choices) => {
                    let items = choices
                        .iter()
                        .map(|c| {
                            let (mx, source) = (mixer.clone(), c.source);
                            MenuEntry::item(c.title.clone(), move |_, cx| {
                                mx.with(cx, |m, d| m.set_sidechain(d, slot, source));
                            })
                        })
                        .collect();
                    MenuEntry::submenu(item.title(), true, items)
                }
                SlotMenuItem::Load => MenuEntry::item(item.title(), move |_, cx| {
                    mx.with(cx, |m, d| m.load(d, vec![slot]));
                }),
                SlotMenuItem::Bypass { .. } => MenuEntry::item(item.title(), move |_, cx| {
                    mx.with(cx, |m, d| m.toggle_bypass(d, slot));
                }),
                SlotMenuItem::Remove => MenuEntry::item(item.title(), move |_, cx| {
                    mx.with(cx, |m, d| m.remove_insert(d, slot));
                }),
                SlotMenuItem::RemoveEq => MenuEntry::item(item.title(), move |_, cx| {
                    mx.with(cx, |m, d| m.clear_eq(d, strip));
                }),
            }
        })
        .collect()
}

/// Send `index`'s menu (Swift `SendKnob`'s, `S/ChannelStrip.swift:831-836`):
/// Pre-Fader and On, checked while on, MIDI Learn, then Remove Send.
fn send_entries(mixer: &MixerRef, strip: u64, send: &SendPart) -> Vec<MenuEntry> {
    let index = send.index;
    let (pre, on) = (send.pre_fader, send.enabled);
    let (a, b, c) = (mixer.clone(), mixer.clone(), mixer.clone());
    vec![
        MenuEntry::item(SendLabels::PRE_FADER, move |_, cx| {
            a.with(cx, |m, d| m.set_send_pre_fader(d, strip, index, !pre));
        })
        .checked(pre),
        MenuEntry::item(SendLabels::ON, move |_, cx| {
            b.with(cx, |m, d| m.set_send_enabled(d, strip, index, !on));
        })
        .checked(on),
        learn_entry(
            mixer,
            Target::SendLevel {
                strip,
                send: vizdaw_app::mixer::send_index(index),
            },
        ),
        MenuEntry::Separator,
        MenuEntry::item(SendLabels::REMOVE, move |_, cx| {
            c.with(cx, |m, d| m.remove_send(d, strip, index));
        }),
    ]
}

/// The "Send" menu (Swift `SendKnobRow`): a send to each bus the strip
/// may feed, then New Bus.
fn add_send_entries(mixer: &MixerRef, m: &MixerModel, strip: u64) -> Vec<MenuEntry> {
    let Some(s) = m.strip(strip) else {
        return vec![];
    };
    let mut out: Vec<MenuEntry> = m
        .targets(s)
        .into_iter()
        .map(|b| {
            let (mx, bus) = (mixer.clone(), b.id);
            MenuEntry::item(b.name.clone(), move |_, cx| {
                mx.with(cx, |m, d| m.add_send(d, strip, bus));
            })
        })
        .collect();
    out.push(MenuEntry::Separator);
    let mx = mixer.clone();
    out.push(MenuEntry::item(SendLabels::NEW_BUS, move |_, cx| {
        mx.with(cx, |m, d| m.new_bus(d, strip));
    }));
    out
}

/// A strip menu open under its face: a backdrop that closes it, and the
/// list of `items`, recorded as menu items (an open submenu's after them).
pub(crate) fn popup(
    view: &Entity<MixerView>,
    id: &'static str,
    items: Vec<MenuEntry>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> Vec<AnyElement> {
    popup_at(view, id, items, None, scope, window, cx)
}

/// As [`popup`], the list at `at` (window) when given (a menu popped up
/// at the pointer), else under the face.
fn popup_at(
    view: &Entity<MixerView>,
    id: &'static str,
    items: Vec<MenuEntry>,
    at: Option<gpui::Point<Pixels>>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> Vec<AnyElement> {
    let size = window.viewport_size();
    let closing = view.downgrade();
    let backdrop = deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("mixer-menu-backdrop")
                .w(size.width)
                .h(size.height)
                .occlude()
                .on_any_mouse_down(move |e: &MouseDownEvent, _, cx| {
                    closing
                        .update(cx, |v, cx| v.backdrop_press(e.click_count, cx))
                        .ok();
                }),
        ),
    )
    .with_priority(1)
    .into_any_element();
    let open = view.read(cx).submenu.clone();
    let list = menu_rows(view, id, items, &open, &[], scope);
    let list = match at {
        // The list's corner is under the pointer: a double-click's second
        // press lands on it (and ends there, as on the backdrop).
        Some(at) => {
            let double = view.downgrade();
            let watch = canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let double = double.clone();
                    window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture
                            && e.button == MouseButton::Left
                            && e.click_count >= 2
                            && bounds.contains(&e.position)
                        {
                            double
                                .update(cx, |v, cx| v.backdrop_press(e.click_count, cx))
                                .ok();
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full();
            let list = div().relative().child(list).child(watch);
            deferred(popup_anchor().position(at).child(list))
                .with_priority(2)
                .into_any_element()
        }
        None => div()
            .absolute()
            .top_full()
            .left_0()
            .child(deferred(popup_anchor().child(list)).with_priority(2))
            .into_any_element(),
    };
    vec![backdrop, list]
}

/// A menu's list, the submenu `open[0]` open (and its own along the
/// rest). `prefix` is this list's path.
fn menu_rows(
    view: &Entity<MixerView>,
    id: &'static str,
    items: Vec<MenuEntry>,
    open: &[usize],
    prefix: &[usize],
    scope: &mut RegistryScope,
) -> PopupList {
    let t = tokens();
    let mut list = crate::arrangement::menu_list(id, scope);
    // A menu with a picture keeps the check's column one width for every
    // row, so every picture starts at one x.
    let pictured = items
        .iter()
        .any(|e| matches!(e, MenuEntry::Item { icon: Some(_), .. }));
    let row_div = |row: usize, enabled: bool| {
        div()
            .id(("mixer-menu-item", row))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .px_3()
            .py_1()
            .text_xs()
            .when_enabled(enabled)
    };
    for (row, item) in items.into_iter().enumerate() {
        match item {
            MenuEntry::Separator => list = list.child(crate::arrangement::menu_separator()),
            MenuEntry::Item {
                title,
                checked,
                enabled,
                swatch,
                icon,
                command,
                pick,
            } => {
                let closing = view.downgrade();
                let check = || checked.then(|| icons::icon(scope, AppIcon::Confirm, icons::SMALL));
                let mut el = row_div(row, enabled)
                    // Empty when not checked: the gap after it stays.
                    .when(!pictured, |d| d.child(div().flex_none().children(check())))
                    .when(pictured, |d| {
                        d.child(div().flex_none().w(px(icons::SMALL)).children(check()))
                    })
                    .children(icon.map(|i| icons::menu_icon(scope, i)))
                    .children(swatch.map(|c| div().flex_none().size(px(8.)).rounded_full().bg(c)))
                    .child(title.clone())
                    .child(scope.control_doing(
                        "menuitem",
                        &title,
                        enabled,
                        checked,
                        command.map(Does::Command),
                    ));
                if enabled {
                    el = el.on_click(move |_, window, cx| {
                        closing.update(cx, |v, cx| v.close_menu(cx)).ok();
                        pick(window, cx);
                    });
                }
                list = list.row(el, checked);
            }
            MenuEntry::Submenu {
                title,
                enabled,
                items,
            } => {
                let is_open = enabled && open.first() == Some(&row);
                let mut el = row_div(row, enabled)
                    .child(title.clone())
                    .child(div().flex_1())
                    .child(div().text_color(rgb(t.text_secondary)).child("\u{25B8}"))
                    .child(scope.control_doing(
                        "menuitem",
                        &title,
                        enabled,
                        false,
                        Some(Does::Opens),
                    ));
                if enabled {
                    let path: Vec<usize> = prefix.iter().copied().chain([row]).collect();
                    let (a, b) = (path.clone(), path);
                    let (clicked, hovered) = (view.downgrade(), view.downgrade());
                    el = el
                        .on_click(move |_, _, cx| {
                            let path = a.clone();
                            clicked.update(cx, |v, cx| v.open_submenu(path, cx)).ok();
                        })
                        .on_hover(move |over, _, cx| {
                            if *over {
                                let path = b.clone();
                                hovered.update(cx, |v, cx| v.open_submenu(path, cx)).ok();
                            }
                        });
                }
                if is_open {
                    let path = [prefix, &[row]].concat();
                    let nested = menu_rows(view, "mixer-submenu", items, &open[1..], &path, scope);
                    el = el.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_full()
                            .child(deferred(popup_anchor().child(nested)).with_priority(3)),
                    );
                }
                list = list.child(el);
            }
        }
    }
    list
}

/// A menu row's look: enabled rows take the pointer and light up under
/// it, disabled ones are dimmed.
trait MenuRowLook {
    fn when_enabled(self, enabled: bool) -> Self;
}

impl MenuRowLook for gpui::Stateful<gpui::Div> {
    fn when_enabled(self, enabled: bool) -> Self {
        if enabled {
            self.cursor_pointer()
                .hover(|s| s.bg(rgb(crate::transport_bar::colors::button())))
        } else {
            self.text_color(rgb(crate::transport_bar::colors::disabled()))
        }
    }
}
