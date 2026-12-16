//! A MIDI FX slot's settings under the popover's top row (Swift
//! `InputFxSettings`, `S/InputFxSettings.swift:62-316`): one column of the
//! effect's controls.
//!
//! - Lists (`menu`), steppers (their value as `text`, "Decrease <name>"
//!   and "Increase <name>" buttons), checkboxes and buttons edit once
//!   each: the strip's track is made the open one, then row `i` is
//!   replaced, and only while the document's row is still the one drawn.
//! - A slider (`slider`, under its value line) drags a draft: its press
//!   begins it at the value under the pointer, a move changes it, the
//!   release edits once. The value is `lo + share × (hi − lo)`, rounded,
//!   with the share of the slider's track as drawn at the press.
//! - A list hangs from its face, one open at a time
//!   ([`MixerView::fx_picker`]); it shows only while the popover it was
//!   opened in shows (pre-flight F8).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ElementId, Entity, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, StatefulInteractiveElement, Styled,
    WeakEntity, Window, canvas, div, px, relative, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::input_fx::settings::{
    DIVISIONS, EUCLID_ORDERS, FEELS, FxSlider, added_interval, euclid_dots, euclid_hits,
    euclid_own, euclid_rotation, euclid_steps, next_interval, pitch_title,
};
use vizdaw_app::input_fx::{SettingsSlot, mode_title, quantize_grids};
use vizdaw_ffi::input_fx::{ArpModeRow, EuclidSourceRow, InputFxKindRow};

use super::focus;
use crate::controls::stepper::{Range, stepper_buttons};
use crate::controls::{self, MixerRef};
use crate::icons::{SIZE, icon};
use crate::input_picker::{ChooseAt, Close, Item, items_popup};
use crate::mixer_view::MixerView;
use crate::registry::RegistryScope;
use crate::strip_palette::tokens;

/// The arpeggiator's modes, in Swift's order.
const MODES: [ArpModeRow; 7] = [
    ArpModeRow::Up,
    ArpModeRow::Down,
    ArpModeRow::UpDown,
    ArpModeRow::DownUp,
    ArpModeRow::AsPlayed,
    ArpModeRow::Random,
    ArpModeRow::Chord,
];
/// A velocity made fixed starts here.
const FIXED_START: u8 = 100;
/// A slider's height, its track's thickness and its thumb's side.
const SLIDER: f32 = 20.;
const TRACK: f32 = 2.;
const THUMB: f32 = 12.;
/// The space between the controls.
const GAP: f32 = 8.;

/// Which of the popover's lists is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FxPicker {
    Mode,
    Rate,
    Feel,
    Velocity,
    Grid,
    Plays,
    Order,
}

/// A slider held: the track and slot it was pressed on, which slider and
/// its track's bounds at the press (pre-flight F2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HeldSlider {
    pub(crate) lane: u64,
    pub(crate) index: usize,
    pub(crate) slider: FxSlider,
    pub(crate) track: Bounds<Pixels>,
}

impl HeldSlider {
    /// The slider's value at `x`.
    fn value_at(&self, x: Pixels) -> i64 {
        let (lo, hi) = self.slider.range();
        let width = f64::from(f32::from(self.track.size.width));
        let share = if width > 0. {
            (f64::from(f32::from(x - self.track.origin.x)) / width).clamp(0., 1.)
        } else {
            0.
        };
        lo + (share * (hi - lo) as f64).round() as i64
    }

    /// The draft is this slider's: begun on its track and slot, which are
    /// still the open track's selected one.
    fn owns_draft(&self, d: &DocumentModel) -> bool {
        let fx = d.input_fx();
        fx.draft_slot() == Some((self.lane, self.index))
            && fx.lane() == Some(self.lane)
            && fx.selected() == Some(self.index)
    }

    /// Moves the draft to `x`; false (nothing sent) when the draft is gone
    /// or not this slider's.
    fn drag(&self, d: &mut DocumentModel, x: Pixels) -> bool {
        if !self.owns_draft(d) {
            return false;
        }
        let Some(kind) = d.input_fx().draft().cloned() else {
            return false;
        };
        d.midi_fx_set_draft(self.slider.with(&kind, self.value_at(x)));
        true
    }

    /// The release: one edit when the draft is still this slider's.
    pub(crate) fn commit(&self, d: &mut DocumentModel) {
        if d.input_fx().draft_slot() == Some((self.lane, self.index)) {
            d.midi_fx_commit_draft();
        }
    }
}

impl MixerView {
    /// A press at `x` on the slider `held` names: the draft begins at the
    /// value there. Nothing unless its slot is the open track's selected
    /// one.
    fn press_fx_slider(&mut self, held: HeldSlider, x: Pixels, cx: &mut gpui::Context<Self>) {
        let began = self
            .mixer
            .with(cx, |_, d| {
                let fx = d.input_fx();
                if fx.lane() != Some(held.lane) || fx.selected() != Some(held.index) {
                    return false;
                }
                d.midi_fx_begin_draft();
                held.drag(d, x)
            })
            .unwrap_or(false);
        self.fx_slider = began.then_some(held);
        cx.notify();
    }

    /// The pointer moved while a slider may be held: the draft follows it.
    /// A move without the button (its release went elsewhere) ends the
    /// drag with one edit; once the draft is gone (Escape, the popover
    /// closed, an Undo) the slider lets go and sends nothing.
    pub(crate) fn move_fx_slider(&mut self, e: &MouseMoveEvent, cx: &mut gpui::Context<Self>) {
        let Some(held) = self.fx_slider else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.release_fx_slider(cx);
            return;
        }
        let x = e.position.x;
        let kept = self.mixer.with(cx, |_, d| held.drag(d, x)).unwrap_or(false);
        if !kept {
            self.fx_slider = None;
        }
        cx.notify();
    }

    /// The release (or a press while the release was lost): one edit.
    pub(crate) fn release_fx_slider(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(held) = self.fx_slider.take() else {
            return;
        };
        self.mixer.with(cx, |_, d| held.commit(d));
        cx.notify();
    }
}

/// What the controls of row `i` of `lane` edit, as drawn from `base`.
#[derive(Clone)]
struct Editor {
    view: WeakEntity<MixerView>,
    mixer: MixerRef,
    lane: u64,
    i: usize,
    base: InputFxKindRow,
    /// The popover shown, which a list belongs to.
    slot: Option<SettingsSlot>,
    open: Option<FxPicker>,
}

impl Editor {
    /// Row `i` becomes `kind`: one edit of `lane`, made the open track
    /// first. Nothing when the document's row is no longer `base` (an Undo
    /// came between the frame and the click).
    fn send(&self, kind: InputFxKindRow, cx: &mut App) {
        let (lane, i, base) = (self.lane, self.i, &self.base);
        self.mixer.with(cx, |_, d| {
            let drawn = d
                .lanes()
                .iter()
                .find(|l| l.id == lane)
                .and_then(|l| l.input_fx.get(i))
                .is_some_and(|r| r.kind == *base);
            if drawn {
                focus(d, lane);
                d.midi_fx_update(i, kind);
            }
        });
    }

    /// `base` changed by `f`.
    fn changed(&self, f: impl FnOnce(&mut InputFxKindRow)) -> InputFxKindRow {
        let mut k = self.base.clone();
        f(&mut k);
        k
    }

    /// The list `which` labelled `label`: its face shows the checked
    /// choice; open, its items, each choice one edit.
    fn menu(
        &self,
        which: FxPicker,
        label: &str,
        choices: Vec<(String, InputFxKindRow)>,
        scope: &mut RegistryScope,
        window: &Window,
    ) -> AnyElement {
        let current = choices
            .iter()
            .find(|(_, k)| *k == self.base)
            .map_or_else(String::new, |(t, _)| t.clone());
        let (view, slot) = (self.view.clone(), self.slot);
        let face = controls::menu_face(label, &current, None, true, scope, move |_, cx| {
            view.update(cx, |v, cx| {
                v.fx_picker = match v.fx_picker {
                    Some((_, open)) if open == which => None,
                    _ => slot.map(|s| (s, which)),
                };
                cx.notify();
            })
            .ok();
        });
        let mut holder = div().relative().flex_1().min_w_0().child(face);
        if self.open == Some(which) {
            let items = choices
                .iter()
                .map(|(title, k)| Item::Choice {
                    title: title.clone(),
                    checked: *k == self.base,
                })
                .collect();
            let view = self.view.clone();
            let close: Close = Rc::new(move |_, cx| {
                view.update(cx, |v, cx| {
                    v.fx_picker = None;
                    cx.notify();
                })
                .ok();
            });
            let (editor, kinds) = (self.clone(), Rc::new(choices));
            let choose: ChooseAt = Rc::new(move |n, _, cx| {
                if let Some((_, k)) = kinds.get(n) {
                    editor.send(k.clone(), cx);
                }
            });
            holder = holder.children(items_popup(
                "midi-fx-list",
                items,
                scope,
                window,
                close,
                choose,
            ));
        }
        holder.into_any_element()
    }

    /// The stepper `name` showing `text` over `range` at `value`; a step
    /// sends what `make` makes of the stepped value (nothing for `None`).
    fn stepper(
        &self,
        name: &str,
        text: &str,
        range: Range,
        value: i64,
        scope: &mut RegistryScope,
        make: impl Fn(i64) -> Option<InputFxKindRow> + 'static,
    ) -> AnyElement {
        let (editor, make) = (self.clone(), Rc::new(make));
        let buttons = stepper_buttons(name, range, value, scope, move |v, _, cx| {
            if let Some(k) = make(v) {
                editor.send(k, cx);
            }
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(GAP))
            .child(text_line(text, scope).flex_1().min_w_0())
            .child(buttons)
            .into_any_element()
    }

    /// The checkbox `label`, on or off; a click sends `flipped`.
    fn checkbox(
        &self,
        id: &'static str,
        label: &str,
        on: bool,
        flipped: InputFxKindRow,
        scope: &mut RegistryScope,
    ) -> AnyElement {
        let editor = self.clone();
        crate::sheets::audio_format::toggle(
            (id, self.i),
            label,
            label,
            on,
            true,
            scope,
            move |_, cx| editor.send(flipped.clone(), cx),
        )
    }

    /// Slider `s` at `value`, under its line ("Gate 50%"); a press holds
    /// it ([`MixerView::fx_slider`]).
    fn slider(&self, s: FxSlider, value: i64, scope: &mut RegistryScope) -> AnyElement {
        let t = tokens();
        let (lo, hi) = s.range();
        let share = if hi > lo {
            ((value - lo) as f32 / (hi - lo) as f32).clamp(0., 1.)
        } else {
            0.
        };
        let track = Rc::new(Cell::new(Bounds::default()));
        let drawn = track.clone();
        let (view, lane, index) = (self.view.clone(), self.lane, self.i);
        let bar = div()
            .id(ElementId::Name(
                format!("midi-fx-slider:{}", s.label()).into(),
            ))
            .relative()
            .w_full()
            .h(px(SLIDER))
            .cursor_pointer()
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
                    .top(px((SLIDER - TRACK) / 2.))
                    .h(px(TRACK))
                    .rounded(px(TRACK / 2.))
                    .bg(t.separator),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px((SLIDER - TRACK) / 2.))
                    .h(px(TRACK))
                    .w(relative(share))
                    .rounded(px(TRACK / 2.))
                    .bg(rgb(t.accent)),
            )
            .child(
                div()
                    .absolute()
                    .top(px((SLIDER - THUMB) / 2.))
                    .left(relative(share))
                    .ml(px(-THUMB / 2.))
                    .size(px(THUMB))
                    .rounded_full()
                    .border_1()
                    .border_color(t.separator)
                    .bg(rgb(t.text_primary)),
            )
            .child(scope.control_with("slider", s.label(), true, Some(&value.to_string()), false))
            .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
                let held = HeldSlider {
                    lane,
                    index,
                    slider: s,
                    track: track.get(),
                };
                view.update(cx, |v, cx| v.press_fx_slider(held, e.position.x, cx))
                    .ok();
                cx.stop_propagation();
            });
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(text_line(&s.text(value), scope).text_color(rgb(t.text_secondary)))
            .child(bar)
            .into_any_element()
    }
}

/// A line of text, recorded as `text`.
fn text_line(t: &str, scope: &mut RegistryScope) -> gpui::Div {
    div()
        .relative()
        .whitespace_nowrap()
        .child(t.to_owned())
        .child(scope.control("text", t, true))
}

/// A label before a control, in one row.
fn labelled(label: &str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .child(
            div()
                .flex_none()
                .text_color(rgb(tokens().text_secondary))
                .child(label.to_owned()),
        )
        .child(control)
}

/// The popover's small icon button (Remove, an interval's Remove, Add an
/// interval): `label` in the tree, `help` on hover; off, it does nothing.
pub(super) fn icon_button(
    id: ElementId,
    glyph: AppIcon,
    label: &str,
    help: &str,
    enabled: bool,
    scope: &mut RegistryScope,
    click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = tokens();
    let mut face = div()
        .id(id)
        .relative()
        .flex_none()
        .size(px(controls::toggle::SIDE as f32))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(if enabled {
            t.text_secondary
        } else {
            t.text_disabled
        }))
        .child(icon(scope, glyph, SIZE))
        .child(scope.control("button", label, enabled));
    if enabled {
        face = face.cursor_pointer().on_click(move |_, window, cx| {
            click(window, cx);
            cx.stop_propagation();
        });
    }
    crate::sheet_host::with_help(face, help.to_owned()).into_any_element()
}

/// Row `i` of `lane`'s controls for `kind` (the row as its slot shows it,
/// a held slider's draft included), one column.
pub(crate) fn controls(
    view: &Entity<MixerView>,
    lane: u64,
    i: usize,
    kind: &InputFxKindRow,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let v = view.read(cx);
    let mixer = v.mixer.clone();
    let slot = mixer.read(cx, |_, d| d.input_fx().settings()).flatten();
    let open = v
        .fx_picker
        .filter(|(s, _)| Some(*s) == slot)
        .map(|(_, p)| p);
    let e = Editor {
        view: view.downgrade(),
        mixer,
        lane,
        i,
        base: kind.clone(),
        slot,
        open,
    };
    let column = div().flex().flex_col().gap(px(GAP)).w_full();
    let children: Vec<AnyElement> = match kind {
        InputFxKindRow::Arpeggiator { .. } => arpeggiator(&e, kind, scope, window),
        InputFxKindRow::Transpose { semitones } => {
            let text = format!("Semitones {}", vizdaw_app::input_fx::summary(kind));
            vec![e.stepper(
                "Semitones",
                &text,
                Range {
                    min: -48,
                    max: 48,
                    step: 1,
                },
                i64::from(*semitones),
                scope,
                |v| {
                    i8::try_from(v)
                        .ok()
                        .map(|semitones| InputFxKindRow::Transpose { semitones })
                },
            )]
        }
        InputFxKindRow::Velocity { .. } => velocity(&e, kind, scope),
        InputFxKindRow::Chord { intervals } => chord(&e, intervals, scope),
        InputFxKindRow::InputQuantize { grid, strength } => {
            let choices = quantize_grids()
                .into_iter()
                .map(|(title, ticks)| {
                    (
                        title,
                        InputFxKindRow::InputQuantize {
                            grid: ticks,
                            strength: *strength,
                        },
                    )
                })
                .collect::<Vec<_>>();
            let mut choices = choices;
            // A grid off the list still names itself on the face.
            if !choices.iter().any(|(_, k)| k == kind) {
                choices.insert(0, (format!("{grid} ticks"), kind.clone()));
            }
            vec![
                labelled(
                    "Grid",
                    e.menu(FxPicker::Grid, "Grid", choices, scope, window),
                )
                .into_any_element(),
                e.slider(FxSlider::Strength, i64::from(*strength), scope),
            ]
        }
        InputFxKindRow::Euclidean { .. } => euclidean(&e, kind, scope, window),
    };
    column.children(children).into_any_element()
}

fn arpeggiator(
    e: &Editor,
    kind: &InputFxKindRow,
    scope: &mut RegistryScope,
    window: &Window,
) -> Vec<AnyElement> {
    let InputFxKindRow::Arpeggiator {
        octaves,
        gate,
        velocity,
        latch,
        ..
    } = kind.clone()
    else {
        return vec![];
    };
    let arp = |f: &dyn Fn(&mut InputFxKindRow)| e.changed(|k| f(k));
    let modes = MODES
        .iter()
        .map(|&m| {
            let k = arp(&|k| {
                if let InputFxKindRow::Arpeggiator { mode, .. } = k {
                    *mode = m;
                }
            });
            (mode_title(m).to_owned(), k)
        })
        .collect();
    let rates = DIVISIONS
        .iter()
        .map(|&n| {
            let k = arp(&|k| {
                if let InputFxKindRow::Arpeggiator { division, .. } = k {
                    *division = n;
                }
            });
            (format!("1/{n}"), k)
        })
        .collect();
    let feels = FEELS
        .iter()
        .map(|&(f, title)| {
            let k = arp(&|k| {
                if let InputFxKindRow::Arpeggiator { feel, .. } = k {
                    *feel = f;
                }
            });
            (title.to_owned(), k)
        })
        .collect();
    // "Fixed" keeps a fixed velocity; from As Played it starts at 100.
    let velocities = [
        ("As Played", None),
        ("Fixed", Some(velocity.unwrap_or(FIXED_START))),
    ]
    .into_iter()
    .map(|(title, v)| {
        let k = arp(&|k| {
            if let InputFxKindRow::Arpeggiator { velocity, .. } = k {
                *velocity = v;
            }
        });
        (title.to_owned(), k)
    })
    .collect();
    let rate_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .child(labelled("Rate", e.menu(FxPicker::Rate, "Rate", rates, scope, window)).flex_1())
        .child(e.menu(FxPicker::Feel, "Feel", feels, scope, window));
    let base = e.base.clone();
    let octaves_row = e.stepper(
        "Octaves",
        &format!("Octaves {octaves}"),
        Range {
            min: 1,
            max: 4,
            step: 1,
        },
        i64::from(octaves),
        scope,
        move |v| {
            let o = u8::try_from(v).ok()?;
            let mut k = base.clone();
            if let InputFxKindRow::Arpeggiator { octaves, .. } = &mut k {
                *octaves = o;
            }
            Some(k)
        },
    );
    let mut velocity_row = div().flex().flex_row().items_center().gap(px(GAP)).child(
        labelled(
            "Velocity",
            e.menu(FxPicker::Velocity, "Velocity", velocities, scope, window),
        )
        .flex_1(),
    );
    if let Some(v) = velocity {
        let base = e.base.clone();
        velocity_row = velocity_row.child(e.stepper(
            "Fixed velocity",
            &v.to_string(),
            Range {
                min: 1,
                max: 127,
                step: 1,
            },
            i64::from(v),
            scope,
            move |n| {
                let n = u8::try_from(n).ok()?;
                let mut k = base.clone();
                if let InputFxKindRow::Arpeggiator { velocity, .. } = &mut k {
                    *velocity = Some(n);
                }
                Some(k)
            },
        ));
    }
    let latched = arp(&|k| {
        if let InputFxKindRow::Arpeggiator { latch, .. } = k {
            *latch = !*latch;
        }
    });
    vec![
        labelled("Mode", e.menu(FxPicker::Mode, "Mode", modes, scope, window)).into_any_element(),
        rate_row.into_any_element(),
        octaves_row,
        e.slider(FxSlider::Gate, i64::from(gate), scope),
        velocity_row.into_any_element(),
        e.checkbox("midi-fx-latch", "Latch", latch, latched, scope),
    ]
}

/// A fixed-velocity choice: As Played, or Fixed (the kept value, else 100).
fn fixed_choices(
    kind: &InputFxKindRow,
    current: Option<u8>,
    set: fn(&mut InputFxKindRow, Option<u8>),
) -> Vec<(String, InputFxKindRow)> {
    [
        ("As Played", None),
        ("Fixed", Some(current.unwrap_or(FIXED_START))),
    ]
    .into_iter()
    .map(|(title, v)| {
        let mut k = kind.clone();
        set(&mut k, v);
        (title.to_owned(), k)
    })
    .collect()
}

fn euclidean(
    e: &Editor,
    kind: &InputFxKindRow,
    scope: &mut RegistryScope,
    window: &Window,
) -> Vec<AnyElement> {
    let InputFxKindRow::Euclidean {
        steps,
        hits,
        rotation,
        gate,
        velocity,
        source,
        ..
    } = kind.clone()
    else {
        return vec![];
    };
    let range = |min, max| Range { min, max, step: 1 };
    let mut step = |name: &str,
                    value: u8,
                    max: i64,
                    make: fn(&InputFxKindRow, i64) -> Option<InputFxKindRow>|
     -> AnyElement {
        let base = e.base.clone();
        e.stepper(
            name,
            &format!("{name} {value}"),
            range(if name == "Steps" { 1 } else { 0 }, max),
            i64::from(value),
            scope,
            move |v| make(&base, v),
        )
    };
    let steppers = [
        step("Steps", steps, 32, euclid_steps),
        step("Hits", hits, i64::from(steps), euclid_hits),
        step(
            "Rotate",
            rotation,
            i64::from(steps.saturating_sub(1)),
            euclid_rotation,
        ),
    ];
    let rates = DIVISIONS
        .iter()
        .map(|&n| {
            let k = e.changed(|k| {
                if let InputFxKindRow::Euclidean { division, .. } = k {
                    *division = n;
                }
            });
            (format!("1/{n}"), k)
        })
        .collect();
    let feels = FEELS
        .iter()
        .map(|&(f, title)| {
            let k = e.changed(|k| {
                if let InputFxKindRow::Euclidean { feel, .. } = k {
                    *feel = f;
                }
            });
            (title.to_owned(), k)
        })
        .collect();
    let rate_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .child(labelled("Rate", e.menu(FxPicker::Rate, "Rate", rates, scope, window)).flex_1())
        .child(e.menu(FxPicker::Feel, "Feel", feels, scope, window));
    let velocities = fixed_choices(kind, velocity, |k, v| {
        if let InputFxKindRow::Euclidean { velocity, .. } = k {
            *velocity = v;
        }
    });
    let mut velocity_row = div().flex().flex_row().items_center().gap(px(GAP)).child(
        labelled(
            "Velocity",
            e.menu(FxPicker::Velocity, "Velocity", velocities, scope, window),
        )
        .flex_1(),
    );
    if let Some(v) = velocity {
        let base = e.base.clone();
        velocity_row = velocity_row.child(e.stepper(
            "Fixed velocity",
            &v.to_string(),
            range(1, 127),
            i64::from(v),
            scope,
            move |n| {
                let n = u8::try_from(n).ok()?;
                let mut k = base.clone();
                if let InputFxKindRow::Euclidean { velocity, .. } = &mut k {
                    *velocity = Some(n);
                }
                Some(k)
            },
        ));
    }
    let own = matches!(source, EuclidSourceRow::Own { .. });
    // The choice the effect is already on keeps its other settings.
    let plays = [("Held notes", false), ("On its own", true)]
        .into_iter()
        .filter_map(|(title, to_own)| {
            let k = if to_own == own {
                Some(kind.clone())
            } else {
                euclid_own(kind, to_own)
            };
            k.map(|k| (title.to_owned(), k))
        })
        .collect();
    let mut out: Vec<AnyElement> = steppers.into();
    out.push(rate_row.into_any_element());
    out.push(e.slider(FxSlider::Gate, i64::from(gate), scope));
    out.push(velocity_row.into_any_element());
    out.push(
        labelled(
            "Plays",
            e.menu(FxPicker::Plays, "Plays", plays, scope, window),
        )
        .into_any_element(),
    );
    match source {
        EuclidSourceRow::Held { latch, .. } => {
            let orders = EUCLID_ORDERS
                .iter()
                .map(|&(o, title)| {
                    let k = e.changed(|k| {
                        if let InputFxKindRow::Euclidean {
                            source: EuclidSourceRow::Held { order, .. },
                            ..
                        } = k
                        {
                            *order = o;
                        }
                    });
                    (title.to_owned(), k)
                })
                .collect();
            let latched = e.changed(|k| {
                if let InputFxKindRow::Euclidean {
                    source: EuclidSourceRow::Held { latch, .. },
                    ..
                } = k
                {
                    *latch = !*latch;
                }
            });
            out.push(
                labelled(
                    "Order",
                    e.menu(FxPicker::Order, "Order", orders, scope, window),
                )
                .into_any_element(),
            );
            out.push(e.checkbox("midi-fx-latch", "Latch", latch, latched, scope));
        }
        EuclidSourceRow::Own { pitch } => {
            let base = e.base.clone();
            out.push(e.stepper(
                "Pitch",
                &pitch_title(pitch),
                range(0, 127),
                i64::from(pitch),
                scope,
                move |n| {
                    let pitch = u8::try_from(n).ok()?;
                    let mut k = base.clone();
                    if let InputFxKindRow::Euclidean { source, .. } = &mut k {
                        *source = EuclidSourceRow::Own { pitch };
                    }
                    Some(k)
                },
            ));
        }
    }
    out.push(pattern_row(kind, scope));
    out
}

/// The pattern as `steps` dots, filled for hits; its text ("Pattern
/// x..x..x.") is in the tree.
fn pattern_row(kind: &InputFxKindRow, scope: &mut RegistryScope) -> AnyElement {
    const DOT: f32 = 8.;
    let t = tokens();
    let dots = euclid_dots(kind);
    let text: String = dots.iter().map(|&h| if h { 'x' } else { '.' }).collect();
    let mut row = div().relative().flex().flex_row().flex_wrap().gap(px(3.));
    for hit in dots {
        let mut dot = div()
            .size(px(DOT))
            .rounded_full()
            .border_1()
            .border_color(rgb(if hit { t.accent } else { t.text_secondary }));
        if hit {
            dot = dot.bg(rgb(t.accent));
        }
        row = row.child(dot);
    }
    row.child(scope.control("text", &format!("Pattern {text}"), true))
        .into_any_element()
}

fn velocity(e: &Editor, kind: &InputFxKindRow, scope: &mut RegistryScope) -> Vec<AnyElement> {
    let InputFxKindRow::Velocity {
        scale,
        offset,
        min,
        max,
        fixed,
    } = kind.clone()
    else {
        return vec![];
    };
    let set = |field: fn(&mut InputFxKindRow, u8)| {
        let base = e.base.clone();
        move |v: i64| {
            let v = u8::try_from(v).ok()?;
            let mut k = base.clone();
            field(&mut k, v);
            Some(k)
        }
    };
    let min_row = e.stepper(
        "Min",
        &format!("Min {min}"),
        Range {
            min: 1,
            max: i64::from(max),
            step: 1,
        },
        i64::from(min),
        scope,
        set(|k, v| {
            if let InputFxKindRow::Velocity { min, .. } = k {
                *min = v;
            }
        }),
    );
    let max_row = e.stepper(
        "Max",
        &format!("Max {max}"),
        Range {
            min: i64::from(min),
            max: 127,
            step: 1,
        },
        i64::from(max),
        scope,
        set(|k, v| {
            if let InputFxKindRow::Velocity { max, .. } = k {
                *max = v;
            }
        }),
    );
    let flipped = e.changed(|k| {
        if let InputFxKindRow::Velocity { fixed, .. } = k {
            *fixed = if fixed.is_some() {
                None
            } else {
                Some(FIXED_START)
            };
        }
    });
    let mut fixed_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .child(e.checkbox("midi-fx-fixed", "Fixed", fixed.is_some(), flipped, scope));
    if let Some(f) = fixed {
        fixed_row = fixed_row.child(div().flex_1().child(e.stepper(
            "Fixed velocity",
            &f.to_string(),
            Range {
                min: 1,
                max: 127,
                step: 1,
            },
            i64::from(f),
            scope,
            set(|k, v| {
                if let InputFxKindRow::Velocity { fixed, .. } = k {
                    *fixed = Some(v);
                }
            }),
        )));
    }
    vec![
        e.slider(FxSlider::Scale, i64::from(scale), scope),
        e.slider(FxSlider::Offset, i64::from(offset), scope),
        min_row,
        max_row,
        fixed_row.into_any_element(),
    ]
}

/// An interval as the stepper shows it: "+4", "−3".
fn signed(n: i8) -> String {
    if n < 0 {
        format!("\u{2212}{}", -i16::from(n))
    } else {
        format!("+{n}")
    }
}

fn chord(e: &Editor, intervals: &[i8], scope: &mut RegistryScope) -> Vec<AnyElement> {
    let mut out = vec![];
    for (n, &interval) in intervals.iter().enumerate() {
        let others: Vec<i8> = intervals
            .iter()
            .enumerate()
            .filter(|(m, _)| *m != n)
            .map(|(_, v)| *v)
            .collect();
        let all = intervals.to_vec();
        // The stepper steps by one; only its direction counts here.
        let step = e.stepper(
            &format!("Interval {}", n + 1),
            &format!("Interval {}: {}", n + 1, signed(interval)),
            Range {
                min: -48,
                max: 48,
                step: 1,
            },
            i64::from(interval),
            scope,
            move |v| {
                let to = next_interval(i64::from(interval), v - i64::from(interval), &others)?;
                let mut next = all.clone();
                next[n] = to;
                Some(InputFxKindRow::Chord { intervals: next })
            },
        );
        let mut left = intervals.to_vec();
        left.remove(n);
        let editor = e.clone();
        let remove = icon_button(
            ElementId::NamedInteger("midi-fx-interval-remove".into(), n as u64),
            AppIcon::Remove,
            &format!("Remove interval {}", n + 1),
            "Remove this interval",
            intervals.len() > 1,
            scope,
            move |_, cx| {
                editor.send(
                    InputFxKindRow::Chord {
                        intervals: left.clone(),
                    },
                    cx,
                )
            },
        );
        out.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(GAP))
                .child(div().flex_1().min_w_0().child(step))
                .child(remove)
                .into_any_element(),
        );
    }
    let added = added_interval(intervals).map(|v| {
        let mut next = intervals.to_vec();
        next.push(v);
        InputFxKindRow::Chord { intervals: next }
    });
    let editor = e.clone();
    let enabled = added.is_some();
    out.push(icon_button(
        ElementId::Name("midi-fx-interval-add".into()),
        AppIcon::Add,
        "Add an interval",
        "Add an interval",
        enabled,
        scope,
        move |_, cx| {
            if let Some(k) = added.clone() {
                editor.send(k, cx);
            }
        },
    ));
    out
}
