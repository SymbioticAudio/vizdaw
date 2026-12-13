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
//! Colour ▸ and, on a Co-Producer track, Make Mine) and leaves the
//! selection as it is (Swift `menu(for:)`, `E/LaneHeaderView.swift:378-
//! 385`). Its picks act on this window's document.

use crate::appearance::ThemedCorners as _;
use gpui::prelude::FluentBuilder;
use std::rc::Rc;

use core_control::registry::ArgValue;
use gpui::{
    AnyElement, ClickEvent, Context, Entity, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled, Subscription,
    WeakEntity, Window, anchored, deferred, div, point, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::arrangement::DisplayRow;
use vizdaw_app::commands;
use vizdaw_app::destination_sheets::synth_of;
use vizdaw_app::lane_inputs::{InputChoice, LaneInputs};
use vizdaw_app::mixer::MixerMath;
use vizdaw_app::mixer::StripPalette;
use vizdaw_app::take_commands::{self, takes_menu};
use vizdaw_app::theme::{Theme, TypeStyle, TypeWeight};
use vizdaw_app::track_routing::RoutingRow;
use vizdaw_app::track_routing::mpe::{self, MpeChoice};
use vizdaw_app::view::StripFocus;
use vizdaw_ffi::edit::MonitorModeRow;
use vizdaw_ffi::mixer::{DestRow, StripRow, SwatchRow};
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::tracks::TrackKindRow;

use crate::cascade_menu::{CascadeEntry, cascade};
use crate::control;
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
const SELECTED_ALPHA: f32 = 0.22;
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
    MakeMine {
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
/// [`takes_menu`] says. Built from the row held: no session call.
pub fn takes_entries(seq: u64, lane: &LaneRow) -> HeaderEntry {
    let menu = takes_menu(lane);
    let id = lane.id;
    let take = menu.playing.as_ref().map_or(lane.active_take_id, |p| p.0);
    let mut items: Vec<HeaderEntry> = menu
        .takes
        .iter()
        .map(|(t, name, playing)| {
            HeaderEntry::item(
                name.clone(),
                *playing,
                true,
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
        menu.rename_enabled,
        HeaderAction::RenameTake {
            seq,
            lane: id,
            take,
        },
    ));
    items.push(HeaderEntry::item(
        menu.delete_title,
        false,
        menu.delete_enabled,
        HeaderAction::DeleteTake {
            seq,
            lane: id,
            take,
        },
    ));
    HeaderEntry::Submenu {
        title: "Takes".into(),
        enabled: true,
        items,
    }
}

/// Track `lane`'s header menu (Swift `laneMenu`,
/// `E/LaneHeaderView.swift:387-419`): Track Synth… and Edit Destination…
/// (each enabled when the track plays an external destination) and New
/// MIDI Destination… (always enabled; `:396-407`), then Takes ▸, a
/// separator, Colour ▸ (None, a separator and the eight swatches, the
/// strip's checked; disabled when the track plays through no strip,
/// `:432-453`), then, on a Co-Producer track, a separator and Make Mine.
/// Pure: built from the rows `d` holds.
pub fn header_menu(
    d: &DocumentModel,
    lane: &LaneRow,
    strips: &[StripRow],
    dests: &[DestRow],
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
    let mut out = vec![
        HeaderEntry::item(
            "Track Synth\u{2026}",
            false,
            synth.is_some(),
            HeaderAction::TrackSynth { seq, lane: lane.id },
        ),
        HeaderEntry::item(
            "Edit Destination\u{2026}",
            false,
            synth.is_some(),
            HeaderAction::EditDestination {
                dest: synth.as_ref().map_or(0, |d| d.id),
            },
        ),
        HeaderEntry::item(
            "New MIDI Destination\u{2026}",
            false,
            true,
            HeaderAction::NewDestination { seq, lane: lane.id },
        ),
        takes_entries(seq, lane),
        HeaderEntry::Separator,
        colour,
    ];
    if lane.co_producer {
        out.push(HeaderEntry::Separator);
        out.push(HeaderEntry::item(
            "Make Mine",
            false,
            true,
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
            HeaderAction::MakeMine { seq, lane } => {
                view.with_model(cx, |d| commands::make_mine_track(d, seq, lane).ok());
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
    /// holds (`None`: none open, or its track is gone).
    pub(crate) fn menu_entries(&self, d: &DocumentModel) -> Option<Vec<HeaderEntry>> {
        let menu = self.menu.as_ref()?;
        let lane = d.lanes().iter().find(|l| l.id == menu.lane)?;
        Some(match d.mixer() {
            Some(m) => header_menu(d, lane, &m.snapshot().strips, m.destinations()),
            None => header_menu(d, lane, &[], &[]),
        })
    }

    /// The open picker's rows for `d`'s track (`None`: none open, or its
    /// track is gone).
    pub(crate) fn picker_rows(&self, d: &DocumentModel) -> Option<(u64, Vec<PickerRow>)> {
        let id = self.input_picker?;
        let lane = d.lanes().iter().find(|l| l.id == id)?;
        Some((
            id,
            input_picker::rows(d.inputs().input_menu(lane), lane.input.as_ref()),
        ))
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
        d.lanes().iter().map(|l| HeaderInput::of(d, l)).collect()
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

/// What the column draws.
pub struct HeadersState<'a> {
    pub lanes: &'a [LaneRow],
    /// The display rows: each track, then its open automation lanes (an
    /// automation lane's row is blank here until the lanes are drawn).
    pub rows: &'a [DisplayRow],
    pub selected: &'a [u64],
    /// Each track's input, in `lanes`' order.
    pub inputs: &'a [HeaderInput],
    /// Each track's colour bar, in `lanes`' order (see [`lane_bars`]).
    pub bars: &'a [Option<Bar>],
    /// The open input picker: its track and rows.
    pub picker: Option<(u64, Vec<PickerRow>)>,
    /// The open header menu's entries (see [`TrackHeaders::menu_entries`]).
    pub menu: Option<Vec<HeaderEntry>>,
    /// The rows' scroll, shared with the arrangement canvas.
    pub vertical_offset: f32,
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

/// A row's controls (Swift `LaneHeaderLayout.controls`): x, y from the
/// row's top, width, height.
pub(crate) mod place {
    pub const KIND: (f32, f32, f32, f32) = (8., 5., 16., 16.);
    pub const NAME: (f32, f32, f32, f32) = (28., 4., 81., 18.);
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
}

pub(crate) fn at(r: (f32, f32, f32, f32)) -> gpui::Div {
    div()
        .absolute()
        .left(px(r.0))
        .top(px(r.1))
        .w(px(r.2))
        .h(px(r.3))
}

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
            rows = rows.child(self.row(lane, &input, bar, picker, selected, scope, window, cx));
            // Its open automation lanes' rows follow it, so the headers stay
            // level with the canvas's display rows.
            let open = state
                .rows
                .iter()
                .skip_while(|r| **r != DisplayRow::Track { lane: lane.id })
                .skip(1)
                .take_while(|r| !r.is_track())
                .count();
            for _ in 0..open {
                rows = rows.child(div().w_full().h(px(ROW_HEIGHT)).flex_none());
            }
        }
        rows = rows.child(self.add_row(scope, window, cx));
        let menu = match (&self.menu, &state.menu) {
            (Some(open), Some(entries)) => self.menu_elements(open, entries.clone(), scope, cx),
            _ => vec![],
        };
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
                    .h(px(RULER_HEIGHT))
                    .flex_none()
                    .border_b_1()
                    .border_color(colors::border()),
            )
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
        selected: bool,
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
                // The name gives the badge its room (Swift
                // `LaneHeaderView`: `SIDE` and 4 points).
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(name_text(lane)),
                )
                .children(
                    lane.co_producer
                        .then(|| crate::co_producer_badge::badge(&mut rs)),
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
        let mut row = div()
            .id(("track-row", id))
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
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
            .children(bar.map(|b| {
                let (x, y, w, h) = BAR;
                at((x, y, w, (ROW_HEIGHT - h).max(0.))).bg(tokens().resolve(b))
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
            .child(toggle(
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
            ))
            .child(routing)
            .child(input_row);
        if let Some(m) = input.meter.filter(|_| shows_meter(ROW_HEIGHT)) {
            row = row.children(meter(lane, &m, ROW_HEIGHT, &mut rs));
        }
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
