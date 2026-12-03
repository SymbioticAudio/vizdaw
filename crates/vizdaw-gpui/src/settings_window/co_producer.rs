//! Settings › Co-Producer (slice 10l Task 7; Swift
//! `CoProducerSettingsView.swift`, 500 wide): the switch, what it means,
//! where `vizdaw-mcp` is, the saved copies of the open projects, the
//! notes and copies of songs never saved, the standing approvals, and
//! Time. All state lives in the app's [`CoProducer`]; this view only
//! reads it. The tab reads the disk once when it shows, never while it
//! draws. The switch goes through the developer channel's own path
//! ([`run_app_wide`]), so turning it off stops the server and ends every
//! request and approval sheet. The two alerts are asked only by the
//! composer's own click; the channel's delete asks nothing.
//!
//! [`CoProducer`]: vizdaw_app::co_producer::CoProducer

use core_control::registry::ArgValue;
use gpui::{
    AnyElement, AnyWindowHandle, App, ClipboardItem, Context, IntoElement, ParentElement,
    PromptLevel, Styled, Window, div, px, rgb,
};
use vizdaw_app::co_producer::commands::{DELETE_TIME_RECORDS, METRICS_SETTING, SETTING};
use vizdaw_app::co_producer::settings::{APPROVALS_TITLE, OFF_SENTENCE};
use vizdaw_app::co_producer::{ApprovalRow, CoProducerMetrics};

use super::keys::button_as;
use super::{SettingsWindow, caption, section, switch, text};
use crate::app_state::AppState;
use crate::co_producer::live::{self, with_stand_ins};
use crate::control::co_producer::run_app_wide;
use crate::registry::RegistryScope;
use crate::sheet_host::{Ask, ButtonRole, SheetButton};
use crate::song_notes::NotesOpenerGlobal;
use crate::strip_palette::tokens;

/// The tab's content height: three sections, the rows and four captions.
pub const CO_PRODUCER_HEIGHT: f32 = 724.;

/// What the switch means (`:28`, naming no assistant product).
const MEANING: &str = "Lets your assistant work on your songs through VizDAW's Co-Producer connection. Each request is one undo step, a copy of the song is saved first, and nothing that changes or deletes your own work happens without your yes.";
const SWITCH: &str = "Co-Producer";
const COPY_PATH: &str = "Copy Path";
const COPY_PATH_LABEL: &str = "Copy the Co-Producer server's path";
/// Also the launch's Recovered Recordings ([`crate::launch_recovery`]).
pub(crate) const SHOW: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else {
    "Show in Files"
};
const SHOW_LABEL: &str = if cfg!(target_os = "macos") {
    "Show the notes and copies of unsaved songs in Finder"
} else {
    "Show the notes and copies of unsaved songs in Files"
};
const DELETE_NOTES: &str = "Delete…";
const DELETE_NOTES_LABEL: &str = "Delete the notes and copies of unsaved songs";
const NOTES_TITLE: &str = "Delete notes and copies?";
const NOTES_DELETE_LABEL: &str = "Delete the notes and copies of songs never saved";
const TIME_TITLE: &str = "Time";
const DELETE_TIME: &str = "Delete All Time Records…";
const DELETE_TIME_LABEL: &str = "Delete all time records";
const TIME_ALERT: &str = "Delete all time records?";
const TIME_ALERT_MESSAGE: &str = "This deletes everything VizDAW has counted about where your time goes, for every song. It cannot be undone.";
const REVOKE_ALL: &str = "Revoke All";
const REVOKE_ALL_LABEL: &str = "Revoke all approvals";

/// Everything the tab shows, read from the app once per draw.
struct Facts {
    set_up: bool,
    on: bool,
    status: &'static str,
    problem: Option<String>,
    copies: String,
    unsaved: Option<String>,
    unsaved_problem: Option<String>,
    approvals: Vec<ApprovalRow>,
    time_on: bool,
    overview: String,
    has_overview: bool,
    time_problem: Option<String>,
}

fn facts(cx: &App) -> Facts {
    match AppState::global(cx).read(cx).co_producer.as_ref() {
        Some(co) => Facts {
            set_up: true,
            on: co.settings.on(),
            status: co.settings.status(),
            problem: co.settings.problem().map(str::to_owned),
            copies: co.settings.copies_line(),
            unsaved: co.stand_ins.line(),
            unsaved_problem: co.stand_ins.problem().map(str::to_owned),
            approvals: co.settings.approval_rows().to_vec(),
            time_on: co.metrics.on(),
            overview: co.metrics.overview_line(),
            has_overview: co.metrics.overview().is_some(),
            time_problem: co.metrics.problem().map(str::to_owned),
        },
        None => Facts {
            set_up: false,
            on: false,
            status: OFF_SENTENCE,
            problem: None,
            copies: String::new(),
            unsaved: None,
            unsaved_problem: None,
            approvals: Vec::new(),
            time_on: false,
            overview: "No time records.".to_owned(),
            has_overview: false,
            time_problem: None,
        },
    }
}

/// A warning line.
fn warning(line: &str, scope: &mut RegistryScope) -> AnyElement {
    div()
        .text_color(rgb(tokens().state_warning))
        .child(text(line, scope))
        .into_any_element()
}

/// The switch's setting, as the developer channel runs it.
fn set(id: &'static str, want: bool, cx: &mut App) {
    let _ = run_app_wide(id, &[("on".to_owned(), ArgValue::Flag(want))], cx);
}

/// A question with Delete (destructive) and Cancel.
fn delete_ask(title: &str, message: &str, delete_label: &str) -> Ask {
    Ask {
        level: PromptLevel::Warning,
        message: title.to_owned(),
        detail: Some(message.to_owned()),
        buttons: vec![
            SheetButton::new("Delete", ButtonRole::Destructive).with_label(delete_label),
            SheetButton::new("Cancel", ButtonRole::Cancel).with_label("Cancel"),
        ],
    }
}

impl SettingsWindow {
    /// The tab shows: the saved copies of the open saved projects, the
    /// unsaved songs' folders, the approvals and the time overview are
    /// read once (Swift `.onAppear`, `:66-71`).
    pub(super) fn read_co_producer(&mut self, cx: &mut Context<Self>) {
        let sizes: Vec<_> = AppState::global(cx).update(cx, |s, _| {
            let mut docs: Vec<_> = s.windows().iter().map(|w| w.doc).collect();
            docs.sort();
            docs.dedup();
            docs.into_iter()
                .filter_map(|id| s.store.document(id))
                .filter(|d| !d.needs_save_as())
                .map(|d| d.session().co_producer_copies_size())
                .collect()
        });
        AppState::global(cx).update(cx, |s, cx| {
            if let Some(co) = s.co_producer.as_mut() {
                co.settings.read_copies(sizes);
                co.settings.read_approvals();
                co.metrics.refresh_overview();
            }
            cx.notify();
        });
        // The open songs' IDs come only through here; a direct call fails
        // safe.
        with_stand_ins(cx, |s| s.refresh());
        cx.notify();
    }

    /// Asks `ask` in this window; the Delete answer runs `then`.
    fn ask_then(
        &mut self,
        ask: Ask,
        window: AnyWindowHandle,
        then: fn(&mut App),
        cx: &mut Context<Self>,
    ) {
        let answer = crate::alerts::ask(window, ask.clone(), cx);
        cx.spawn(async move |this, cx| {
            if let Ok(i) = answer.await
                && ask.replaces(i)
            {
                this.update(cx, |_, cx| {
                    then(cx);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Delete…: asks first (the composer's own click).
    fn ask_delete_notes(&mut self, window: AnyWindowHandle, cx: &mut Context<Self>) {
        let message = match AppState::global(cx).read(cx).co_producer.as_ref() {
            Some(co) => co.stand_ins.confirm_message(),
            None => return,
        };
        let ask = delete_ask(NOTES_TITLE, &message, NOTES_DELETE_LABEL);
        self.ask_then(
            ask,
            window,
            |cx| {
                with_stand_ins(cx, |s| s.delete_all());
                AppState::global(cx).update(cx, |_, cx| cx.notify());
            },
            cx,
        );
    }

    /// Delete All Time Records…: asks first (the composer's own click).
    fn ask_delete_time(&mut self, window: AnyWindowHandle, cx: &mut Context<Self>) {
        let ask = delete_ask(TIME_ALERT, TIME_ALERT_MESSAGE, DELETE_TIME_LABEL);
        self.ask_then(
            ask,
            window,
            |cx| {
                let _ = run_app_wide(DELETE_TIME_RECORDS, &[], cx);
            },
            cx,
        );
    }

    pub(super) fn co_producer_tab(
        &mut self,
        scope: &mut RegistryScope,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let f = facts(cx);
        let t = tokens();
        let me = cx.entity().downgrade();
        let handle = window.window_handle();
        let want = !f.on;
        let mut body = div().flex().flex_col().gap(px(6.)).p_4();
        body = body
            .child(switch(
                "settings-co-producer",
                SWITCH,
                f.on,
                f.set_up,
                scope,
                move |_, cx| set(SETTING, want, cx),
            ))
            .child(caption(MEANING, scope))
            .child(
                div()
                    .text_color(rgb(t.text_primary))
                    .child(text(f.status, scope)),
            );
        if f.on {
            let path = live::server_path().display().to_string();
            let copied = path.clone();
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.))
                            .child(path.clone())
                            .child(scope.control(
                                "text",
                                &format!("The Co-Producer server's path: {path}"),
                                true,
                            )),
                    )
                    .child(button_as(
                        COPY_PATH,
                        COPY_PATH_LABEL,
                        true,
                        scope,
                        move |_, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        },
                    )),
            );
        }
        if f.set_up {
            body = body.child(caption(&f.copies, scope));
        }
        if let Some(p) = &f.problem {
            body = body.child(warning(p, scope));
        }
        if let Some(line) = &f.unsaved {
            let (show_me, delete_me) = (me.clone(), me.clone());
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(caption(line, scope)))
                    .child(button_as(SHOW, SHOW_LABEL, true, scope, move |_, cx| {
                        show_me.update(cx, |t, cx| t.show_unsaved(cx)).ok();
                    }))
                    .child(button_as(
                        DELETE_NOTES,
                        DELETE_NOTES_LABEL,
                        true,
                        scope,
                        move |_, cx| {
                            delete_me
                                .update(cx, |t, cx| t.ask_delete_notes(handle, cx))
                                .ok();
                        },
                    )),
            );
        }
        if let Some(p) = &f.unsaved_problem {
            body = body.child(warning(p, scope));
        }

        // Apps that may change songs without asking.
        body = body.child(section(APPROVALS_TITLE, scope));
        if f.approvals.is_empty() {
            body = body.child(caption(
                vizdaw_app::co_producer::settings::APPROVALS_EMPTY,
                scope,
            ));
        } else {
            for row in &f.approvals {
                let id = row.id.clone();
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.))
                                .child(row.text.clone())
                                .child(scope.control("text", &row.accessibility, true)),
                        )
                        .child(button_as(
                            "Revoke",
                            &format!("Revoke: {}", row.accessibility),
                            true,
                            scope,
                            move |_, cx| revoke(Some(&id), cx),
                        )),
                );
            }
            body = body.child(div().flex().flex_row().justify_end().child(button_as(
                REVOKE_ALL,
                REVOKE_ALL_LABEL,
                true,
                scope,
                |_, cx| revoke(None, cx),
            )));
        }

        // Time.
        let delete_time = me.clone();
        body = body
            .child(section(TIME_TITLE, scope))
            .child(switch(
                "settings-co-producer-time",
                CoProducerMetrics::LABEL,
                f.time_on,
                f.set_up,
                scope,
                move |_, cx| set(METRICS_SETTING, !f.time_on, cx),
            ))
            .child(caption(CoProducerMetrics::CAPTION, scope))
            .child(
                div()
                    .text_color(rgb(t.text_primary))
                    .child(text(&f.overview, scope)),
            )
            .child(div().flex().flex_row().justify_end().child(button_as(
                DELETE_TIME,
                DELETE_TIME_LABEL,
                f.has_overview,
                scope,
                move |_, cx| {
                    delete_time
                        .update(cx, |t, cx| t.ask_delete_time(handle, cx))
                        .ok();
                },
            )));
        if let Some(p) = &f.time_problem {
            body = body.child(warning(p, scope));
        }
        body.into_any_element()
    }

    /// Show in Finder (Files): opens the unsaved songs' folder, off the UI
    /// thread, with the system's own command.
    fn show_unsaved(&mut self, cx: &mut Context<Self>) {
        let folder = match AppState::global(cx).read(cx).co_producer.as_ref() {
            Some(co) => co.stand_ins.folder().display().to_string(),
            None => return,
        };
        let Some(opener) = cx.try_global::<NotesOpenerGlobal>().map(|g| g.0.clone()) else {
            return;
        };
        cx.background_executor()
            .spawn(async move {
                opener.open(&folder);
            })
            .detach();
    }
}

/// Revoke one approval, or all (`None`).
fn revoke(key: Option<&str>, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        if let Some(co) = s.co_producer.as_mut() {
            match key {
                Some(k) => co.settings.revoke(k),
                None => co.settings.revoke_all(),
            }
        }
        cx.notify();
    });
}
