//! The log a tester can send (Help › Save Log File…): what starts it at
//! launch, and the save. It is [`core_fsafe::app_log`]'s; nothing sends it.

use std::io::Write as _;
use std::path::Path;

use core_fsafe::app_log;
use gpui::App;
use vizdaw_app::AlertItem;
use vizdaw_app::panels;

use crate::app_state::AppState;
use crate::file_panels::{PanelPlace, choose_save};

/// Starts this run's log. One that cannot start prints a line, and the app
/// runs without it.
pub(crate) fn start() {
    app_log::log_panics();
    let started = match app_log::own_folder() {
        Some(folder) => app_log::start(&folder, &vizdaw_app::about::title()),
        None => Err(std::io::Error::other("no home folder")),
    };
    if let Err(e) = started {
        core_fsafe::app_log!("no log file: {e}");
    }
}

/// Writes the log to `path`, never over a file already there.
pub(crate) fn write_new(path: &Path) -> std::io::Result<()> {
    let text = app_log::collect()?;
    std::fs::File::create_new(path)?.write_all(text.as_bytes())
}

/// Help › Save Log File…: asks where, then writes it. A save that fails is
/// an alert. The panel needs a window to ask in: with none open, the alert
/// says to open one.
pub fn save(cx: &mut App) {
    let window = cx.active_window().or_else(|| cx.windows().first().copied());
    let Some(window) = window else {
        failed("Open a project window first.", cx);
        return;
    };
    let chosen = choose_save(&panels::LOG_TEXT, PanelPlace::default(), window, cx);
    cx.spawn(async move |cx| {
        let path = match chosen.await {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(e) => return cx.update(|cx| failed(&e, cx)),
        };
        // The panel asked before replacing.
        let written = app_log::collect().and_then(|text| std::fs::write(&path, text));
        if let Err(e) = written {
            cx.update(|cx| failed(&e.to_string(), cx));
        }
    })
    .detach();
}

fn failed(why: &str, cx: &mut App) {
    let item = AlertItem::new("The log file could not be saved", why);
    AppState::global(cx).update(cx, |s, cx| {
        s.store.post_alert(item);
        cx.notify();
    });
}
