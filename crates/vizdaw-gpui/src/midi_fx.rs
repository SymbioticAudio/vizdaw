//! The strip's MIDI FX section (Swift `StripMidiFx`, `MidiFxSlot`,
//! `InputFxSettings`, plan 5g-1 Task 9, Ruling 16): under the heading, one
//! slot per effect of the chain of the track the strip edits, then "+"
//! while the chain holds fewer than 8.
//!
//! - A slot is an insert's face: the bypass dot (its own button), the
//!   title (struck through while bypassed) and the settings in one line. A
//!   click on it shows its settings popover; the dot is a plain toggle. A
//!   right-click opens its menu: Change To, Bypass, Remove.
//! - "+" pops up the effect menu under it; with the control channel on,
//!   neither it nor a slot opens anything (the status line says so, the
//!   model's rule).
//! - The popover's top row is the effect's title, the Bypass toggle and
//!   Remove; the effect's controls follow ([`settings`]). It shows only
//!   while its track is the open one (slice 10r pre-flight F3).
//! - A slot is dragged to another place as an insert is: lifted, the place
//!   it would land at marked, one reorder at the drop ([`FxDrag`]). Its
//!   release is no click: it opens no popover and flips no bypass.
//!
//! Every click first makes its own strip's track the open one ([`focus`]),
//! so an edit never lands on a previously focused track's chain, and the
//! slots are drawn and hit at the heights of the same chain
//! ([`RowHeights::midi_fx`] over `chain.len()`). A held slider's draft
//! shows in its slot ([`DocumentModel::midi_fx_chain`]).

pub(crate) mod settings;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, StatefulInteractiveElement, Styled, WeakEntity, Window,
    anchored, deferred, div, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::input_fx::{
    InputFxName, MAX_EFFECTS, default_kind, heading_title, is_lit, summary, title,
};
use vizdaw_app::mixer::MixerPlacement;
use vizdaw_app::mixer::layout::{RowHeights, StripLayout};
use vizdaw_ffi::edit::FxActsOnRow;
use vizdaw_ffi::input_fx::InputFxRow;
use vizdaw_ffi::snapshot::LaneRow;

use crate::control::channel_on;
use crate::controls::MixerRef;
use crate::icons;
use crate::mixer_view::{
    FxDrag, MenuEntry, MixerView, StripMenu, at, drop_mark, heading_lit, popup,
};
use crate::registry::RegistryScope;
use crate::strip_palette::tokens;
use crate::transport_bar::colors;

/// The popover's width (`S/InputFxSettings.swift:28`).
const POPOVER_WIDTH: f32 = 260.;
/// The popover's distance from the window's edges at least.
const MARGIN: f32 = 8.;
/// A dragged slot, lifted: drawn at this opacity with the accent edge.
const LIFTED: f32 = 0.6;
/// The bypass dot's size and its hit area's width.
const DOT: f32 = 6.;
const DOT_HIT: f32 = 20.;

/// The track a section edits, as it shows it: the same lookup that sized
/// the row.
#[derive(Debug, Clone)]
pub(crate) struct FxLane {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) chain: Vec<InputFxRow>,
    /// An effect that is not bypassed is in the chain.
    pub(crate) lit: bool,
    /// What the chain acts on.
    pub(crate) acts_on: FxActsOnRow,
}

impl FxLane {
    /// `l` as `d` shows it: a held slider's draft in its row.
    pub(crate) fn of(d: &DocumentModel, l: &LaneRow) -> Self {
        FxLane {
            id: l.id,
            name: l.name.clone(),
            chain: d.midi_fx_chain(l),
            lit: is_lit(l),
            acts_on: l.fx_acts_on,
        }
    }
}

/// What a strip's section is: its track (none: disabled, with the "+"'s
/// help), where its settings popover keys and its name.
pub(crate) struct Fx {
    pub(crate) lane: Result<FxLane, &'static str>,
    pub(crate) key: u64,
    pub(crate) name: String,
}

impl Fx {
    pub(crate) fn lane_id(&self) -> Option<u64> {
        self.lane.as_ref().ok().map(|l| l.id)
    }
}

/// Makes `lane` the open track unless it already is (a second click on the
/// same track keeps its selection and popover).
fn focus(d: &mut DocumentModel, lane: u64) {
    if d.input_fx().lane() != Some(lane) {
        d.midi_fx_open(lane);
    }
}

/// The section, to fill its row (`RowHeights::midi_fx(chain.len())`).
pub(crate) fn section(
    x: &Fx,
    view: &Entity<MixerView>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let mixer = view.read(cx).mixer.clone();
    let p = mixer.placement;
    let label = format!(
        "MIDI FX of {}",
        x.lane.as_ref().map_or(&x.name, |l| &l.name)
    );
    let lit = x.lane.as_ref().is_ok_and(|l| l.lit);
    let gap = RowHeights::PART_GAP;
    let top = |i: usize| RowHeights::HEADING + gap + i as f64 * (RowHeights::SLOT + gap);
    let acts_on = x.lane.as_ref().map_or(FxActsOnRow::Input, |l| l.acts_on);
    let mut out = div()
        .relative()
        .size_full()
        .child(heading_lit(heading_title(acts_on), lit).when(
            acts_on == FxActsOnRow::Playback,
            |h| {
                // The chain acts on playback: the transport Play icon.
                h.child(
                    div()
                        .ml(px(4.))
                        .child(icons::icon(scope, AppIcon::Play, icons::SMALL)),
                )
            },
        ))
        .child(scope.control_with(
            "group",
            &label,
            true,
            Some(if lit { "on" } else { "off" }),
            false,
        ));
    let inner = StripLayout::inner();
    let lane = match &x.lane {
        Ok(lane) => lane,
        Err(help) => {
            let face = plus_face(x.key, "Add a MIDI effect", None, help, scope, |_, _| {});
            return out
                .child(at(0., top(0), inner, RowHeights::ADD).child(face))
                .into_any_element();
        }
    };
    out = out.child(mode_toggle(view, x.key, lane, scope, cx));
    // A slot of this section dragged: lifted, and the place it would
    // land at marked.
    let drag = view
        .read(cx)
        .fx_drag()
        .filter(|d| d.key == x.key && d.lane == lane.id)
        .and_then(|d: FxDrag| d.over.map(|to| (d.from, to)));
    for (i, row) in lane.chain.iter().enumerate() {
        let lifted = drag.is_some_and(|(from, _)| from == i);
        let el = slot(view, x.key, lane, i, row, lifted, p, scope, window, cx);
        out = out.child(at(0., top(i), inner, RowHeights::SLOT).child(el));
    }
    if let Some((from, to)) = drag.filter(|(from, to)| from != to) {
        out = out.child(drop_mark(from, to, top));
    }
    if lane.chain.len() < MAX_EFFECTS {
        let (id, key) = (lane.id, x.key);
        let (mx, weak) = (mixer.clone(), view.downgrade());
        let face = plus_face(
            key,
            &format!("Add a MIDI effect to {}", lane.name),
            Some(StripMenu::MidiFx),
            "Add a MIDI effect",
            scope,
            move |_, cx| {
                let on = channel_on(cx);
                let opens = mx
                    .with(cx, |_, d| d.midi_fx_click_empty(id, on))
                    .unwrap_or(false);
                if opens {
                    weak.update(cx, |v, cx| v.open_fx_menu(key, StripMenu::MidiFx, id, cx))
                        .ok();
                }
            },
        );
        let mut holder = at(0., top(lane.chain.len()), inner, RowHeights::ADD).child(face);
        if view.read(cx).menu == Some((key, StripMenu::MidiFx)) {
            holder = holder.children(popup(
                view,
                "mixer-midi-fx-menu",
                effect_entries(&mixer, id),
                scope,
                window,
                cx,
            ));
        }
        out = out.child(holder);
    }
    out.into_any_element()
}

/// The Input/Playback toggle at the heading's right edge: a click flips
/// what the chain acts on. Its face names the mode the chain has now.
fn mode_toggle(
    view: &Entity<MixerView>,
    key: u64,
    lane: &FxLane,
    scope: &mut RegistryScope,
    cx: &App,
) -> AnyElement {
    let t = tokens();
    let playback = lane.acts_on == FxActsOnRow::Playback;
    let label = format!("MIDI FX mode of {}", lane.name);
    let help = if playback {
        "MIDI effects act on playback: click for live input"
    } else {
        "MIDI effects act on live input: click for playback"
    };
    let (id, mixer) = (lane.id, view.read(cx).mixer.clone());
    let next = if playback {
        FxActsOnRow::Input
    } else {
        FxActsOnRow::Playback
    };
    let el = div()
        .id(gpui::ElementId::Name(format!("midi-fx-mode:{key}").into()))
        .absolute()
        .top_0()
        .right_0()
        .h(px(RowHeights::HEADING as f32))
        .px(px(4.))
        .flex()
        .items_center()
        .rounded(px(t.radius))
        .text_size(px(9.))
        .text_color(rgb(if playback { t.accent } else { t.text_secondary }))
        .cursor_pointer()
        .child(if playback { "Playback" } else { "Input" })
        .child(scope.control_with(
            "button",
            &label,
            true,
            Some(if playback { "playback" } else { "input" }),
            false,
        ))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            mixer.with(cx, |_, d| d.midi_fx_set_acts_on(id, next));
        });
    crate::sheet_host::with_help(el, help.to_owned()).into_any_element()
}

/// The effect menu: one item per effect, each adding its default to the
/// chain of `lane`.
fn effect_entries(mixer: &MixerRef, lane: u64) -> Vec<MenuEntry> {
    InputFxName::ALL
        .iter()
        .map(|&n| {
            let mx = mixer.clone();
            MenuEntry::item(title(&default_kind(n)), move |_, cx| {
                mx.with(cx, |_, d| {
                    focus(d, lane);
                    d.midi_fx_add(n);
                });
            })
        })
        .collect()
}

/// Effect `i`'s right-click menu: Change To ▸ (each effect; its own is
/// checked), Bypass or Turn On, Remove.
fn slot_entries(mixer: &MixerRef, lane: u64, i: usize, row: &InputFxRow) -> Vec<MenuEntry> {
    let name = title(&row.kind);
    let change = InputFxName::ALL
        .iter()
        .map(|&n| {
            let mx = mixer.clone();
            let to = title(&default_kind(n));
            MenuEntry::item(to, move |_, cx| {
                mx.with(cx, |_, d| {
                    focus(d, lane);
                    d.midi_fx_replace(i, n);
                });
            })
            .checked(to == name)
        })
        .collect();
    let (bypassing, removing) = (mixer.clone(), mixer.clone());
    vec![
        MenuEntry::submenu("Change To", true, change),
        MenuEntry::item(
            if row.bypass { "Turn On" } else { "Bypass" },
            move |_, cx| {
                bypassing.with(cx, |_, d| d.midi_fx_toggle_bypass(i, lane));
            },
        ),
        MenuEntry::Separator,
        MenuEntry::item(format!("Remove {name}"), move |_, cx| {
            removing.with(cx, |_, d| {
                focus(d, lane);
                d.midi_fx_remove(i);
            });
        }),
    ]
}

/// The dashed "+" (Swift `StripAddFace`), a `button` labelled `label`;
/// enabled when `menu` is given.
fn plus_face(
    key: u64,
    label: &str,
    menu: Option<StripMenu>,
    help: &str,
    scope: &mut RegistryScope,
    click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = tokens();
    let enabled = menu.is_some();
    let mut face = div()
        .id(gpui::ElementId::Name(format!("midi-fx-add:{key}").into()))
        .relative()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(t.radius))
        .border_1()
        .border_dashed()
        .border_color(t.separator)
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if enabled {
            t.text_secondary
        } else {
            colors::disabled()
        }))
        .child("+")
        .child(scope.control("button", label, enabled));
    if enabled {
        face = face.cursor_pointer().on_click(move |_, window, cx| {
            click(window, cx);
            cx.stop_propagation();
        });
    }
    crate::sheet_host::with_help(face, help.to_owned()).into_any_element()
}

/// Slot `i`: the dot, the title and the summary; the settings popover
/// hangs under it while it shows them. A press may drag it (`lifted`
/// while it is dragged).
#[allow(clippy::too_many_arguments)]
fn slot(
    view: &Entity<MixerView>,
    key: u64,
    lane: &FxLane,
    i: usize,
    row: &InputFxRow,
    lifted: bool,
    p: MixerPlacement,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = tokens();
    let mixer = view.read(cx).mixer.clone();
    let name = title(&row.kind);
    let text = summary(&row.kind);
    let face_label = format!("{name}, {text}");
    let id = lane.id;
    // The bypass dot, its own button.
    let dot_label = if row.bypass {
        format!("Turn {name} on")
    } else {
        format!("Bypass {name}")
    };
    let (dot_mixer, dot_view) = (mixer.clone(), view.downgrade());
    let dot = div()
        .id(gpui::ElementId::Name(
            format!("midi-fx-dot:{key}:{i}").into(),
        ))
        .relative()
        .flex_none()
        .w(px(DOT_HIT))
        .h(px(RowHeights::SLOT as f32))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(div().size(px(DOT)).rounded_full().bg(rgb(if row.bypass {
            t.text_disabled
        } else {
            t.state_play
        })))
        .child(scope.control("button", &dot_label, true))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            if dragged(&dot_view, cx) {
                return;
            }
            dot_mixer.with(cx, |_, d| d.midi_fx_toggle_bypass(i, id));
        });
    let dot = crate::sheet_host::with_help(dot, dot_label.clone());
    let mut title_el = div()
        .flex_none()
        .whitespace_nowrap()
        .text_size(px(10.))
        .text_color(rgb(t.text_primary))
        .child(name);
    if row.bypass {
        title_el = title_el.line_through();
    }
    let (click_mixer, click_view, press_view) = (mixer.clone(), view.downgrade(), view.downgrade());
    let menu_view = view.downgrade();
    let face = div()
        .id(gpui::ElementId::Name(
            format!("midi-fx-slot:{key}:{i}").into(),
        ))
        .relative()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.))
        .pr(px(4.))
        .overflow_hidden()
        .rounded(px(t.radius))
        .bg(rgb(t.surface_inset))
        .border_1()
        .border_color(t.separator)
        .when(lifted, |d| d.opacity(LIFTED).border_color(rgb(t.accent)))
        .cursor_pointer()
        .child(dot)
        .child(title_el)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(10.))
                .text_color(rgb(t.text_secondary))
                .child(text),
        )
        .child(scope.control_with(
            "button",
            &face_label,
            true,
            Some(if row.bypass { "bypassed" } else { "on" }),
            false,
        ))
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            press_view
                .update(cx, |v, cx| v.press_fx(key, id, i, e.position.y, cx))
                .ok();
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            menu_view
                .update(cx, |v, cx| {
                    v.open_fx_menu(key, StripMenu::MidiFxSlot(i), id, cx);
                })
                .ok();
            cx.stop_propagation();
        })
        .on_click(move |_, _, cx| {
            if dragged(&click_view, cx) {
                return;
            }
            let on = channel_on(cx);
            click_mixer.with(cx, |_, d| d.midi_fx_click_slot(i, id, key, p, on));
        });
    let face = crate::sheet_host::with_help(face, face_label);
    // Only over the track it was opened on: two tracks can share a strip
    // (pre-flight F3).
    let shows = mixer
        .read(cx, |_, d| {
            d.midi_fx_shows_settings(key, i, p) && d.input_fx().lane() == Some(id)
        })
        .unwrap_or(false);
    let mut holder = div().relative().size_full().child(face);
    if shows {
        holder = holder.children(popover(view, id, i, row, scope, window, cx));
    }
    if view.read(cx).menu == Some((key, StripMenu::MidiFxSlot(i))) {
        holder = holder.children(popup(
            view,
            "mixer-midi-fx-slot-menu",
            slot_entries(&mixer, id, i, row),
            scope,
            window,
            cx,
        ));
    }
    holder.into_any_element()
}

/// This click is the release of a drag (pre-flight F14: GPUI still calls
/// it a click when the drag came back to its own slot).
fn dragged(view: &WeakEntity<MixerView>, cx: &mut App) -> bool {
    view.update(cx, |v, _| v.take_fx_dragged()).unwrap_or(false)
}

/// The settings popover under its slot: a backdrop whose press closes it,
/// and the card: its top row (the title, Bypass, Remove), then the
/// effect's controls. A card taller than the window scrolls.
fn popover(
    view: &Entity<MixerView>,
    lane: u64,
    i: usize,
    row: &InputFxRow,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> Vec<AnyElement> {
    let t = tokens();
    let mixer = &view.read(cx).mixer;
    let name = title(&row.kind);
    let size = window.viewport_size();
    let closing = mixer.clone();
    let backdrop = deferred(
        anchored().position(gpui::point(px(0.), px(0.))).child(
            div()
                .id("midi-fx-backdrop")
                .w(size.width)
                .h(size.height)
                .occlude()
                .on_any_mouse_down(move |_, _, cx| {
                    closing.with(cx, |_, d| d.midi_fx_close_settings());
                }),
        ),
    )
    .with_priority(1)
    .into_any_element();
    let (bypassing, removing) = (mixer.clone(), mixer.clone());
    let bypass = row.bypass;
    let toggle = crate::sheets::audio_format::toggle(
        ("midi-fx-bypass", i),
        "Bypass",
        "Bypass",
        bypass,
        true,
        scope,
        move |_, cx| {
            bypassing.with(cx, |_, d| {
                focus(d, lane);
                d.midi_fx_set_bypass(i, !bypass);
            });
        },
    );
    let remove_label = format!("Remove {name}");
    let remove = settings::icon_button(
        gpui::ElementId::NamedInteger("midi-fx-remove".into(), i as u64),
        AppIcon::Remove,
        &remove_label,
        &remove_label,
        true,
        scope,
        move |_, cx| {
            removing.with(cx, |_, d| {
                focus(d, lane);
                d.midi_fx_remove(i);
                d.midi_fx_close_settings();
            });
        },
    );
    let top = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name)
                .child(scope.control("text", name, true)),
        )
        .child(toggle)
        .child(remove);
    let controls = settings::controls(view, lane, i, &row.kind, scope, window, cx);
    let card = div()
        .id("midi-fx-popover")
        .occlude()
        .w(px(POPOVER_WIDTH))
        .max_h(size.height - px(2. * MARGIN))
        .overflow_y_scroll()
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .text_size(px(10.))
        .bg(rgb(colors::list()))
        .border_1()
        .border_color(t.separator)
        .rounded_md()
        .shadow_md()
        .text_color(rgb(t.text_primary))
        .child(top)
        .child(controls);
    let list = div()
        .absolute()
        .top_full()
        .left_0()
        .child(
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(MARGIN))
                    .child(card),
            )
            .with_priority(2),
        )
        .into_any_element();
    vec![backdrop, list]
}
