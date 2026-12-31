//! The Preset button in the header of a plug-in window, its menu, and the
//! work the menu starts. [`PresetMenu`] decides every line; here it is
//! drawn, and a preset's file is read off the UI thread.
//!
//! The list is read again each time the menu opens, as another running copy
//! may have changed it; until it is here, the last one shows.

use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement, ParentElement, Styled, WeakEntity, Window, div, px, rgb};
use vizdaw_app::DocId;
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::plugin_prefs::SHOW_PRESETS_FOLDER;
use vizdaw_app::presets::{
    self, LOAD, OwnAct, PRESET, PRESET_FAILED, PresetFace, PresetLine, PresetMenu, SAVE,
};
use vizdaw_ffi::{OwnPresetRow, PresetDone, PresetFrom};

use super::AppState;
use super::view::{Menu, PluginWindowView, colors, popup_cascade, popup_face};
use crate::appearance::ThemedCorners as _;
use crate::cascade_menu::{CascadeEntry, OnOpen, Pick};
use crate::registry::RegistryScope;

/// What a row of the menu asks the user before anything is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetAsk {
    /// A name for the sound the plug-in has.
    Save,
    /// Another name for this preset.
    Rename(OwnPresetRow),
    /// Whether this preset goes to the Trash.
    Delete(OwnPresetRow),
}

/// The one place Save Preset…, Rename and Delete lead to: the dialog for
/// `ask` on slot `slot` opens here. There are no dialogs yet.
pub(super) fn ask(doc: DocId, slot: u64, ask: PresetAsk, cx: &mut App) {
    #[cfg(feature = "test-support")]
    AppState::global(cx).update(cx, |s, _| {
        s.plugin_windows.preset_asks.push((doc, slot, ask));
    });
    #[cfg(not(feature = "test-support"))]
    let _ = (doc, slot, ask, cx);
}

/// Lists the user's presets for slot `slot` again. A list that cannot be
/// read leaves the last one.
pub(super) fn list(doc: DocId, slot: u64, cx: &mut App) {
    let store = &AppState::global(cx).read(cx).store;
    let Some(Ok(work)) = store.document(doc).map(|d| presets::list(d, slot)) else {
        return;
    };
    let read = cx.background_executor().spawn(async move { work.run() });
    cx.spawn(async move |cx| {
        let done = read.await;
        cx.update(|cx| {
            AppState::global(cx).update(cx, |s, cx| {
                s.store
                    .with_document(doc, |d, _| presets::finish_list(done, d).ok());
                s.plugin_windows.read_presets(doc, &s.store);
                cx.notify();
            });
        });
    })
    .detach();
}

/// Loads preset `name` into slot `slot` of `doc`, one undo step; `mark`
/// tells two of the user's with one name apart. A failure is the alert
/// "Preset Failed", and the plug-in keeps its sound. While another one is
/// still loading into the slot, nothing happens.
pub fn load(
    doc: DocId,
    slot: u64,
    name: &str,
    from: PresetFrom,
    mark: Option<String>,
    cx: &mut App,
) {
    let app = AppState::global(cx);
    if app.read(cx).plugin_windows.is_preset_loading(doc, slot) {
        return;
    }
    let begun = app.update(cx, |s, cx| {
        cx.notify();
        s.store.with_document(doc, |d, _| {
            d.set_status(None);
            presets::load(d, slot, name, from, mark)
                .map_err(|e| d.alert = Some(AlertItem::new(PRESET_FAILED, e.message)))
                .ok()
        })
    });
    let Some(work) = begun.flatten() else {
        return;
    };
    if !work.has_files() {
        return loaded(doc, work.run(), cx);
    }
    app.update(cx, |s, _| s.plugin_windows.preset_loads.push((doc, slot)));
    let read = cx.background_executor().spawn(async move { work.run() });
    cx.spawn(async move |cx| {
        let done = read.await;
        cx.update(|cx| {
            AppState::global(cx).update(cx, |s, _| {
                let loads = &mut s.plugin_windows.preset_loads;
                loads.retain(|l| *l != (doc, slot));
            });
            loaded(doc, done, cx);
        });
    })
    .detach();
}

/// The file is read: the preset goes into the plug-in and the song.
fn loaded(doc: DocId, done: PresetDone, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        s.store.with_document(doc, |d, _| {
            if let Err(e) = presets::finish(LOAD, done, d) {
                d.alert = Some(AlertItem::new(PRESET_FAILED, e.message));
            }
        });
        s.plugin_windows.read_presets(doc, &s.store);
        cx.notify();
    });
}

/// The button and, when `open`, its menu with submenu `sub` open; none for
/// a slot without presets. `loading`: a preset is still loading into it.
pub(super) fn popup(
    view: &WeakEntity<PluginWindowView>,
    menu: &PresetMenu,
    open: bool,
    sub: Option<OwnAct>,
    loading: bool,
    scope: &mut RegistryScope,
) -> Option<AnyElement> {
    let PresetFace { text, off } = menu.face.as_ref()?;
    let id = "plugin-preset".into();
    let value = off.as_ref().unwrap_or(text);
    let opens = off.is_none().then_some(Menu::Preset);
    let face = popup_face(view, id, PRESET, text, value, opens, scope)
        // A long name is cut, so the header fits the least window.
        .flex_shrink_1()
        .min_w(px(48.));
    if let Some(why) = off {
        return Some(crate::sheet_host::with_help(face, why.clone()).into_any_element());
    }
    if !open {
        return Some(face.into_any_element());
    }
    let mut menu = menu.clone();
    if loading {
        menu = menu.while_loading();
    }
    // Each row's own submenu: by what it does and not by its place, which
    // moves when the list is read again.
    let subs: Vec<Option<OwnAct>> = (menu.lines.iter())
        .map(|l| match l {
            PresetLine::Own {
                act, enabled: true, ..
            } => Some(*act),
            _ => None,
        })
        .collect();
    let path: Vec<usize> = (sub.is_some())
        .then(|| subs.iter().position(|s| *s == sub))
        .flatten()
        .into_iter()
        .collect();
    let entries = (menu.lines.into_iter())
        .map(|line| entry(view, line, sub))
        .collect();
    let opening = view.clone();
    let on_open: OnOpen = Rc::new(move |path, _: &mut Window, cx: &mut App| {
        let sub = path.first().and_then(|i| subs.get(*i).copied()).flatten();
        opening.update(cx, |v, cx| v.open_presets(sub, cx)).ok();
    });
    let list = popup_cascade(view, "plugin-preset-menu", entries, &path, on_open, scope);
    // Over the face, so that nothing moves.
    let ring = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .round_px(4.)
        .border_1()
        .border_color(rgb(colors::open()));
    Some(face.child(ring).children(list).into_any_element())
}

/// `line` as a row of the menu. The rows of a submenu are made only while
/// it is open: there may be two thousand.
fn entry(
    view: &WeakEntity<PluginWindowView>,
    line: PresetLine,
    sub: Option<OwnAct>,
) -> CascadeEntry {
    let title = line.title().to_owned();
    let plain = |title, enabled, command, pick| CascadeEntry::Listed {
        title,
        checked: None,
        enabled,
        command,
        pick,
    };
    match line {
        PresetLine::Heading(_) => CascadeEntry::Heading(title),
        PresetLine::Separator => CascadeEntry::Separator,
        PresetLine::Note(_) => plain(title, false, LOAD, Rc::new(|_, _| {})),
        PresetLine::Preset {
            name,
            from,
            mark,
            ticked,
            enabled,
        } => CascadeEntry::Listed {
            title,
            checked: Some(ticked),
            enabled,
            command: LOAD,
            pick: pick(view, move |doc, slot, cx| {
                load(doc, slot, &name, from, mark.clone(), cx);
            }),
        },
        PresetLine::Save { enabled } => {
            let pick = pick(view, |doc, slot, cx| ask(doc, slot, PresetAsk::Save, cx));
            plain(title, enabled, SAVE, pick)
        }
        PresetLine::ShowFolder => {
            let pick = pick(view, |doc, slot, cx| {
                crate::control::show_presets_folder(Some(slot), doc, cx);
            });
            plain(title, true, SHOW_PRESETS_FOLDER, pick)
        }
        PresetLine::Own {
            act,
            enabled,
            presets,
        } => {
            let row = |preset: OwnPresetRow| {
                let title = preset.name.clone();
                let what = match act {
                    OwnAct::Rename => PresetAsk::Rename(preset),
                    OwnAct::Delete => PresetAsk::Delete(preset),
                };
                let pick = pick(view, move |doc, slot, cx| ask(doc, slot, what.clone(), cx));
                plain(title, true, act.command(), pick)
            };
            let shown = if sub == Some(act) { presets } else { vec![] };
            CascadeEntry::Submenu {
                title,
                enabled,
                help: None,
                items: shown.into_iter().map(row).collect(),
            }
        }
    }
}

/// The pick of a row: the menu closes, and `f` runs for the window's slot.
fn pick(view: &WeakEntity<PluginWindowView>, f: impl Fn(DocId, u64, &mut App) + 'static) -> Pick {
    let view = view.clone();
    Rc::new(move |_, cx| {
        let place = view.update(cx, |v, cx| {
            v.close_menu(cx);
            v.place(cx)
        });
        if let Ok(Some((doc, slot))) = place {
            f(doc, slot, cx);
        }
    })
}
