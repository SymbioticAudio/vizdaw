//! The Preset button in the header of a plug-in window, its menu, and the
//! work the menu starts. [`PresetMenu`] decides every line; here it is
//! drawn, and a preset's file is read off the UI thread.
//!
//! The list is read again each time the menu opens, as another running copy
//! may have changed it; until it is here, the last one shows.

use std::rc::Rc;
use std::time::Duration;

use core_control::{ControlError, ErrorCode};
use gpui::{
    AnyElement, AnyWindowHandle, App, IntoElement, ParentElement, Styled, WeakEntity, Window, div,
    px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::plugin_prefs::SHOW_PRESETS_FOLDER;
use vizdaw_app::presets::{
    self, LOAD, NO_PLUGIN_WINDOW, OwnAct, PRESET, PRESET_FAILED, PresetFace, PresetLine,
    PresetMenu, SAVE,
};
use vizdaw_ffi::{OwnPresetRow, PresetDone, PresetFrom};

use super::view::{Menu, PluginWindowView, colors, popup_cascade, popup_face};
use super::{AppState, PresetLoad};
use crate::appearance::ThemedCorners as _;
use crate::cascade_menu::{CascadeEntry, OnOpen, Pick};
use crate::registry::RegistryScope;

/// A load that takes longer says so on the button.
const SLOW: Duration = Duration::from_millis(500);
/// What it says then.
const LOADING: &str = "Loading\u{2026}";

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
/// `ask` on slot `slot` opens, once the click or the key is done with.
pub(super) fn ask(doc: DocId, slot: u64, ask: PresetAsk, cx: &mut App) {
    #[cfg(feature = "test-support")]
    AppState::global(cx).update(cx, |s, _| {
        s.plugin_windows.preset_asks.push((doc, slot, ask.clone()));
    });
    super::later(cx, move |cx| {
        crate::sheets::preset_name::open(doc, slot, ask, cx);
    });
}

/// Lists the user's presets for slot `slot` again, then calls `then`. A list
/// that cannot be read leaves the last one.
pub(crate) fn list(doc: DocId, slot: u64, cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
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
            then(cx);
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
    let delay = preset_delay(cx);
    if !work.has_files() && delay.is_none() {
        return loaded(doc, work.run(), cx);
    }
    let load = PresetLoad {
        doc,
        slot,
        slow: false,
        _timer: cx.spawn(async move |cx| {
            cx.background_executor().timer(SLOW).await;
            cx.update(|cx| slow(doc, slot, cx));
        }),
    };
    app.update(cx, |s, _| s.plugin_windows.preset_loads.push(load));
    let wait = delay.map(|d| cx.background_executor().timer(d));
    let read = cx.background_executor().spawn(async move {
        if let Some(wait) = wait {
            wait.await;
        }
        work.run()
    });
    cx.spawn(async move |cx| {
        let done = read.await;
        cx.update(|cx| {
            AppState::global(cx).update(cx, |s, _| {
                let loads = &mut s.plugin_windows.preset_loads;
                loads.retain(|l| (l.doc, l.slot) != (doc, slot));
            });
            loaded(doc, done, cx);
        });
    })
    .detach();
}

/// Preset command `id` from a key in `window`
/// ([`PluginWindowView::preset_key`]); any but a plug-in's refuses it.
pub(crate) fn key(id: &str, window: AnyWindowHandle, cx: &mut App) -> Result<(), ControlError> {
    let no = || ControlError::new(ErrorCode::Unavailable, NO_PLUGIN_WINDOW);
    let window = window.downcast::<PluginWindowView>().ok_or_else(no)?;
    window
        .update(cx, |v, window, cx| v.preset_key(id, window, cx))
        .map_err(|_| no())?
}

/// The load into slot `slot` takes a while.
fn slow(doc: DocId, slot: u64, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        let loads = &mut s.plugin_windows.preset_loads;
        for l in loads.iter_mut().filter(|l| (l.doc, l.slot) == (doc, slot)) {
            l.slow = true;
        }
        cx.notify();
    });
}

/// How long preset work takes at least: nothing, but in tests.
pub(crate) fn preset_delay(cx: &App) -> Option<Duration> {
    #[cfg(feature = "test-support")]
    return AppState::global(cx).read(cx).plugin_windows.preset_delay;
    #[cfg(not(feature = "test-support"))]
    {
        let _ = cx;
        None
    }
}

/// Every load, save, rename and delete takes at least `delay`.
#[cfg(feature = "test-support")]
pub fn set_preset_delay(delay: Option<Duration>, cx: &mut App) {
    AppState::global(cx).update(cx, |s, _| s.plugin_windows.preset_delay = delay);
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
/// a slot without presets. `loading`: a preset is still loading into it,
/// and whether that takes a while.
pub(super) fn popup(
    view: &WeakEntity<PluginWindowView>,
    menu: &PresetMenu,
    open: bool,
    sub: Option<OwnAct>,
    loading: Option<bool>,
    scope: &mut RegistryScope,
) -> Option<AnyElement> {
    let PresetFace { text, off } = menu.face.as_ref()?;
    let text = match (off, loading) {
        (None, Some(true)) => LOADING,
        _ => text,
    };
    let id = "plugin-preset".into();
    let value = off.as_deref().unwrap_or(text);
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
    if loading.is_some() {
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
        PresetLine::Note(_) => CascadeEntry::Note(title),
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
