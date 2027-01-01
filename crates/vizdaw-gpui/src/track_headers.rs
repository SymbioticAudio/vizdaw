//! The track header column beside the arrangement: one row per track of
//! the shown sequence (kind icon, name, the monitor button, M, S, R; the
//! input row under them; the input meter with its clip mark along the
//! bottom) and the "+ Add Track" row under the last, below a band as tall
//! as the arrangement's ruler (Swift `LaneHeaderView`,
//! `LaneHeaderLayout`). The rows scroll with the canvas (one shared
//! vertical offset). The column records as a `group` "Track Headers";
//! each row is one `button` whose label names its kind, name, routing,
//! input and monitoring (the M/S/R toggles are not separate elements, as
//! in the Swift app), and "Add Track" is the last child. A row's own
//! children are its monitor `button` (labelled with its help, which is
//! also its tooltip and its value), its routing `menu` ("Output of
//! <track>" or "Destination of <track>", see [`crate::routing_picker`]),
//! its input `menu` ("Input of <track>", the text it shows as its value)
//! and, while it shows, its input meter (`level` "Input level of
//! <track>").
//!
//! A click on a row's icon, name, input row (which also opens the input
//! picker) or empty space selects the track (Shift or the secondary
//! modifier adds or removes it); the monitor button, M, S and R set their
//! state and leave the selection. A control-channel click on a row
//! toggles mute. A double-click on the name opens the rename field, which
//! the document window owns (see [`DocumentWindow::begin_rename`]).
//!
//! A right press on a row opens its menu ([`header_menu`]: Takes ▸,
//! Colour ▸, Lock Track, Hide Track and, on a Co-Producer track, Make
//! Mine) and leaves the selection as it is (Swift `menu(for:)`,
//! `E/LaneHeaderView.swift:378-385`). Its picks act on this window's
//! document.
//!
//! A locked track has a lock (`image` "Locked") before its name and a
//! dimmed R that does nothing. Above the rows, in the ruler's height, is
//! the count of hidden tracks while there are any ([`crate::hidden_list`]);
//! it is the column's first child then.
//!
//! A row's Automation button ("Automation of <track>", value "on" while
//! its lanes show) opens or closes the track's automation lanes. Each open
//! lane has a header row under the track's, level with the lane's row in
//! the canvas: a `group` "<target> lane of <track>" holding the value
//! picker (`menu` "Value of <track> lane N"), the automation mode of the
//! strip or VCA it drives
//! (`menu` "Automation Mode of <track> lane N", shared with the mixer;
//! none on a Velocity Scale lane), ✕ (`button`
//! "Close <track> lane N") and, on the track's last lane, + (`button`
//! "Add Lane to <track>").

use crate::appearance::ThemedCorners as _;
use gpui::prelude::FluentBuilder;
use std::rc::Rc;

use core_control::registry::ArgValue;
use gpui::{
    AnyElement, ClickEvent, Context, DispatchPhase, Entity, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, anchored, canvas,
    deferred, div, point, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::arrangement::{DisplayRow, ModeOwner};
use vizdaw_app::bounce_in_place;
use vizdaw_app::commands;
use vizdaw_app::destination_sheets::synth_of;
use vizdaw_app::editor::{AUTOMATION_LANE_HEIGHT, TEMPO_LANE_HEIGHT};
use vizdaw_app::lane_inputs::{InputChoice, LaneInputs};
use vizdaw_app::mixer::StripPalette;
use vizdaw_app::mixer::{AutomationModes, MixerMath, VcaStripLabels};
use vizdaw_app::take_commands::{self, takes_menu};
use vizdaw_app::theme::{Theme, TypeStyle, TypeWeight};
use vizdaw_app::track_flags;
use vizdaw_app::track_routing::RoutingRow;
use vizdaw_app::track_routing::mpe::{self, MpeChoice};
use vizdaw_app::view::StripFocus;
use vizdaw_ffi::automation::AutomationModeRow;
use vizdaw_ffi::edit::MonitorModeRow;
use vizdaw_ffi::events::AutomationTargetRow;
use vizdaw_ffi::mixer::{DestRow, StripRow, SwatchRow, VcaRow};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::cascade_menu::{CascadeEntry, cascade};
use crate::control;
use crate::hidden_list::{self, HiddenState};
use crate::icons::{SIZE, icon};
use crate::input_picker::{self, Picked, PickerRow};
use crate::legend::Typed as _;
use crate::menus::RunCommand;
use crate::registry::RegistryScope;
use crate::routing_picker;
use crate::sheet_host::with_help;
use crate::shell::DocumentWindow;
use crate::strip_palette::{Bar, tokens};
use crate::text_input::TextInput;
use crate::transport_bar::colors;
use vizdaw_app::arrangement::RULER_HEIGHT;

/// The column's width.
pub const WIDTH: f32 = 200.;
/// A row's height (Swift `ArrangementLayout.laneHeight`).
pub const ROW_HEIGHT: f32 = 48.;

/// The selected row's fill: `surface.selection` at 0.22 (Swift
/// `LaneHeaderView.swift:189`).
pub const SELECTED_ALPHA: f32 = 0.22;
/// The strip colour bar down a row's left edge (Swift
/// `LaneHeaderLayout.colourBar`): x, y from the row's top, width, and the
/// height less this.
const BAR: (f32, f32, f32, f32) = (1., 2., 4., 4.);

/// The monitor button's face and ink, drawn as M/S/R (Swift
/// `LaneHeaderView.swift:209-211`, `toggle`): lit (input in the warning
/// colour, auto in the play colour) with the key ink that reads on it;
/// off, the raised face with the secondary text.
pub fn monitor_colours(m: MonitorModeRow) -> (u32, u32) {
    let t = tokens();
    match m {
        MonitorModeRow::Off => (colors::button(), colors::dim()),
        MonitorModeRow::Input => (
            t.state_warning,
            crate::appearance::legend_on(crate::appearance::current(), t.state_warning),
        ),
        _ => (
            t.state_play,
            crate::appearance::legend_on(crate::appearance::current(), t.state_play),
        ),
    }
}

/// The R of a locked track, which cannot be armed: its key's face faded,
/// and the faintest ink that still reads on it. `selected` and
/// `co_producer` say what the row has behind it.
pub fn dimmed_arm_ink(selected: bool, co_producer: bool) -> (u32, u32) {
    use crate::appearance::{composite, contrast};
    let t = crate::appearance::current();
    let mut row = colors::bar();
    if selected {
        row = composite(t.surface.selection.rgb, SELECTED_ALPHA, row);
    }
    if co_producer {
        let alpha = crate::co_producer_mark::wash_alpha(&t.id);
        row = composite(tokens().accent, alpha, row);
    }
    let fill = composite(colors::button(), colors::DISABLED_OPACITY, row);
    let ink = (0..50)
        .map(|i| composite(colors::text(), i as f32 / 50., fill))
        .find(|ink| contrast(*ink, fill) >= 4.5)
        .unwrap_or_else(colors::text);
    (fill, ink)
}

/// Each track's colour bar (Swift `LaneHeaderView.colourBar` over
/// `StripPalette.lane`): the colour of the strip it plays through, an
/// external MIDI track's the instrument cap, none for a track that plays
/// nowhere; none at all when `colour_bars` (Show channel colour bars) is
/// off. The token is kept, not the colour, so a theme change shows at
/// the next draw.
pub fn lane_bars(
    lanes: &[LaneRow],
    dests: &[vizdaw_ffi::mixer::DestRow],
    strips: &[vizdaw_ffi::mixer::StripRow],
    colour_bars: bool,
) -> Vec<Option<Bar>> {
    lanes
        .iter()
        .map(|l| {
            if !colour_bars {
                return None;
            }
            match StripFocus::strip_of(l, dests, strips) {
                Some(id) => strips.iter().find(|s| s.id == id).map(Bar::of),
                None if l.midi_dest.is_some() => {
                    Some(Bar::Cap(vizdaw_ffi::mixer::StripColourRow::Instrument))
                }
                None => None,
            }
        })
        .collect()
}

/// Swift `TrackCommands.addTrackOnChannel`: the status a control-channel
/// click on "+ Add Track" sets.
pub const ADD_TRACK_ON_CHANNEL: &str = "Add Track opens a menu: use track.new_audio, \
     track.new_instrument or track.new_midi over the control channel.";

/// The Add Track menu: title, registry command and the kind of track
/// (whose icon the row shows).
pub const ADD_TRACK_ITEMS: [(&str, &str, TrackKindRow); 3] = [
    ("New Audio Track", "track.new_audio", TrackKindRow::Audio),
    (
        "New Instrument Track",
        "track.new_instrument",
        TrackKindRow::Instrument,
    ),
    ("New MIDI Track", "track.new_midi", TrackKindRow::Midi),
];

/// The header column's state, owned by the document window.
#[derive(Default)]
pub struct TrackHeaders {
    pub(crate) rename: Option<Rename>,
    pub(crate) add_menu_open: bool,
    /// The track whose input picker is open.
    pub(crate) input_picker: Option<u64>,
    /// The open header menu.
    pub(crate) menu: Option<HeaderMenu>,
    /// The open output or destination picker: its track and the rows read
    /// as it opened (Ruling 5; see [`crate::routing_picker`]).
    pub(crate) routing_picker: Option<(u64, Vec<RoutingRow>)>,
    /// The open menu of an automation lane's header.
    pub(crate) lane_menu: Option<LaneMenu>,
    /// The row whose lower edge is being dragged.
    pub(crate) lane_resize: Option<LaneResize>,
    /// The list of hidden tracks is open (see [`crate::hidden_list`]).
    pub(crate) hidden_open: bool,
}

/// A header whose lower edge sets how tall it is: a track's, that of its
/// automation lane showing a value, or the tempo lane's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum RowEdge {
    Track(u64),
    Lane(u64, AutomationTargetRow),
    Tempo,
}

impl RowEdge {
    /// The open lane it is of, by its place under its track.
    fn slot(d: &DocumentModel, seq: u64, lane: u64, target: AutomationTargetRow) -> Option<usize> {
        d.arrange_lanes(seq, lane).iter().position(|t| *t == target)
    }

    /// How tall it is in sequence `seq`; `None` when it is gone.
    fn height(self, d: &DocumentModel, seq: u64) -> Option<f32> {
        match self {
            RowEdge::Track(lane) => d
                .visible_lanes()
                .any(|l| l.id == lane)
                .then(|| d.track_row_height(seq, lane)),
            RowEdge::Lane(lane, target) => {
                Self::slot(d, seq, lane, target).map(|s| d.arrange_lane_height(seq, lane, s))
            }
            RowEdge::Tempo => d.tempo_lane_shown().then(|| d.tempo_lane_height()),
        }
    }

    fn set_height(self, d: &mut DocumentModel, seq: u64, height: f32) {
        match self {
            RowEdge::Track(lane) => d.set_track_row_height(seq, lane, height),
            RowEdge::Lane(lane, target) => {
                if let Some(slot) = Self::slot(d, seq, lane, target) {
                    d.set_arrange_lane_height(seq, lane, slot, height);
                }
            }
            RowEdge::Tempo => d.set_tempo_lane_height(height),
        }
    }

    fn usual(self) -> f32 {
        match self {
            RowEdge::Tempo => TEMPO_LANE_HEIGHT,
            _ => AUTOMATION_LANE_HEIGHT,
        }
    }
}

/// A drag on the lower edge of a header: its height at the press, and the
/// pointer's y then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LaneResize {
    pub seq: u64,
    pub edge: RowEdge,
    pub height: f32,
    pub from: f32,
}

/// An open lane header menu: lane `slot` of track `lane`, which of its
/// menus, and the submenu open at each depth.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LaneMenu {
    pub lane: u64,
    pub slot: usize,
    pub kind: LaneMenuKind,
    pub open: Vec<usize>,
}

/// The menus of a lane's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaneMenuKind {
    /// The value picker.
    Value,
    /// The automation mode of what it drives.
    Mode,
}

/// An open header menu: its track, where it opened (window points), and
/// the submenu open at each depth.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeaderMenu {
    pub lane: u64,
    pub at: Point<Pixels>,
    pub open: Vec<usize>,
}

/// What a header or block menu item does, on the document of the window
/// that drew it. Each take is checked against the track's takes at the
/// pick (`take_commands`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeaderAction {
    ChooseTake {
        seq: u64,
        lane: u64,
        take: u64,
    },
    /// Asks for the name in the Rename Take sheet.
    RenameTake {
        seq: u64,
        lane: u64,
        take: u64,
    },
    DeleteTake {
        seq: u64,
        lane: u64,
        take: u64,
    },
    /// `mixer.set_colour` on `strip` (`None`: the kind's colour).
    Colour {
        strip: u64,
        colour: Option<SwatchRow>,
    },
    /// `mixer.unassign_vca` on `strip`.
    RemoveFromVca {
        strip: u64,
        vca: u64,
    },
    /// Bounce in Place: every selected track if `lane` is one of them.
    BounceInPlace {
        lane: u64,
    },
    MakeMine {
        seq: u64,
        lane: u64,
    },
    /// `track.hide` or `track.lock` on track `lane`, or on the selected
    /// tracks when it is one of them.
    Flag {
        command: &'static str,
        seq: u64,
        lane: u64,
    },
    /// Track Synth…: the Track Synth sheet.
    TrackSynth {
        seq: u64,
        lane: u64,
    },
    /// Edit Destination…: the destination editor on external destination
    /// `dest`.
    EditDestination {
        dest: u64,
    },
    /// New MIDI Destination…: the sheet, then the track plays the new
    /// destination.
    NewDestination {
        seq: u64,
        lane: u64,
    },
    /// Lane `slot` of track `lane` shows `target`.
    LaneTarget {
        seq: u64,
        lane: u64,
        slot: usize,
        target: AutomationTargetRow,
    },
    /// A strip's or VCA's automation mode, as the mixer sets it.
    AutomationMode {
        owner: ModeOwner,
        mode: AutomationModeRow,
    },
}

/// One line of a header menu; one to one with a
/// [`CascadeEntry`](crate::cascade_menu::CascadeEntry).
#[derive(Debug, Clone, PartialEq)]
pub enum HeaderEntry {
    Item {
        title: String,
        checked: bool,
        enabled: bool,
        action: HeaderAction,
    },
    Separator,
    Submenu {
        title: String,
        enabled: bool,
        items: Vec<HeaderEntry>,
    },
}

impl HeaderEntry {
    fn item(title: impl Into<String>, checked: bool, enabled: bool, action: HeaderAction) -> Self {
        HeaderEntry::Item {
            title: title.into(),
            checked,
            enabled,
            action,
        }
    }
}

/// "Takes ▸" of track `lane` of sequence `seq` (`E/TakesMenu.swift`):
/// one item per take, the playing one checked, a separator, then
/// Rename “…”… and Delete “…” of the playing take, enabled as
/// [`takes_menu`] says. A locked track's is dimmed whole. Built from the
/// row held: no session call.
pub fn takes_entries(seq: u64, lane: &LaneRow) -> HeaderEntry {
    let menu = takes_menu(lane);
    let free = !lane.locked;
    let id = lane.id;
    let take = menu.playing.as_ref().map_or(lane.active_take_id, |p| p.0);
    let mut items: Vec<HeaderEntry> = menu
        .takes
        .iter()
        .map(|(t, name, playing)| {
            HeaderEntry::item(
                name.clone(),
                *playing,
                free,
                HeaderAction::ChooseTake {
                    seq,
                    lane: id,
                    take: *t,
                },
            )
        })
        .collect();
    items.push(HeaderEntry::Separator);
    items.push(HeaderEntry::item(
        menu.rename_title,
        false,
        menu.rename_enabled && free,
        HeaderAction::RenameTake {
            seq,
            lane: id,
            take,
        },
    ));
    items.push(HeaderEntry::item(
        menu.delete_title,
        false,
        menu.delete_enabled && free,
        HeaderAction::DeleteTake {
            seq,
            lane: id,
            take,
        },
    ));
    HeaderEntry::Submenu {
        title: "Takes".into(),
        enabled: free,
        items,
    }
}

/// Track `lane`'s header menu (Swift `laneMenu`,
/// `E/LaneHeaderView.swift:387-419`): Track Synth… and Edit Destination…
/// (each enabled when the track plays an external destination) and New
/// MIDI Destination… (always enabled; `:396-407`), then Takes ▸, a
/// separator, Colour ▸ (None, a separator and the eight swatches, the
/// strip's checked; disabled when the track plays through no strip,
/// `:432-453`), Remove from each VCA holding the strip, then, where they
/// are offered, a separator, Lock Track (Unlock Track) and Hide Track,
/// then, on a Co-Producer track, a separator and Make Mine. What a lock
/// refuses is dimmed on a locked track.
/// Pure: built from the rows `d` holds.
pub fn header_menu(
    d: &DocumentModel,
    lane: &LaneRow,
    strips: &[StripRow],
    dests: &[DestRow],
    vcas: &[VcaRow],
) -> Vec<HeaderEntry> {
    let Some(seq) = d.selected_seq() else {
        return vec![];
    };
    let strip =
        StripFocus::strip_of(lane, dests, strips).and_then(|id| strips.iter().find(|s| s.id == id));
    let colour = match strip {
        None => HeaderEntry::Submenu {
            title: "Colour".into(),
            enabled: false,
            items: vec![],
        },
        Some(s) => {
            let pick = |c: Option<SwatchRow>| {
                let title = c.map_or(StripPalette::NO_COLOUR_TITLE, StripPalette::title);
                HeaderEntry::item(
                    title,
                    s.colour == c,
                    true,
                    HeaderAction::Colour {
                        strip: s.id,
                        colour: c,
                    },
                )
            };
            let mut items = vec![pick(None), HeaderEntry::Separator];
            items.extend(StripPalette::SWATCHES.map(|c| pick(Some(c))));
            HeaderEntry::Submenu {
                title: "Colour".into(),
                enabled: true,
                items,
            }
        }
    };
    let synth = synth_of(lane, dests);
    let free = !lane.locked;
    let mut out = vec![
        HeaderEntry::item(
            "Track Synth\u{2026}",
            false,
            synth.is_some() && free,
            HeaderAction::TrackSynth { seq, lane: lane.id },
        ),
        HeaderEntry::item(
            "Edit Destination\u{2026}",
            false,
            synth.is_some() && free,
            HeaderAction::EditDestination {
                dest: synth.as_ref().map_or(0, |d| d.id),
            },
        ),
        HeaderEntry::item(
            "New MIDI Destination\u{2026}",
            false,
            free,
            HeaderAction::NewDestination { seq, lane: lane.id },
        ),
        takes_entries(seq, lane),
        HeaderEntry::Separator,
        colour,
    ];
    if let Some(s) = strip {
        let holding = vcas.iter().filter(|v| v.members.contains(&s.id));
        out.extend(holding.map(|v| {
            HeaderEntry::item(
                VcaStripLabels::remove(&v.name),
                false,
                true,
                HeaderAction::RemoveFromVca {
                    strip: s.id,
                    vca: v.id,
                },
            )
        }));
    }
    out.push(HeaderEntry::Separator);
    out.push(HeaderEntry::item(
        bounce_in_place::TITLE,
        false,
        !d.gesture_open(),
        HeaderAction::BounceInPlace { lane: lane.id },
    ));
    if track_flags::offered_in(d) {
        let lanes = track_flags::targets(d, lane.id);
        for (command, title) in [
            ("track.lock", track_flags::lock_title_on(d, &lanes)),
            ("track.hide", "Hide Track"),
        ] {
            let action = HeaderAction::Flag {
                command,
                seq,
                lane: lane.id,
            };
            out.push(HeaderEntry::item(title, false, true, action));
        }
    }
    if lane.co_producer {
        out.push(HeaderEntry::Separator);
        out.push(HeaderEntry::item(
            "Make Mine",
            false,
            free,
            HeaderAction::MakeMine { seq, lane: lane.id },
        ));
    }
    out
}

impl HeaderAction {
    /// Runs on `view`'s document (a refusal is its status line).
    pub(crate) fn run(
        self,
        view: &mut DocumentWindow,
        window: &mut Window,
        cx: &mut Context<DocumentWindow>,
    ) {
        match self {
            HeaderAction::ChooseTake { seq, lane, take } => {
                view.with_model(cx, |d| take_commands::choose(d, seq, lane, take).ok());
            }
            HeaderAction::RenameTake { seq, lane, take } => {
                crate::sheets::rename_take::show(view, seq, lane, take, window, cx);
            }
            HeaderAction::DeleteTake { seq, lane, take } => {
                view.with_model(cx, |d| take_commands::delete(d, seq, lane, take).ok());
            }
            HeaderAction::Colour { strip, colour } => {
                let name =
                    colour.map_or("none".to_owned(), |c| StripPalette::title(c).to_lowercase());
                let args = [
                    ("strip".to_owned(), ArgValue::Int(strip as i64)),
                    ("colour".to_owned(), ArgValue::Text(name)),
                ];
                view.with_model(cx, |d| {
                    if let Err(e) = commands::run("mixer.set_colour", &args, d) {
                        d.set_status(Some(e.message));
                    }
                });
            }
            HeaderAction::RemoveFromVca { strip, vca } => {
                view.with_model(cx, |d| {
                    d.with_mixer(|m, d| m.assign(d, &[strip], vca, false))
                });
            }
            HeaderAction::BounceInPlace { lane } => {
                let request = view.read_model(cx, |d| bounce_in_place::from_track(d, lane));
                if let Some(r) = request.flatten() {
                    crate::sheets::bounce_in_place::bounce(view, r, window, cx);
                }
            }
            HeaderAction::MakeMine { seq, lane } => {
                view.with_model(cx, |d| commands::make_mine_track(d, seq, lane).ok());
            }
            HeaderAction::Flag { command, seq, lane } => {
                // A name still being typed comes first: a lock refuses it.
                view.commit_rename(window, cx);
                view.with_model(cx, |d| {
                    if d.selected_seq() == Some(seq) {
                        let lanes = track_flags::targets(d, lane);
                        // A refusal is the status line.
                        track_flags::perform_on(command, &lanes, d).ok();
                    }
                });
            }
            HeaderAction::TrackSynth { seq, lane } => {
                crate::sheets::track_synth::show(view, seq, lane, window, cx);
            }
            HeaderAction::EditDestination { dest } => {
                crate::sheets::edit_destination::show(view, dest, window, cx);
            }
            HeaderAction::NewDestination { seq, lane } => {
                crate::sheets::new_destination::show(view, seq, lane, window, cx);
            }
            HeaderAction::LaneTarget {
                seq,
                lane,
                slot,
                target,
            } => {
                view.with_model(cx, |d| d.set_arrange_lane_target(seq, lane, slot, target));
            }
            HeaderAction::AutomationMode { owner, mode } => {
                view.with_model(cx, |d| {
                    d.with_mixer(|m, d| match owner {
                        ModeOwner::Strip(id) => m.set_mode(d, id, mode),
                        ModeOwner::Vca(id) => m.set_vca_mode(d, id, mode),
                    })
                });
            }
        }
    }
}

/// `entries` as a cascading menu's, each pick run on `view`'s document
/// after `close` has closed the menu.
pub(crate) fn cascade_entries(
    entries: Vec<HeaderEntry>,
    view: &WeakEntity<DocumentWindow>,
    close: fn(&mut DocumentWindow),
) -> Vec<CascadeEntry> {
    entries
        .into_iter()
        .map(|e| match e {
            HeaderEntry::Separator => CascadeEntry::Separator,
            HeaderEntry::Submenu {
                title,
                enabled,
                items,
            } => CascadeEntry::Submenu {
                title,
                enabled,
                help: None,
                items: cascade_entries(items, view, close),
            },
            HeaderEntry::Item {
                title,
                checked,
                enabled,
                action,
            } => {
                let view = view.clone();
                CascadeEntry::Item {
                    title,
                    checked,
                    enabled,
                    icon: None,
                    pick: Rc::new(move |window, cx| {
                        view.update(cx, |v, cx| {
                            close(v);
                            cx.notify();
                            action.run(v, window, cx);
                        })
                        .ok();
                    }),
                }
            }
        })
        .collect()
}

/// An open rename field.
pub(crate) struct Rename {
    pub lane: u64,
    pub field: Entity<TextInput>,
    pub _subscriptions: Vec<Subscription>,
}

impl TrackHeaders {
    /// Closes the column's menus and lists. Whether one was open.
    pub(crate) fn close_menus(&mut self) -> bool {
        std::mem::take(&mut self.add_menu_open)
            | self.input_picker.take().is_some()
            | self.routing_picker.take().is_some()
            | self.menu.take().is_some()
            | self.lane_menu.take().is_some()
            | std::mem::take(&mut self.hidden_open)
    }

    /// The track whose name is being edited.
    pub fn renaming(&self) -> Option<u64> {
        self.rename.as_ref().map(|r| r.lane)
    }

    /// True while the Add Track menu is open.
    pub fn add_menu_open(&self) -> bool {
        self.add_menu_open
    }

    /// The track whose input picker is open.
    pub fn input_picker(&self) -> Option<u64> {
        self.input_picker
    }

    /// The track whose output or destination picker is open.
    pub fn routing_picker(&self) -> Option<u64> {
        self.routing_picker.as_ref().map(|(lane, _)| *lane)
    }

    /// The track whose header menu is open.
    pub fn menu_lane(&self) -> Option<u64> {
        self.menu.as_ref().map(|m| m.lane)
    }

    /// The open header menu's entries for `d`'s track, from the rows `d`
    /// holds (`None`: none open, or its track is gone or hidden).
    pub(crate) fn menu_entries(&self, d: &DocumentModel) -> Option<Vec<HeaderEntry>> {
        let menu = self.menu.as_ref()?;
        let lane = d.visible_lanes().find(|l| l.id == menu.lane)?;
        Some(match d.mixer() {
            Some(m) => header_menu(d, lane, &m.snapshot().strips, m.destinations(), m.vcas()),
            None => header_menu(d, lane, &[], &[], &[]),
        })
    }

    /// The open picker's rows for `d`'s track (`None`: none open, or its
    /// track is gone or hidden).
    pub(crate) fn picker_rows(&self, d: &DocumentModel) -> Option<(u64, Vec<PickerRow>)> {
        let id = self.input_picker?;
        let lane = d.visible_lanes().find(|l| l.id == id)?;
        Some((
            id,
            input_picker::rows(d.inputs().input_menu(lane), lane.input.as_ref()),
        ))
    }

    /// The headers of `d`'s open automation lanes, and the open lane
    /// menu's entries.
    pub(crate) fn lane_headers(&self, d: &DocumentModel) -> LaneHeaders {
        let rows = LaneHeader::all(d);
        let menu = self
            .lane_menu
            .as_ref()
            .and_then(|m| lane_menu_entries(d, m, &rows));
        let seq = d.selected_seq();
        let heights = d
            .visible_lanes()
            .map(|l| seq.map_or(ROW_HEIGHT, |s| d.track_row_height(s, l.id)))
            .collect();
        LaneHeaders {
            rows,
            menu,
            heights,
        }
    }
}

/// One open automation lane's header.
#[derive(Debug, Clone, PartialEq)]
pub struct LaneHeader {
    pub lane: u64,
    pub slot: usize,
    pub target: AutomationTargetRow,
    /// What it shows ("Fader · Synth").
    pub title: String,
    /// The strip or VCA it drives and its automation mode; `None` on a
    /// Velocity Scale lane, or before the mixer is read.
    pub mode: Option<(ModeOwner, AutomationModeRow)>,
    /// How tall the lane is.
    pub height: f32,
    /// The track's last open lane (it has the + button).
    pub last: bool,
}

impl LaneHeader {
    /// The headers of the shown sequence's open lanes, in display order.
    /// No reads when no lane is open.
    pub fn all(d: &DocumentModel) -> Vec<LaneHeader> {
        let rows = d.arrange_rows();
        if rows.iter().all(DisplayRow::is_track) {
            return vec![];
        }
        let seq = d.selected_seq().unwrap_or(0);
        let targets = d.automation_targets();
        rows.iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let DisplayRow::Automation { lane, slot, target } = *r else {
                    return None;
                };
                Some(LaneHeader {
                    lane,
                    slot,
                    target,
                    title: targets.names.title(&target),
                    mode: d.lane_mode(target),
                    height: d.arrange_lane_height(seq, lane, slot),
                    last: rows.get(i + 1).is_none_or(DisplayRow::is_track),
                })
            })
            .collect()
    }
}

/// The open lanes' headers, the open lane menu's entries, and the tracks'
/// own row heights, in their order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaneHeaders {
    pub rows: Vec<LaneHeader>,
    pub menu: Option<Vec<HeaderEntry>>,
    pub heights: Vec<f32>,
}

/// The entries of lane menu `m`: the value picker's groups as submenus
/// (the lane's target checked, a target the track's other lanes show
/// disabled; "• " marks one the track automates, "(also on ‹track›)"
/// one another track does), or the automation modes of the strip (six) or
/// VCA (four) it drives, its own checked. `None` when the lane or what it
/// drives is gone.
fn lane_menu_entries(
    d: &DocumentModel,
    m: &LaneMenu,
    rows: &[LaneHeader],
) -> Option<Vec<HeaderEntry>> {
    let seq = d.selected_seq()?;
    let header = rows.iter().find(|h| (h.lane, h.slot) == (m.lane, m.slot))?;
    match m.kind {
        LaneMenuKind::Value => {
            let shown: Vec<AutomationTargetRow> = rows
                .iter()
                .filter(|h| h.lane == m.lane)
                .map(|h| h.target)
                .collect();
            let groups = d.lane_picker(seq, m.lane);
            Some(
                groups
                    .into_iter()
                    .map(|g| HeaderEntry::Submenu {
                        title: g.title,
                        enabled: true,
                        items: g
                            .entries
                            .into_iter()
                            .map(|e| {
                                let mut title = e.label;
                                if e.automated {
                                    title = format!("\u{2022} {title}");
                                }
                                if let Some(also) = e.also_on {
                                    title = format!("{title} ({also})");
                                }
                                let current = e.target == header.target;
                                HeaderEntry::item(
                                    title,
                                    current,
                                    current || !shown.contains(&e.target),
                                    HeaderAction::LaneTarget {
                                        seq,
                                        lane: m.lane,
                                        slot: m.slot,
                                        target: e.target,
                                    },
                                )
                            })
                            .collect(),
                    })
                    .collect(),
            )
        }
        LaneMenuKind::Mode => {
            let (owner, now) = header.mode?;
            let modes = match owner {
                ModeOwner::Strip(_) => &AutomationModes::ALL[..],
                ModeOwner::Vca(_) => &AutomationModes::VCA[..],
            };
            Some(
                modes
                    .iter()
                    .map(|&mode| {
                        HeaderEntry::item(
                            AutomationModes::title(mode),
                            mode == now,
                            true,
                            HeaderAction::AutomationMode { owner, mode },
                        )
                    })
                    .collect(),
            )
        }
    }
}

/// Whether a row this tall has room for the input meter under its
/// controls (Swift `LaneHeaderLayout.showsMeter(laneHeight:)`).
pub fn shows_meter(lane_height: f32) -> bool {
    lane_height >= 46.
}

/// What a header shows of its track's input, read before drawing (held
/// data only: no session call).
#[derive(Debug, Clone, PartialEq)]
pub struct HeaderInput {
    /// The input row's text after its arrow: "[⇠ <synth> · ]<input>".
    pub text: String,
    /// The synth whose return the track records.
    pub return_name: Option<String>,
    /// The input meter, while the track shows one.
    pub meter: Option<HeaderMeter>,
    /// The input is opening while this track meters.
    pub opening: bool,
}

/// A header's input meter as the poll left it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeaderMeter {
    /// 0…2, falling back slowly.
    pub level: f32,
    /// The clip mark is lit.
    pub clipped: bool,
    /// The input is still opening (the track is the mid colour, dimmed).
    pub opening: bool,
}

impl HeaderInput {
    /// Track `lane`'s input as `d` holds it.
    pub fn of(d: &DocumentModel, lane: &LaneRow) -> Self {
        let inputs = d.inputs();
        let badge = d.input_badge(lane);
        let title = LaneInputs::title_of(lane);
        let text = match &badge {
            Some(b) => format!("{b} \u{b7} {title}"),
            None => title,
        };
        let metered = inputs.shows_meter(lane);
        HeaderInput {
            text,
            return_name: d.input_return_name(lane),
            meter: metered.then(|| HeaderMeter {
                level: inputs.level(lane.id),
                clipped: inputs.is_clipped(lane.id),
                opening: inputs.opening(),
            }),
            opening: metered && inputs.opening(),
        }
    }

    /// Every shown track's, in order.
    pub fn all(d: &DocumentModel) -> Vec<HeaderInput> {
        d.visible_lanes().map(|l| HeaderInput::of(d, l)).collect()
    }

    /// No input known (a track drawn before its input was read).
    fn none(lane: &LaneRow) -> Self {
        HeaderInput {
            text: LaneInputs::title_of(lane),
            return_name: None,
            meter: None,
            opening: false,
        }
    }
}

/// The input meter's value in the tree: its level, and ", clipped" while
/// the clip mark is lit.
pub fn meter_value(m: &HeaderMeter) -> String {
    let level = format!("{:.2}", MixerMath::sanitized_peak(m.level));
    if m.clipped {
        format!("{level}, clipped")
    } else {
        level
    }
}

/// The start of a header's label (Swift `ArrangementA11y.kindName`).
pub fn kind_name(kind: TrackKindRow) -> &'static str {
    match kind {
        TrackKindRow::Audio => "Audio track",
        TrackKindRow::Instrument => "Instrument track",
        TrackKindRow::Midi => "MIDI track",
    }
}

/// The name a header shows (Swift `LaneHeaderLayout.nameText`):
/// "<name> · <playing take>" with more than one take.
pub fn name_text(lane: &LaneRow) -> String {
    if lane.takes.len() > 1
        && let Some(take) = lane.takes.iter().find(|t| t.id == lane.active_take_id)
    {
        return format!("{} \u{b7} {}", lane.name, take.name);
    }
    lane.name.clone()
}

/// The header's words after its kind (Swift `ArrangementA11y.header`).
/// `return_of`: the synth whose return the track records (its badge).
pub fn header(lane: &LaneRow, return_of: Option<&str>) -> String {
    // An audio track plays to an output path, not a MIDI destination.
    let routing = if lane.kind == TrackKindRow::Audio {
        format!(
            "output {}",
            lane.audio_out_name.as_deref().unwrap_or("none")
        )
    } else {
        lane.destination
            .clone()
            .unwrap_or_else(|| "no destination".into())
    };
    let mut parts = vec![name_text(lane), routing];
    if lane.mute {
        parts.push("muted".into());
    }
    if lane.solo {
        parts.push("soloed".into());
    }
    if lane.arm {
        parts.push("armed".into());
    }
    if lane.locked {
        parts.push("locked".into());
    }
    if lane.input.is_some() {
        parts.push(format!("input {}", LaneInputs::title_of(lane)));
    }
    if let Some(r) = return_of {
        parts.push(format!("recording the return of {r}"));
    }
    match lane.monitor {
        MonitorModeRow::Auto => {}
        MonitorModeRow::Input => parts.push("monitoring input".into()),
        MonitorModeRow::Off => parts.push("monitoring off".into()),
    }
    parts.join(", ")
}

/// A row's registry label (Swift `LaneHeaderView.accessibilityChildren`):
/// "<Kind> track, <header>", then ", input opening" while the input opens
/// and the track meters.
pub fn row_label(lane: &LaneRow, input: &HeaderInput) -> String {
    let opening = if input.opening { ", input opening" } else { "" };
    format!(
        "{}, {}{opening}",
        kind_name(lane.kind),
        header(lane, input.return_name.as_deref())
    )
}

/// The input row's text (Swift: "▾ [⇠ badge · ]<input>").
pub fn input_text(input: &HeaderInput) -> String {
    format!("\u{25BE} {}", input.text)
}

/// The tree label of an automation lane's header row: "Fader · Synth
/// lane of Chords".
pub fn lane_header_label(track: &str, title: &str) -> String {
    format!("{title} lane of {track}")
}

/// An `Rgba` fill as the `0xRRGGBB` the legend helpers take.
fn fill_rgb(c: gpui::Rgba) -> u32 {
    let ch = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (ch(c.r) << 16) | (ch(c.g) << 8) | ch(c.b)
}

/// The Automation button's help.
pub const AUTOMATION_HELP: &str = "Show or hide this track's automation lanes";

/// What the column draws.
pub struct HeadersState<'a> {
    pub lanes: &'a [LaneRow],
    /// The open automation lanes' headers, each under its track's row in
    /// display order, and the open lane menu's entries.
    pub lane_headers: &'a LaneHeaders,
    pub selected: &'a [u64],
    /// Each track's input, in `lanes`' order.
    pub inputs: &'a [HeaderInput],
    /// Each track's colour bar, in `lanes`' order (see [`lane_bars`]).
    pub bars: &'a [Option<Bar>],
    /// The open input picker: its track and rows.
    pub picker: Option<(u64, Vec<PickerRow>)>,
    /// The open header menu's entries (see [`TrackHeaders::menu_entries`]).
    pub menu: Option<Vec<HeaderEntry>>,
    /// The hidden tracks (`None`: none is).
    pub hidden: Option<HiddenState>,
    /// The rows' scroll, shared with the arrangement canvas.
    pub vertical_offset: f32,
    /// The band above the rows (the tempo lane when it shows, else 0),
    /// shared with the arrangement canvas.
    pub top_band: f32,
}

/// The type a header row draws in (Swift `LaneHeaderView.draw`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeaderType {
    /// The track's name: body, medium.
    pub name: TypeStyle,
    /// The input and routing rows: label, at the theme's weight.
    pub rows: TypeStyle,
    /// The monitor, M, S and R toggles: caption, bold.
    pub toggles: TypeStyle,
}

/// The header rows' type in `t`.
pub fn header_type(t: &Theme) -> HeaderType {
    let s = &t.type_scale;
    HeaderType {
        name: TypeStyle {
            size: s.body.size,
            weight: TypeWeight::Medium,
        },
        rows: s.label,
        toggles: TypeStyle {
            size: s.caption.size,
            weight: TypeWeight::Bold,
        },
    }
}

/// The lock's side, before a locked track's name.
const LOCK_SIDE: f32 = 13.;

/// A row's controls (Swift `LaneHeaderLayout.controls`): x, y from the
/// row's top, width, height.
pub(crate) mod place {
    pub const KIND: (f32, f32, f32, f32) = (8., 5., 16., 16.);
    pub const NAME: (f32, f32, f32, f32) = (28., 4., 61., 18.);
    /// The Automation button, between the name and the monitor button.
    pub const AUTOMATION: (f32, f32, f32, f32) = (92., 4., 18., 18.);
    pub const MONITOR: (f32, f32, f32, f32) = (113., 4., 18., 18.);
    pub const MUTE: (f32, f32, f32, f32) = (134., 4., 18., 18.);
    pub const SOLO: (f32, f32, f32, f32) = (155., 4., 18., 18.);
    pub const ARM: (f32, f32, f32, f32) = (176., 4., 18., 18.);
    pub const INPUT: (f32, f32, f32, f32) = (104., 24., 90., 17.);
    /// The routing row (`E/ArrangementLayout.swift:235`).
    pub const DESTINATION: (f32, f32, f32, f32) = (8., 24., 92., 17.);

    /// The input meter (3 high at 48 points and up, else 2 high a point
    /// higher, clear of the separator).
    pub fn meter(lane_height: f32) -> (f32, f32, f32, f32) {
        if lane_height >= 48. {
            (8., 43., 178., 3.)
        } else {
            (8., 42., 178., 2.)
        }
    }

    /// The clip mark at the meter's end.
    pub fn clip(lane_height: f32) -> (f32, f32, f32, f32) {
        let (_, y, _, h) = meter(lane_height);
        (189., y, 5., h)
    }

    /// An automation lane's header: the value picker and ✕ on the first
    /// line, the strip's mode and + on the second, indented under the
    /// track's name.
    pub const LANE_VALUE: (f32, f32, f32, f32) = (28., 4., 144., 18.);
    pub const LANE_CLOSE: (f32, f32, f32, f32) = (176., 4., 18., 18.);
    pub const LANE_MODE: (f32, f32, f32, f32) = (28., 24., 64., 17.);
    pub const LANE_ADD: (f32, f32, f32, f32) = (176., 24., 18., 17.);
}

/// A Co-Producer header row's wash: a flat accent fill over the row with a
/// 1-point accent line along its top and bottom, painted behind the
/// content and drawing no control.
fn wash() -> AnyElement {
    use crate::co_producer_mark::{WASH_LINE, line_colour, wash_colour};
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .bg(wash_colour())
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(WASH_LINE))
                .bg(line_colour()),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(px(WASH_LINE))
                .bg(line_colour()),
        )
        .into_any_element()
}

pub(crate) fn at(r: (f32, f32, f32, f32)) -> gpui::Div {
    div()
        .absolute()
        .left(px(r.0))
        .top(px(r.1))
        .w(px(r.2))
        .h(px(r.3))
}

/// The tempo lane's header: its name, in a band `height` tall over the
/// header column's top, recorded as a group.
fn tempo_header(
    height: f32,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let mut hs = scope.container();
    div()
        .relative()
        .h(px(height))
        .flex_none()
        .border_b_1()
        .border_color(colors::border())
        .child(hs.this("group", TEMPO_LANE_HEADER, true))
        .child(
            at(place::LANE_VALUE)
                .flex()
                .items_center()
                .text_size(px(header_type(crate::appearance::current()).rows.size))
                .child(TEMPO_LANE_HEADER),
        )
        .child(row_grip(
            RowEdge::Tempo,
            "tempo-grip".into(),
            &height_label(TEMPO_LANE_HEADER),
            height,
            &mut hs,
            cx,
        ))
        .child(hs.clip())
        .into_any_element()
}

/// The tempo lane header's name.
pub const TEMPO_LANE_HEADER: &str = "Tempo";

impl TrackHeaders {
    /// The column, drawn into document window `cx` (whose
    /// `track_headers` this is) and recorded in `scope`.
    pub fn render(
        &self,
        state: &HeadersState,
        scope: &mut RegistryScope,
        window: &Window,
        cx: &mut Context<DocumentWindow>,
    ) -> AnyElement {
        // The column stays put: a band as tall as the arrangement's ruler,
        // then the rows, moved by the vertical offset the canvas shares
        // (the wheel is the arrangement's). The group records the column
        // itself, the rows where they are drawn.
        let hidden = state.hidden.as_ref();
        let count = hidden.map(|h| hidden_list::count(h, self.hidden_open, scope, cx));
        let mut rows = div()
            .id("track-headers")
            .absolute()
            .left_0()
            .top(px(-state.vertical_offset))
            .w_full()
            .flex()
            .flex_col();
        for (i, lane) in state.lanes.iter().enumerate() {
            let selected = state.selected.contains(&lane.id);
            let input = state
                .inputs
                .get(i)
                .cloned()
                .unwrap_or_else(|| HeaderInput::none(lane));
            let picker = state
                .picker
                .as_ref()
                .filter(|(id, _)| *id == lane.id)
                .map(|(_, rows)| rows.clone());
            let bar = state.bars.get(i).copied().flatten();
            // Its open automation lanes' headers follow it, so the headers
            // stay level with the canvas's display rows.
            let headers: Vec<&LaneHeader> = state
                .lane_headers
                .rows
                .iter()
                .filter(|h| h.lane == lane.id)
                .collect();
            rows = rows.child(
                self.row(
                    lane,
                    &input,
                    bar,
                    picker,
                    state
                        .lane_headers
                        .heights
                        .get(i)
                        .copied()
                        .unwrap_or(ROW_HEIGHT),
                    (selected, !headers.is_empty()),
                    scope,
                    window,
                    cx,
                ),
            );
            for h in headers {
                rows = rows.child(self.lane_row(
                    lane,
                    h,
                    bar,
                    state.lane_headers.menu.as_ref(),
                    scope,
                    cx,
                ));
            }
        }
        rows = rows.child(self.add_row(scope, window, cx));
        let menu = match (&self.menu, &state.menu) {
            (Some(open), Some(entries)) => self.menu_elements(open, entries.clone(), scope, cx),
            _ => vec![],
        };
        let hidden_list = hidden
            .filter(|_| self.hidden_open)
            .map(|h| hidden_list::list(h, scope, window, cx));
        let column = div()
            .relative()
            .w(px(WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(colors::bar()))
            .text_color(rgb(colors::text()))
            .child(scope.this("group", "Track Headers", true))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .px(px(4.))
                    .h(px(RULER_HEIGHT))
                    .flex_none()
                    .border_b_1()
                    .border_color(colors::border())
                    .children(count)
                    .children(hidden_list.into_iter().flatten()),
            )
            // The tempo lane's header: a spacer as tall as the canvas's
            // band, which does not scroll, so the rows stay level.
            .when(state.top_band > 0., |c| {
                c.child(tempo_header(state.top_band, scope, cx))
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(rows)
                    .child(scope.clip()),
            )
            .children(menu);
        // The rows are the full 200 px; the line to the arrangement is
        // outside them.
        div()
            .flex()
            .flex_row()
            .h_full()
            .flex_none()
            .child(column)
            .child(div().w(px(1.)).h_full().bg(colors::border()))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        lane: &LaneRow,
        input: &HeaderInput,
        bar: Option<Bar>,
        picker: Option<Vec<PickerRow>>,
        height: f32,
        (selected, lanes_open): (bool, bool),
        scope: &mut RegistryScope,
        window: &Window,
        cx: &mut Context<DocumentWindow>,
    ) -> AnyElement {
        let id = lane.id;
        // The row is a container: its monitor button, input row and meter
        // are its children in the tree.
        let mut rs = scope.container();
        let renaming = self
            .rename
            .as_ref()
            .filter(|r| r.lane == id)
            .map(|r| r.field.clone());
        let (nx, _, nw, _) = place::NAME;
        let ty = header_type(crate::appearance::current());
        let name = match renaming {
            // The field, a little larger than the name (Swift
            // `insetBy(dx: -2, dy: -2)`).
            Some(field) => at((nx - 2., 2., nw + 4., 22.))
                .id(("track-name", id))
                .overflow_hidden()
                .text_color(rgb(colors::field_text()))
                .child(field),
            None => at(place::NAME)
                .id(("track-name", id))
                .flex()
                .items_center()
                .gap(px(4.))
                .overflow_hidden()
                .type_size(ty.name)
                .children(lane.locked.then(|| hidden_list::lock(LOCK_SIDE, &mut rs)))
                // The compact label takes its own width; the name keeps
                // the rest.
                .child(
                    // Under the pointer, the name in full.
                    with_help(
                        div()
                            .id(("track-name-text", id))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(name_text(lane)),
                        name_text(lane),
                    ),
                )
                .children(
                    lane.co_producer
                        .then(|| crate::co_producer_badge::compact_label(&mut rs)),
                )
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    let m = e.modifiers();
                    let extend = m.shift || m.secondary(cx);
                    if !control::is_channel_click() && e.click_count() >= 2 && !extend {
                        cx.stop_propagation();
                        this.begin_rename(id, window, cx);
                    }
                })),
        };
        let help = LaneInputs::monitor_help(lane.monitor);
        let monitor = with_help(
            at(place::MONITOR)
                .id(("monitor", id))
                .flex()
                .items_center()
                .justify_center()
                .round_sm()
                .type_size(ty.toggles)
                .cursor_pointer()
                .bg(rgb(monitor_colours(lane.monitor).0))
                .text_color(rgb(monitor_colours(lane.monitor).1))
                .child(LaneInputs::monitor_label(lane.monitor))
                .child(rs.control_with("button", help, true, Some(help), false))
                .on_click(cx.listener(move |this, _, _, cx| {
                    // The monitor button never changes the selection.
                    cx.stop_propagation();
                    this.cycle_monitor(id, cx);
                })),
            help,
        );
        let input_label = format!("Input of {}", lane.name);
        let mut input_row = at(place::INPUT)
            .id(("track-input", id))
            .flex()
            .items_center()
            .cursor_pointer()
            .type_size(ty.rows)
            .text_color(rgb(colors::dim()))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .child(input_text(input)),
            )
            .child(rs.control_with("menu", &input_label, true, Some(&input.text), false))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                // Swift: the press selects the track too, then the menu
                // opens.
                cx.stop_propagation();
                if !control::is_channel_click() {
                    let m = e.modifiers();
                    let extend = m.shift || m.secondary(cx);
                    this.select_track(id, extend, cx);
                }
                this.toggle_input_picker(id, cx);
            }));
        if let Some(rows) = picker {
            let weak = cx.entity().downgrade();
            let closing = weak.clone();
            let close: input_picker::Close = Rc::new(move |_, cx| {
                closing
                    .update(cx, |this, cx| {
                        this.track_headers_mut().input_picker = None;
                        cx.notify();
                    })
                    .ok();
            });
            let choose: input_picker::Choose = Rc::new(move |p: Picked, _, cx| {
                weak.update(cx, |this, cx| match p {
                    Picked::Input(c) => this.choose_input(id, &c, cx),
                    Picked::Mpe(c) => this.choose_mpe_input(id, &c, cx),
                })
                .ok();
            });
            input_row = input_row.children(input_picker::popup(
                "input-picker",
                rows,
                &mut rs,
                window,
                close,
                choose,
            ));
        }
        let routing = routing_picker::routing_row(
            lane,
            self.routing_picker
                .as_ref()
                .filter(|(l, _)| *l == id)
                .map(|(_, rows)| rows.as_slice()),
            &mut rs,
            window,
            cx,
        );
        // Its index is taken after the row's other controls', so theirs
        // (and their IDs) stay as they were.
        let automation_label = format!("Automation of {}", lane.name);
        let automation = with_help(
            at(place::AUTOMATION)
                .id(("automation", id))
                .flex()
                .items_center()
                .justify_center()
                .round_sm()
                .type_size(ty.toggles)
                .cursor_pointer()
                .bg(rgb(colors::button()))
                .text_color(rgb(if lanes_open {
                    colors::text()
                } else {
                    colors::dim()
                }))
                // A disclosure triangle: ▾ open, ▸ closed.
                .child(if lanes_open { "\u{25BE}" } else { "\u{25B8}" })
                .child(rs.control_with(
                    "button",
                    &automation_label,
                    true,
                    Some(if lanes_open { "on" } else { "off" }),
                    false,
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    // It never changes the selection.
                    cx.stop_propagation();
                    this.toggle_arrange_lanes(id, cx);
                })),
            AUTOMATION_HELP,
        );
        let row = div()
            .id(("track-row", id))
            .relative()
            .w_full()
            .h(px(height))
            .flex_none()
            .border_b_1()
            .border_color(colors::border())
            .when(selected, |d| {
                d.bg(crate::arrangement::with_alpha(
                    crate::arrangement::colors::selection(),
                    SELECTED_ALPHA,
                ))
            })
            .child(rs.this("button", &row_label(lane, input), true))
            // Behind the content: the flat wash and its two lines.
            .children(lane.co_producer.then(wash));
        // A Co-Producer row's content starts right of the edge.
        let shift = if lane.co_producer {
            crate::co_producer_badge::EDGE_WIDTH
        } else {
            0.
        };
        let mut inner = div()
            .absolute()
            .left(px(shift))
            .top_0()
            .w(px(WIDTH - shift))
            .h_full()
            .children(bar.map(|b| {
                let (x, y, w, h) = BAR;
                at((x, y, w, (height - h).max(0.))).bg(tokens().resolve(b))
            }))
            .child(
                at(place::KIND)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(colors::text()))
                    .child(icon(&rs, AppIcon::of_track(lane.kind), SIZE)),
            )
            .child(name)
            .child(monitor)
            .child(toggle(
                ("mute", id),
                place::MUTE,
                "M",
                lane.mute,
                tokens().state_mute,
                cx,
                move |this, cx| {
                    let mute = this.lane(id, cx).map(|l| !l.mute);
                    this.set_flags(id, mute, None, None, cx);
                },
            ))
            .child(toggle(
                ("solo", id),
                place::SOLO,
                "S",
                lane.solo,
                tokens().state_solo,
                cx,
                move |this, cx| {
                    let solo = this.lane(id, cx).map(|l| !l.solo);
                    this.set_flags(id, None, solo, None, cx);
                },
            ))
            .child(if lane.locked {
                dimmed_arm(id, selected, lane.co_producer).into_any_element()
            } else {
                toggle(
                    ("arm", id),
                    place::ARM,
                    "R",
                    lane.arm,
                    tokens().state_record,
                    cx,
                    move |this, cx| {
                        let arm = this.lane(id, cx).map(|l| !l.arm);
                        this.set_flags(id, None, None, arm, cx);
                    },
                )
                .into_any_element()
            })
            .child(routing)
            .child(input_row);
        if let Some(m) = input.meter.filter(|_| shows_meter(height)) {
            inner = inner.children(meter(lane, &m, height, &mut rs));
        }
        // Last, so the row's other children keep their order in the tree.
        let grip_label = height_label(&lane.name);
        let grip = row_grip(
            RowEdge::Track(id),
            ("track-grip", id).into(),
            &grip_label,
            height,
            &mut rs,
            cx,
        );
        let row = row.child(inner.child(automation).child(grip)).children(
            lane.co_producer
                .then(|| crate::co_producer_badge::edge(&mut rs)),
        );
        row.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                // The menu leaves the selection as it is (Ruling 11).
                cx.stop_propagation();
                this.open_header_menu(id, e.position, cx);
            }),
        )
        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
            if control::is_channel_click() {
                // Swift parity: the row's press toggles mute.
                let mute = this.lane(id, cx).map(|l| !l.mute);
                this.set_flags(id, mute, None, None, cx);
                return;
            }
            let m = e.modifiers();
            let extend = m.shift || m.secondary(cx);
            this.select_track(id, extend, cx);
        }))
        .into_any_element()
    }

    /// Lane `h`'s header row under track `lane`'s (whose colour bar it
    /// repeats): the value picker, ✕, the strip's automation mode (with
    /// one) and, on the track's last lane, +. `menu` is the open lane
    /// menu's entries.
    fn lane_row(
        &self,
        lane: &LaneRow,
        h: &LaneHeader,
        bar: Option<Bar>,
        menu: Option<&Vec<HeaderEntry>>,
        scope: &mut RegistryScope,
        cx: &mut Context<DocumentWindow>,
    ) -> AnyElement {
        let mut rs = scope.container();
        let (id, slot) = (lane.id, h.slot);
        let n = slot + 1;
        let ty = header_type(crate::appearance::current());
        let open = self
            .lane_menu
            .as_ref()
            .filter(|m| (m.lane, m.slot) == (id, slot));
        let view = cx.entity().downgrade();
        // The open menu of `kind`, under its face.
        let menu_of = |kind: LaneMenuKind, rs: &mut RegistryScope| -> Vec<AnyElement> {
            let (Some(open), Some(entries)) = (open.filter(|m| m.kind == kind), menu) else {
                return vec![];
            };
            let (opening, closing) = (view.clone(), view.clone());
            cascade(
                "lane-header-menu",
                cascade_entries(entries.clone(), &view, |v| {
                    v.track_headers_mut().lane_menu = None
                }),
                &open.open,
                None,
                Rc::new(move |path, _, cx| {
                    opening
                        .update(cx, |v, cx| {
                            if let Some(m) = v.track_headers_mut().lane_menu.as_mut() {
                                m.open = path;
                            }
                            cx.notify();
                        })
                        .ok();
                }),
                Rc::new(move |_, cx| {
                    closing
                        .update(cx, |v, cx| {
                            v.track_headers_mut().lane_menu = None;
                            cx.notify();
                        })
                        .ok();
                }),
                &mut rs.container(),
            )
        };
        let value_label = format!("Value of {} lane {n}", lane.name);
        let value_menu = menu_of(LaneMenuKind::Value, &mut rs);
        let value = at(place::LANE_VALUE)
            .id(("lane-value", (id << 8) | slot as u64))
            .flex()
            .items_center()
            .cursor_pointer()
            .type_size(ty.rows)
            .text_color(rgb(colors::text()))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(format!("\u{25BE} {}", h.title)),
            )
            .child(rs.control_with("menu", &value_label, true, Some(&h.title), false))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_lane_menu(id, slot, LaneMenuKind::Value, cx);
            }))
            .children(value_menu);
        let close_label = format!("Close {} lane {n}", lane.name);
        let close = at(place::LANE_CLOSE)
            .id(("lane-close", (id << 8) | slot as u64))
            .flex()
            .items_center()
            .justify_center()
            .round_sm()
            .type_size(ty.toggles)
            .cursor_pointer()
            .text_color(rgb(colors::dim()))
            .hover(|s| s.text_color(rgb(colors::text())))
            .child(icon(&rs, AppIcon::Close, SIZE))
            .child(rs.control("button", &close_label, true))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close_arrange_lane(id, slot, cx);
            }));
        let mode = h.mode.map(|(_, mode)| {
            let label = format!("Automation Mode of {} lane {n}", lane.name);
            let title = AutomationModes::title(mode);
            let fill = tokens().automation(mode);
            let items = menu_of(LaneMenuKind::Mode, &mut rs);
            at(place::LANE_MODE)
                .id(("lane-mode", (id << 8) | slot as u64))
                .flex()
                .items_center()
                .justify_center()
                .round_sm()
                .type_size(ty.toggles)
                .cursor_pointer()
                .bg(fill)
                .text_color(rgb(crate::appearance::legend_on(
                    crate::appearance::current(),
                    fill_rgb(fill),
                )))
                .child(title)
                .child(rs.control_with("menu", &label, true, Some(title), false))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_lane_menu(id, slot, LaneMenuKind::Mode, cx);
                }))
                .children(items)
        });
        let add = h.last.then(|| {
            let label = format!("Add Lane to {}", lane.name);
            at(place::LANE_ADD)
                .id(("lane-add", id))
                .flex()
                .items_center()
                .justify_center()
                .round_sm()
                .type_size(ty.toggles)
                .cursor_pointer()
                .text_color(rgb(colors::dim()))
                .hover(|s| s.text_color(rgb(colors::text())))
                .child("+")
                .child(rs.control("button", &label, true))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.add_arrange_lane(id, cx);
                }))
        });
        // A Co-Producer track's lane keeps the plain background and carries
        // only the edge; its content starts right of it.
        let shift = if lane.co_producer {
            crate::co_producer_badge::EDGE_WIDTH
        } else {
            0.
        };
        let inner = div()
            .absolute()
            .left(px(shift))
            .top_0()
            .w(px(WIDTH - shift))
            .h_full()
            .children(bar.map(|b| {
                let (x, y, w, hh) = BAR;
                at((x, y, w, (h.height - hh).max(0.))).bg(tokens().resolve(b))
            }))
            .child(value)
            .child(close)
            .children(mode)
            .children(add);
        div()
            .id(("lane-row", (id << 8) | slot as u64))
            .relative()
            .w_full()
            .h(px(h.height))
            .flex_none()
            .border_b_1()
            .border_color(colors::border())
            .child(rs.this("group", &lane_header_label(&lane.name, &h.title), true))
            .child(inner)
            .child(row_grip(
                RowEdge::Lane(id, h.target),
                ("lane-grip", (id << 8) | slot as u64).into(),
                &lane_height_label(&lane.name, &h.title),
                h.height,
                &mut rs,
                cx,
            ))
            .children(
                lane.co_producer
                    .then(|| crate::co_producer_badge::edge(&mut rs)),
            )
            .into_any_element()
    }

    /// The open header menu, at the press ("track-header-menu").
    fn menu_elements(
        &self,
        open: &HeaderMenu,
        entries: Vec<HeaderEntry>,
        scope: &mut RegistryScope,
        cx: &mut Context<DocumentWindow>,
    ) -> Vec<AnyElement> {
        let view = cx.entity().downgrade();
        let (opening, closing) = (view.clone(), view.clone());
        cascade(
            "track-header-menu",
            cascade_entries(entries, &view, |v| v.track_headers_mut().menu = None),
            &open.open,
            Some(open.at),
            Rc::new(move |path, _, cx| {
                opening
                    .update(cx, |v, cx| {
                        if let Some(m) = v.track_headers_mut().menu.as_mut() {
                            m.open = path;
                        }
                        cx.notify();
                    })
                    .ok();
            }),
            Rc::new(move |_, cx| {
                closing
                    .update(cx, |v, cx| {
                        v.track_headers_mut().menu = None;
                        cx.notify();
                    })
                    .ok();
            }),
            &mut scope.container(),
        )
    }

    fn add_row(
        &self,
        scope: &mut RegistryScope,
        window: &Window,
        cx: &mut Context<DocumentWindow>,
    ) -> AnyElement {
        let open = self.add_menu_open;
        let mut row = div()
            .id("add-track")
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .h(px(ROW_HEIGHT))
            .flex_none()
            .px(px(6.))
            .cursor_pointer()
            .text_color(rgb(colors::dim()))
            .hover(|s| s.text_color(rgb(colors::text())))
            .child("+ Add Track")
            .child(scope.control("button", "Add Track", true))
            .on_click(cx.listener(|this, _, _, cx| {
                if control::is_channel_click() {
                    // A menu would track modally: name the commands instead.
                    this.set_status(ADD_TRACK_ON_CHANNEL, cx);
                    return;
                }
                let headers = this.track_headers_mut();
                headers.add_menu_open = !headers.add_menu_open;
                cx.notify();
            }));
        if open {
            let size = window.viewport_size();
            row = row
                .child(
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id("add-track-backdrop")
                                .w(size.width)
                                .h(size.height)
                                .occlude()
                                .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                                    this.track_headers_mut().add_menu_open = false;
                                    cx.notify();
                                })),
                        ),
                    )
                    .with_priority(1),
                )
                .child(
                    div().absolute().top_full().left(px(6.)).child(
                        deferred(
                            anchored()
                                .snap_to_window()
                                .child(add_menu(&mut scope.container(), cx)),
                        )
                        .with_priority(2),
                    ),
                );
        }
        row.into_any_element()
    }
}

/// The height of the grip on a header's lower edge, clear of the header's
/// controls.
const LANE_GRIP: f32 = 6.;

/// What the grip of a lane header is called: "Fader · Synth lane of
/// Chords Height".
pub fn lane_height_label(track: &str, title: &str) -> String {
    height_label(&lane_header_label(track, title))
}

/// What the grip of the header `name` is called: "Chords Height".
pub fn height_label(name: &str) -> String {
    format!("{name} Height")
}

/// The grip `label` on the lower edge of a header `height` tall: a drag
/// sets how tall the row is, a double click sets the usual height again.
fn row_grip(
    edge: RowEdge,
    id: gpui::ElementId,
    label: &str,
    height: f32,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    div()
        .id(id)
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(px(LANE_GRIP))
        .block_mouse_except_scroll()
        .cursor_row_resize()
        .child(scope.control_with(
            "slider",
            label,
            true,
            Some(&format!("{} points", height as i64)),
            false,
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.lane_resize_begin(edge, e, cx);
            }),
        )
        // The drag's events are the window's: checked when they come, as
        // the pane dividers' are.
        .child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let moved = weak.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            moved
                                .update(cx, |this, cx| this.lane_resize_to(edge, e, cx))
                                .ok();
                        }
                    });
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                            weak.update(cx, |this, _| this.end_lane_resize()).ok();
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
}

/// The help of a locked track's R.
pub const ARM_LOCKED_HELP: &str = "A locked track cannot be recorded";

/// The R of a locked track: dimmed, and a click on it does nothing.
fn dimmed_arm(id: u64, selected: bool, co_producer: bool) -> impl IntoElement {
    let (fill, ink) = dimmed_arm_ink(selected, co_producer);
    with_help(
        at(place::ARM)
            .id(("arm", id))
            .flex()
            .items_center()
            .justify_center()
            .round_sm()
            .type_size(header_type(crate::appearance::current()).toggles)
            .bg(rgb(fill))
            .text_color(rgb(ink))
            .child("R")
            .on_click(|_, _, cx| cx.stop_propagation()),
        ARM_LOCKED_HELP,
    )
}

#[allow(clippy::too_many_arguments)]
fn toggle(
    id: (&'static str, u64),
    r: (f32, f32, f32, f32),
    text: &'static str,
    on: bool,
    on_color: u32,
    cx: &mut Context<DocumentWindow>,
    action: impl Fn(&mut DocumentWindow, &mut Context<DocumentWindow>) + 'static,
) -> impl IntoElement {
    at(r)
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .round_sm()
        .type_size(header_type(crate::appearance::current()).toggles)
        .cursor_pointer()
        .bg(rgb(if on { on_color } else { colors::button() }))
        // Lit: the key ink that reads on the fill; off: the secondary text
        // (Swift `LaneHeaderView.toggle`).
        .text_color(rgb(if on {
            crate::appearance::legend_on(crate::appearance::current(), on_color)
        } else {
            colors::dim()
        }))
        .child(text)
        .on_click(cx.listener(move |this, _, _, cx| {
            // The toggles never change the selection.
            cx.stop_propagation();
            action(this, cx);
        }))
}

/// The thin input meter and its clip mark (Swift `LaneHeaderView.meter`):
/// the meter background (the mid colour, dimmed, while the input opens),
/// the level in the low colour, and the clip mark lit in the clip colour.
fn meter(
    lane: &LaneRow,
    m: &HeaderMeter,
    lane_height: f32,
    scope: &mut RegistryScope,
) -> [AnyElement; 2] {
    let t = tokens();
    let track = if m.opening {
        let mut c = rgb(t.meter_mid);
        c.a = 0.5;
        c
    } else {
        rgb(t.meter_background)
    };
    let fill = MixerMath::meter_fill(m.level) as f32;
    let r = place::meter(lane_height);
    let label = format!("Input level of {}", lane.name);
    let bar = at(r)
        .bg(track)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .h_full()
                .w(px(r.2 * fill))
                .bg(rgb(t.meter_low)),
        )
        .child(scope.control_with("level", &label, true, Some(&meter_value(m)), false))
        .into_any_element();
    let clip = at(place::clip(lane_height))
        .bg(rgb(if m.clipped {
            t.meter_clip
        } else {
            t.meter_background
        }))
        .into_any_element();
    [bar, clip]
}

fn add_menu(scope: &mut RegistryScope, cx: &mut Context<DocumentWindow>) -> AnyElement {
    let mut list = div()
        .id("add-track-menu")
        .occlude()
        .flex()
        .flex_col()
        .min_w(px(200.))
        .py_1()
        .bg(rgb(colors::list()))
        .border_1()
        .border_color(colors::border())
        .round_md()
        .shadow_md()
        .text_color(rgb(colors::text()));
    for (row, (title, id, kind)) in ADD_TRACK_ITEMS.into_iter().enumerate() {
        list = list.child(
            div()
                .id(("add-track-item", row))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .px_3()
                .py_1()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(colors::button())))
                .child(crate::icons::menu_icon(scope, AppIcon::of_track(kind)))
                .child(title)
                .child(scope.control("menuitem", title, true))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.track_headers_mut().add_menu_open = false;
                    window.dispatch_action(Box::new(RunCommand::new(id)), cx);
                    cx.notify();
                })),
        );
    }
    list.into_any_element()
}

impl DocumentWindow {
    /// The Automation button: opens or closes track `lane`'s lanes. The
    /// mixer is made now, once, if none was read yet (the lane headers
    /// show the strip's mode).
    pub(crate) fn toggle_arrange_lanes(&mut self, lane: u64, cx: &mut Context<Self>) {
        self.track_headers_mut().lane_menu = None;
        self.with_model(cx, |d| {
            d.ensure_mixer();
            if let Some(seq) = d.selected_seq() {
                d.toggle_arrange_lanes(seq, lane);
            }
        });
        cx.notify();
    }

    /// A press on the grip of `edge`: a double click sets the usual height
    /// again, a single one begins a drag.
    fn lane_resize_begin(&mut self, edge: RowEdge, e: &MouseDownEvent, cx: &mut Context<Self>) {
        self.track_headers_mut().lane_resize = None;
        if e.click_count >= 2 {
            self.with_model(cx, |d| {
                if let Some(seq) = d.selected_seq() {
                    edge.set_height(d, seq, edge.usual());
                }
            });
            self.arrange_rows_changed(cx);
            return;
        }
        let from = f32::from(e.position.y);
        let drag = self
            .read_model(cx, |d| {
                let seq = d.selected_seq()?;
                Some(LaneResize {
                    seq,
                    edge,
                    height: edge.height(d, seq)?,
                    from,
                })
            })
            .flatten();
        self.track_headers_mut().lane_resize = drag;
    }

    /// The pointer moved while the grip of `edge` may be held.
    fn lane_resize_to(&mut self, edge: RowEdge, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.track_headers().lane_resize.filter(|d| d.edge == edge) else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            // The release went unseen: the row stays as it is.
            self.end_lane_resize();
            return;
        }
        let height = drag.height + f32::from(e.position.y) - drag.from;
        let changed = self.with_model(cx, |d| {
            // Another sequence shows, or the held row is gone.
            if d.selected_seq() != Some(drag.seq) {
                return false;
            }
            let Some(was) = edge.height(d, drag.seq) else {
                return false;
            };
            edge.set_height(d, drag.seq, height);
            edge.height(d, drag.seq) != Some(was)
        });
        if changed == Some(true) {
            self.arrange_rows_changed(cx);
        }
    }

    /// The grip was let go, or the window lost the keyboard: the lane
    /// stays as tall as it is.
    pub(crate) fn end_lane_resize(&mut self) {
        self.track_headers_mut().lane_resize = None;
    }

    /// The rows' heights changed: the scroll stays in the content.
    fn arrange_rows_changed(&mut self, cx: &mut Context<Self>) {
        self.read_arrange_rows(cx);
        let rows = self.shown_rows(cx);
        self.clamp_arrangement(rows);
        cx.notify();
    }

    /// + in a lane header: track `lane` gets another lane.
    pub(crate) fn add_arrange_lane(&mut self, lane: u64, cx: &mut Context<Self>) {
        self.track_headers_mut().lane_menu = None;
        self.with_model(cx, |d| {
            if let Some(seq) = d.selected_seq() {
                d.add_arrange_lane(seq, lane);
            }
        });
        cx.notify();
    }

    /// ✕ in a lane header: lane `slot` of track `lane` hides (its events
    /// stay).
    pub(crate) fn close_arrange_lane(&mut self, lane: u64, slot: usize, cx: &mut Context<Self>) {
        self.track_headers_mut().lane_menu = None;
        self.with_model(cx, |d| {
            if let Some(seq) = d.selected_seq() {
                d.close_arrange_lane(seq, lane, slot);
            }
        });
        cx.notify();
    }

    /// Opens lane `slot` of track `lane`'s `kind` menu, closing the
    /// column's other menus, or closes it when it is open.
    pub(crate) fn toggle_lane_menu(
        &mut self,
        lane: u64,
        slot: usize,
        kind: LaneMenuKind,
        cx: &mut Context<Self>,
    ) {
        let headers = self.track_headers_mut();
        let was = headers
            .lane_menu
            .as_ref()
            .is_some_and(|m| (m.lane, m.slot, m.kind) == (lane, slot, kind));
        headers.lane_menu = (!was).then(|| LaneMenu {
            lane,
            slot,
            kind,
            open: vec![],
        });
        headers.add_menu_open = false;
        headers.input_picker = None;
        headers.routing_picker = None;
        headers.menu = None;
        headers.hidden_open = false;
        cx.notify();
    }

    /// The monitor button: the track's next mode (one undo step).
    pub(crate) fn cycle_monitor(&mut self, lane: u64, cx: &mut Context<Self>) {
        let Some(l) = self.lane(lane, cx) else { return };
        self.with_model(cx, |d| d.cycle_lane_monitor(&l));
    }

    /// Opens track `lane`'s header menu at window point `at`, closing the
    /// column's other menus.
    pub(crate) fn open_header_menu(
        &mut self,
        lane: u64,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let headers = self.track_headers_mut();
        headers.menu = Some(HeaderMenu {
            lane,
            at,
            open: vec![],
        });
        headers.add_menu_open = false;
        headers.input_picker = None;
        headers.routing_picker = None;
        headers.hidden_open = false;
        // Colour ▸ needs the mixer's strips: made now, once, if no mixer
        // was drawn yet (never while drawing).
        self.with_model(cx, |d| {
            d.ensure_mixer();
        });
        cx.notify();
    }

    /// Opens track `lane`'s input picker (reading the sources again, off
    /// the UI thread), or closes it when it is open.
    pub(crate) fn toggle_input_picker(&mut self, lane: u64, cx: &mut Context<Self>) {
        let headers = self.track_headers_mut();
        if headers.input_picker == Some(lane) {
            headers.input_picker = None;
        } else {
            headers.input_picker = Some(lane);
            headers.add_menu_open = false;
            headers.routing_picker = None;
            headers.hidden_open = false;
            self.refresh_inputs(cx);
        }
        cx.notify();
    }

    /// A picker's choice for track `lane` (nothing when it is the input
    /// now; a refusal is the status line).
    pub(crate) fn choose_input(&mut self, lane: u64, choice: &InputChoice, cx: &mut Context<Self>) {
        let Some(l) = self.lane(lane, cx) else { return };
        self.with_model(cx, |d| d.choose_input(choice, &l));
    }

    /// An MPE Input choice for track `lane` of the shown sequence, over
    /// the track's setting now (`choose_mpe_input`).
    pub(crate) fn choose_mpe_input(&mut self, lane: u64, c: &MpeChoice, cx: &mut Context<Self>) {
        self.with_model(cx, |d| {
            if let Some(seq) = d.selected_seq() {
                mpe::choose_mpe_input(d, seq, lane, c);
            }
        });
    }
}
