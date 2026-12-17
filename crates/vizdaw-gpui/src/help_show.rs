//! Show › (`help.show {command}`, Help slice Task 9, spec ruling 7): it
//! points at a command in the app and never runs it, so no song changes.
//! In this order:
//!
//! 1. The command has an item in the current menus: that menu opens with
//!    the item highlighted. Off macOS the front document window's own
//!    menu bar opens it ([`ShowOutcome::Menu`]). On macOS GPUI and AppKit
//!    have no call that opens a menu-bar menu, so, as with no document
//!    window anywhere, the Manual window draws a copy of the menu with
//!    the item highlighted and its path at the top
//!    ([`ShowOutcome::MenuCopy`]); choosing it there runs it as the menu
//!    would.
//! 2. Else a control the front document window drew last frame runs it:
//!    an outline flashes over it for [`FLASH_MS`] ([`ShowOutcome::Flash`]).
//! 3. Else the status says where its key is ([`ShowOutcome::NoPlace`]).
//!
//! The Manual window's status line follows the outcome (the third's text,
//! or nothing). A window closed before its flash or copy ends drops them
//! with it.

use gpui::App;
use serde_json::{Value, json};

use crate::app_state::AppState;
use crate::menus::{self, ItemPath};

/// How long a control flashes.
pub const FLASH_MS: u64 = 1500;

/// Where Show › pointed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShowOutcome {
    /// The front document window's menu bar opened at the item.
    Menu(ItemPath),
    /// The Manual window drew a copy of the menu, the item highlighted.
    MenuCopy(ItemPath),
    /// A control flashed in the front document window.
    Flash { title: String },
    /// Nowhere: the line that says so.
    NoPlace(String),
}

impl ShowOutcome {
    /// The status line the outcome leaves (only [`ShowOutcome::NoPlace`]
    /// has one).
    pub fn status(&self) -> Option<&str> {
        match self {
            ShowOutcome::NoPlace(text) => Some(text),
            _ => None,
        }
    }

    /// The channel's answer to `help.show`.
    pub fn json(&self) -> Value {
        let (shown, path) = match self {
            ShowOutcome::Menu(p) => ("menu", json!(p.titles)),
            ShowOutcome::MenuCopy(p) => ("menu_copy", json!(p.titles)),
            ShowOutcome::Flash { .. } => ("flash", Value::Null),
            ShowOutcome::NoPlace(_) => ("none", Value::Null),
        };
        json!({
            "command": "help.show",
            "shown": shown,
            "path": path,
            "status": self.status(),
        })
    }
}

/// What the status says of `title` with no menu item or control: its key
/// (`key`, as menus show it), or where to give it one.
pub fn no_place_text(title: &str, key: Option<&str>) -> String {
    match key {
        Some(k) => format!("{title} has no menu item or button. Its key is {k}."),
        None => {
            format!("{title} has no menu item or button. Give it a key in Settings \u{203a} Keys.")
        }
    }
}

/// Where a menu copy hangs: under the Manual's Show › of a result, or
/// under a command link in the page (by their draw index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyAnchor {
    Result(usize),
    Link(usize),
}

/// Show › for command `id` (spec ruling 7). Call it outside any window's
/// update.
pub fn show_command(id: &str, cx: &mut App) -> ShowOutcome {
    show_at(id, None, cx)
}

/// [`show_command`], a menu copy hanging from `anchor` when given.
pub(crate) fn show_at(id: &str, anchor: Option<CopyAnchor>, cx: &mut App) -> ShowOutcome {
    let app = AppState::global(cx);
    let (model, front, key) = {
        let s = app.read(cx);
        let doc = s.store.front();
        let model = menus::menu_model(doc.and_then(|d| s.store.document(d)), s.keys.keymap());
        let front = doc
            .and_then(|d| s.window_of(d))
            .and_then(|w| w.document_window());
        let key = menus::key_text(id, s.keys.keymap(), cfg!(target_os = "macos"));
        (model, front, key)
    };
    let title = core_control::registry::find(id).map_or(id, |c| c.title);
    let outcome = if let Some(path) = menus::find_item(&model, id) {
        let opened = !cfg!(target_os = "macos")
            && front.is_some_and(|w| {
                w.update(cx, |v, window, cx| {
                    let Some(bar) = v.menu_bar_mut() else {
                        return false;
                    };
                    bar.set_model(model.clone());
                    bar.open_highlighted(&path);
                    window.activate_window();
                    crate::co_producer::probe::menu_began(cx);
                    cx.notify();
                    true
                })
                .unwrap_or(false)
            });
        if opened {
            ShowOutcome::Menu(path)
        } else {
            crate::manual_window::show_menu_copy(&model, &path, anchor, cx);
            ShowOutcome::MenuCopy(path)
        }
    } else if let Some((w, bounds)) = front.and_then(|w| {
        let v = w.read(cx).ok()?;
        let r = v.registry().borrow();
        let e = r.doing(id)?;
        Some((w, r.visible_part(e).unwrap_or(e.bounds)))
    }) && w
        .update(cx, |v, window, cx| {
            window.activate_window();
            v.flash(title, bounds, cx);
        })
        .is_ok()
    {
        ShowOutcome::Flash {
            title: title.to_owned(),
        }
    } else {
        ShowOutcome::NoPlace(no_place_text(title, key.as_deref()))
    };
    crate::manual_window::set_status(outcome.status(), cx);
    outcome
}
