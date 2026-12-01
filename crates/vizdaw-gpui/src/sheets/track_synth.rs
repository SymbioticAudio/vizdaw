//! The Track Synth sheet (slice 10i Task 4; Swift `TrackSynthSheet`,
//! `S/SynthSheetViews.swift:9-73`): the return input, Stereo, arming and
//! muting the MIDI track, the return latency and Measure. Track Synth
//! sets the return up and keeps the sheet open for Measure; Done closes
//! it. Under the control channel no sheet shows and the status says which
//! command to use (Ruling 3). The sheet reads the session when it opens
//! and when a Measure of its destination lands, never while drawing
//! (Ruling 6).

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Entity, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::destination_commands::external_destinations;
use vizdaw_app::destination_sheets::{
    MEASURING, TrackSynthDraft, begin_track_synth, channel_range, channel_text, commit_track_synth,
    measured,
};
use vizdaw_app::take_commands::take_track;

use super::audio_format::toggle;
use crate::app_state::AppState;
use crate::controls::stepper::{Range, stepper_buttons};
use crate::measure;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::transport_bar::colors;

/// The title's prefix: "Track <synth>" (`S/SynthSheetViews.swift:19`).
pub const TITLE_PREFIX: &str = "Track ";
/// Measure's help (`:40`).
pub const MEASURE_HELP: &str =
    "Plays five notes to the synth with the transport stopped and times its return";
const WIDTH: f32 = 440.;

/// The paragraph under the title (`S/SynthSheetViews.swift:20`).
pub fn body(synth: &str) -> String {
    format!(
        "Records {synth}'s audio return into a track below this one, armed and monitored, in the same pass as its MIDI."
    )
}

/// What the sheet holds.
pub struct TrackSynthState {
    pub draft: TrackSynthDraft,
    /// The synth's return latency as last read.
    pub latency: Option<f32>,
    pub message: Option<String>,
}

/// `dest`'s return latency as the document's session holds it now.
fn latency_of(d: &vizdaw_app::DocumentModel, dest: u64) -> Option<f32> {
    external_destinations(d)
        .into_iter()
        .find(|r| r.id == dest)
        .map(|r| r.return_latency_ms)
}

/// The Track Synth sheet of document `doc`.
pub struct TrackSynthSheet {
    doc: DocId,
    title: String,
    state: Entity<TrackSynthState>,
}

/// Changes the sheet's state with `f`, and draws it again.
fn edit(state: &Entity<TrackSynthState>, cx: &mut App, f: impl FnOnce(&mut TrackSynthState)) {
    state.update(cx, |s, cx| {
        f(s);
        cx.notify();
    });
}

/// Measure: one at a time per document, off the UI thread
/// (`measure::spawn`, which applies the step whether or not the sheet is
/// still up). The result reaches every open sheet on the destination
/// ([`hear_measures`]).
fn start_measure(doc: DocId, state: &Entity<TrackSynthState>, cx: &mut App) {
    if measure::running(doc, cx) {
        return;
    }
    let dest = state.read(cx).draft.dest;
    measure::spawn(doc, dest, cx, |_, _| {});
}

/// The sheet takes what a Measure of its destination finds, whoever
/// started it (`M/SynthSheets.swift:177-190`).
fn hear_measures(doc: DocId, state: &Entity<TrackSynthState>, cx: &mut App) {
    let weak = state.downgrade();
    measure::on_landed(
        doc,
        state.downgrade().into(),
        move |dest, r, cx| {
            let Some(state) = weak.upgrade() else { return };
            if state.read(cx).draft.dest != dest {
                return;
            }
            let latency = AppState::global(cx)
                .read(cx)
                .store
                .document(doc)
                .and_then(|d| latency_of(d, dest));
            edit(&state, cx, |s| {
                s.message = Some(measured(None, dest, r));
                s.latency = latency.or(s.latency);
            });
        },
        cx,
    );
}

/// A line of text, in the tree as a `text`.
fn line(t: &str, scope: &mut RegistryScope) -> gpui::Div {
    div()
        .relative()
        .text_color(rgb(colors::text()))
        .child(t.to_owned())
        .child(scope.control("text", t, true))
}

impl Sheet for TrackSynthSheet {
    fn label(&self) -> String {
        self.title.clone()
    }

    fn render(&mut self, scope: &mut RegistryScope, _: &mut Window, cx: &mut App) -> AnyElement {
        let s = self.state.read(cx);
        let measuring = measure::running(self.doc, cx);
        let (d, latency) = (s.draft.clone(), s.latency);
        let message = if measuring {
            Some(MEASURING.to_owned())
        } else {
            s.message.clone()
        };
        let title = self.title.clone();
        let state = self.state.clone();
        let doc = self.doc;

        let range = channel_range(&d);
        let stepper_range = if d.tracked {
            // Tracked: nothing to step to.
            Range {
                min: i64::from(d.channel),
                max: i64::from(d.channel),
                step: 1,
            }
        } else {
            Range {
                min: i64::from(*range.start()),
                max: i64::from(*range.end()),
                step: 1,
            }
        };
        let channel_label = format!("Return input: {}", channel_text(&d));
        let stepper = {
            let st = state.clone();
            stepper_buttons(
                "Return input",
                stepper_range,
                i64::from(d.channel),
                scope,
                move |v, window, cx| {
                    edit(&st, cx, |s| s.draft.channel = v as u16);
                    window.refresh();
                },
            )
        };
        let flip = |id: usize, title: &str, on: bool, scope: &mut RegistryScope| {
            let st = state.clone();
            toggle(
                ("track-synth-toggle", id),
                title,
                title,
                on,
                !d.tracked,
                scope,
                move |window, cx| {
                    edit(&st, cx, |s| match id {
                        0 => {
                            s.draft.stereo = !s.draft.stereo;
                            // Stereo's last channel has no partner.
                            let top = *channel_range(&s.draft).end();
                            s.draft.channel = s.draft.channel.min(top);
                        }
                        1 => s.draft.arm_midi = !s.draft.arm_midi,
                        _ => s.draft.mute_after = !s.draft.mute_after,
                    });
                    window.refresh();
                },
            )
        };
        let stereo = flip(0, "Stereo (two channels)", d.stereo, scope);
        let arm = flip(1, "Also record the MIDI track", d.arm_midi, scope);
        let mute = flip(
            2,
            "Mute the MIDI track after recording",
            d.mute_after,
            scope,
        );

        let measure_button = {
            let mut face = div()
                .id("track-synth-measure")
                .px_3()
                .py_1()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(colors::disabled()))
                .text_color(rgb(if measuring {
                    colors::disabled()
                } else {
                    colors::text()
                }))
                .child("Measure");
            if !measuring {
                face = face.cursor_pointer().on_click(move |_, window, cx| {
                    start_measure(doc, &state, cx);
                    window.refresh();
                    cx.stop_propagation();
                });
            }
            div().relative().child(face).child(scope.control_with(
                "button",
                "Measure",
                !measuring,
                Some(MEASURE_HELP),
                false,
            ))
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(line(&title, scope).font_weight(gpui::FontWeight::BOLD))
            .child(line(&body(&d.synth_name), scope))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(line(&channel_label, scope)))
                    .child(stepper),
            )
            .child(stereo)
            .child(arm)
            .child(mute)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().children(
                        latency.map(|ms| line(&format!("Return latency: {ms:.1} ms"), scope)),
                    ))
                    .child(measure_button),
            )
            .when_some(message, |el, m| el.child(line(&m, scope)))
            .into_any_element()
    }

    fn buttons(&self, cx: &App) -> Vec<SheetButton> {
        if self.state.read(cx).draft.tracked {
            vec![SheetButton::new("Done", ButtonRole::Cancel)]
        } else {
            vec![
                SheetButton::new("Cancel", ButtonRole::Cancel),
                SheetButton::new("Track Synth", ButtonRole::Default),
            ]
        }
    }

    fn press(&mut self, index: usize, window: &mut Window, cx: &mut App) -> bool {
        let tracked = self.state.read(cx).draft.tracked;
        if tracked || index == 0 {
            return true;
        }
        let mut draft = self.state.read(cx).draft.clone();
        let doc = self.doc;
        let result = AppState::global(cx).update(cx, |s, cx| {
            cx.notify();
            s.store
                .with_document(doc, |d, _| commit_track_synth(d, &mut draft))
        });
        let latency = AppState::global(cx)
            .read(cx)
            .store
            .document(doc)
            .and_then(|d| latency_of(d, draft.dest));
        edit(&self.state, cx, |s| match result {
            Some(Ok(m)) => {
                s.draft = draft;
                s.message = Some(m);
                s.latency = latency.or(s.latency);
            }
            Some(Err(e)) => s.message = Some(e),
            None => s.message = Some("This document is closed.".into()),
        });
        window.refresh();
        false
    }

    fn width(&self) -> f32 {
        WIDTH
    }
}

/// Track Synth… on track `lane` of sequence `seq`: the sheet over `view`'s
/// window, with the return latency as the session holds it. Under the
/// control channel it shows nothing and the status names the command; a
/// track that plays no external destination says so. Nothing shows while
/// another sheet is up.
pub fn show(
    view: &mut crate::shell::DocumentWindow,
    seq: u64,
    lane: u64,
    window: &mut Window,
    cx: &mut gpui::Context<crate::shell::DocumentWindow>,
) {
    if view.sheet_label().is_some() {
        return;
    }
    let on = crate::control::channel_on(cx);
    let opened = view
        .with_model(cx, |d| {
            let row = take_track(d, seq, lane)?;
            let draft = begin_track_synth(d, seq, &row, on)?;
            let latency = latency_of(d, draft.dest);
            Some((draft, latency))
        })
        .flatten();
    let Some((draft, latency)) = opened else {
        return;
    };
    let state = cx.new(|_| TrackSynthState {
        draft,
        latency,
        message: None,
    });
    hear_measures(view.doc(), &state, cx);
    let sheet = TrackSynthSheet {
        doc: view.doc(),
        title: format!("{TITLE_PREFIX}{}", state.read(cx).draft.synth_name),
        state: state.clone(),
    };
    if view.show_sheet(Box::new(sheet), window, cx).is_ok() {
        // A Measure that lands draws the window again.
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
    }
}
