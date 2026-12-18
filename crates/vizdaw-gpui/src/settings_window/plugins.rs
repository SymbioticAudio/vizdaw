//! Settings › Plug-ins (Swift `PluginSettingsView.swift`, 500 wide): a
//! switch per plug-in format (owner 2026-12-02), then "Put
//! an EQ on new channels", the picker of which EQ that is, and "Install
//! Multi-Q for other apps". Everything lives in the app's
//! [`PluginPrefs`]; this view only reads it. The installed effects are
//! read off the UI thread when the tab shows, and the install (a bundle
//! copy) runs off it too; something already in the way asks "Replace the
//! … in your Components folder?" before replacing it.
//!
//! [`PluginPrefs`]: vizdaw_app::plugin_prefs::PluginPrefs

use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, Context, IntoElement, ParentElement, Styled, Window, div, px,
    rgb,
};
use vizdaw_app::plugin_browser::PluginBrowserModel;
use vizdaw_app::plugin_prefs::{
    CHANNEL_EQ_NAME, InstallOutcome, NO_BUNDLED_EQ, PluginPrefs, eq_of, is_multiq,
};
use vizdaw_app::plugins::{format_folder, format_label, platform_formats};
use vizdaw_app::session::CoreCalls;
use vizdaw_ffi::bundled::DefaultEqRow;
use vizdaw_ffi::catalog::CatalogRowFfi;
use vizdaw_ffi::snapshot::PluginFormatTag;

use super::keys::button;
use super::{AudioMenu, Pick, SettingsWindow, caption, form_row, read_off_thread, switch, text};
use crate::app_state::AppState;
use crate::cascade_menu::{CascadeEntry, cascade};
use crate::controls;
use crate::registry::RegistryScope;
use crate::sheet_host::Ask;
use crate::strip_palette::tokens;

/// The tab's content height: the formats' switches, then the EQ.
pub const PLUGINS_HEIGHT: f32 = 505.;
/// What the formats' switches do.
pub const FORMATS_CAPTION: &str = "Plug-ins of a format that is off are not scanned or offered. Projects that use them still load them.";

/// A format's switch ("Use AU plug-ins").
fn format_switch(format: PluginFormatTag) -> (&'static str, &'static str) {
    match format {
        PluginFormatTag::Au => ("settings-use-au", "Use AU plug-ins"),
        PluginFormatTag::Clap => ("settings-use-clap", "Use CLAP plug-ins"),
        PluginFormatTag::Vst3 => ("settings-use-vst3", "Use VST3 plug-ins"),
        // Built-ins are always on; no switch lists them.
        PluginFormatTag::Builtin => ("settings-use-builtin", "Use built-in effects"),
    }
}

/// The switch's label (and its accessibility label).
const SWITCH: &str = "Put an EQ on new channels";
/// The picker's label.
const PICKER: &str = "EQ for new channels";
/// What the replace question says under its title.
const REPLACE_DETAIL: &str = "Something is already installed under that name.";

/// Changes the plug-in settings with `f` (core first, saved after).
fn edit(cx: &mut App, f: impl FnOnce(&mut PluginPrefs, &mut vizdaw_app::Prefs, &dyn CoreCalls)) {
    AppState::global(cx).update(cx, |s, cx| {
        let core = s.store.core();
        f(&mut s.plugins, &mut s.prefs, core.as_ref());
        cx.notify();
    });
}

fn pick_eq(choice: Option<DefaultEqRow>) -> Pick {
    Rc::new(move |_, cx| {
        let choice = choice.clone();
        edit(cx, move |p, prefs, core| {
            let _ = p.set_default_eq(choice, prefs, core);
        });
    })
}

/// A built-in item's title: "Channel EQ (built in)".
fn built_in(name: &str) -> String {
    format!("{name} (built in)")
}

/// The picker's face: what is chosen (plugin-suite Task 9: no choice is
/// Channel EQ; Multi-Q shows as built in).
fn eq_face(p: &PluginPrefs, read: bool) -> String {
    match p.default_eq() {
        Some(c) if p.default_eq_available() || !read => {
            if c.format == PluginFormatTag::Clap && c.id == vizdaw_app::plugin_prefs::MULTIQ_CLAP_ID
            {
                built_in(&c.name)
            } else {
                format!("{} ({})", c.name, format_label(c.format))
            }
        }
        Some(c) => format!("{} (not available)", c.name),
        None => built_in(CHANNEL_EQ_NAME),
    }
}

/// The picker's menu: Channel EQ, Multi-Q where usable, the installed
/// effects in their formats' folders and their makers' in those (as the
/// plug-in browser has them), and the chosen one when it is missing.
fn eq_items(p: &PluginPrefs, read: bool) -> Vec<CascadeEntry> {
    let chosen = p.default_eq();
    let item = |title: String, checked: bool, choice: Option<DefaultEqRow>| CascadeEntry::Item {
        title,
        checked,
        enabled: true,
        icon: None,
        pick: pick_eq(choice),
    };
    let mut items = vec![item(built_in(CHANNEL_EQ_NAME), chosen.is_none(), None)];
    let (multiq, installed): (Vec<CatalogRowFfi>, Vec<CatalogRowFfi>) = p
        .eq_choices()
        .iter()
        .cloned()
        .partition(|r| is_multiq(&r.plugin));
    for r in multiq.into_iter().take(1) {
        let c = eq_of(&r.plugin);
        let checked = chosen.is_some_and(|d| d.format == c.format && d.id == c.id);
        items.push(item(built_in(&c.name), checked, Some(c)));
    }
    for (format, makers) in PluginBrowserModel::by_format(&installed, "") {
        let effect = |r: CatalogRowFfi| {
            let c = eq_of(&r.plugin);
            let checked = chosen.is_some_and(|d| d.format == c.format && d.id == c.id);
            item(
                format!("{} ({})", c.name, format_label(c.format)),
                checked,
                Some(c),
            )
        };
        let makers = makers.into_iter().map(|(vendor, rows)| {
            CascadeEntry::submenu(vendor, rows.into_iter().map(effect).collect())
        });
        items.push(CascadeEntry::submenu(
            format_folder(format),
            makers.collect(),
        ));
    }
    // Before the first read the choice is shown as itself; after it, a
    // choice nobody offers is not available.
    if let Some(c) = chosen.filter(|_| !p.default_eq_available()) {
        items.push(item(eq_face(p, read), true, Some(c.clone())));
    }
    items
}

/// Whether Settings › Plug-ins offers "Install Multi-Q for other apps".
/// Off until VizDAW has a Developer ID (owner, 2026-12-04, bug B-005): the
/// cargo feature `multiq-install` brings it back, and the command
/// `plugins.install_multiq` with it.
pub const MULTIQ_INSTALL_OFFERED: bool = cfg!(feature = "multiq-install");

impl SettingsWindow {
    /// The tab shows: the installed effects are read again, off the UI
    /// thread; only the newest read lands.
    pub(super) fn read_eqs(&mut self, cx: &mut Context<Self>) {
        self.eq_gen += 1;
        let generation = self.eq_gen;
        let core = AppState::global(cx).read(cx).store.core();
        read_off_thread(
            cx,
            move || PluginPrefs::read(core.as_ref()),
            move |t, read, cx| {
                let Some(read) = read else { return };
                if t.eq_gen != generation {
                    return;
                }
                t.eqs_read = true;
                AppState::global(cx).update(cx, |s, cx| {
                    s.plugins.apply_read(read);
                    cx.notify();
                });
                cx.notify();
            },
        );
    }

    /// The Install button (and the Replace answer): the copy runs off the
    /// UI thread; something in the way asks before replacing it.
    fn install_multiq(&mut self, replace: bool, window: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.installing {
            return;
        }
        let (dest, core, name) = {
            let s = AppState::global(cx).read(cx);
            if !s.plugins.can_install() {
                return;
            }
            (
                s.plugins.install_destination().map(str::to_owned),
                s.store.core(),
                s.plugins.bundled_eq_name().map(str::to_owned),
            )
        };
        self.installing = true;
        read_off_thread(
            cx,
            move || core.install_multiq(dest, replace),
            move |t, result, cx| {
                t.installing = false;
                let Some(result) = result else { return };
                let outcome = AppState::global(cx).update(cx, |s, cx| {
                    let outcome = s.plugins.finish_install(result);
                    cx.notify();
                    outcome
                });
                cx.notify();
                if outcome == InstallOutcome::AskReplace {
                    t.ask_replace(name.as_deref().unwrap_or("the bundled EQ"), window, cx);
                }
            },
        );
    }

    /// "Replace the … in your Components folder?"
    fn ask_replace(&mut self, name: &str, window: AnyWindowHandle, cx: &mut Context<Self>) {
        let ask = Ask::replace(
            &format!("Replace the {name} in your Components folder?"),
            Some(REPLACE_DETAIL),
        );
        let answer = crate::alerts::ask(window, ask.clone(), cx);
        cx.spawn(async move |this, cx| {
            if let Ok(i) = answer.await
                && ask.replaces(i)
            {
                this.update(cx, |t, cx| t.install_multiq(true, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// The EQ picker, its menu open under it.
    fn eq_picker(
        &mut self,
        face: &str,
        items: Vec<CascadeEntry>,
        enabled: bool,
        scope: &mut RegistryScope,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        let (toggling, opening, closing) = (me.clone(), me.clone(), me);
        let face = controls::menu_face(PICKER, face, None, enabled, scope, move |_, cx| {
            toggling
                .update(cx, |t, cx| t.toggle_menu(AudioMenu::Eq, cx))
                .ok();
        });
        let mut holder = div()
            .relative()
            .w(px(240.))
            .h(px(controls::menu_face::HEIGHT as f32))
            .child(face);
        if enabled && self.menu == Some(AudioMenu::Eq) {
            holder = holder.children(cascade(
                "settings-eq-menu",
                items,
                &self.eq_open,
                None,
                Rc::new(move |path, _, cx| {
                    opening
                        .update(cx, |t, cx| {
                            t.eq_open = path;
                            cx.notify();
                        })
                        .ok();
                }),
                Rc::new(move |_, cx| {
                    closing.update(cx, |t, cx| t.close_menu(cx)).ok();
                }),
                &mut scope.container(),
            ));
        }
        holder.into_any_element()
    }

    pub(super) fn plugins_tab(
        &mut self,
        scope: &mut RegistryScope,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (
            items,
            face,
            on,
            switch_enabled,
            bundled,
            can_install,
            note,
            caption_text,
            status,
            problem,
        ) = {
            let p = &AppState::global(cx).read(cx).plugins;
            (
                eq_items(p, self.eqs_read),
                eq_face(p, self.eqs_read),
                p.new_channel_eq(),
                // Plugin-suite Task 9: Channel EQ is always there.
                true,
                p.bundled_eq_name().map(str::to_owned),
                p.can_install(),
                p.note().map(str::to_owned),
                format!(
                    "New channels, new buses and the master of new projects start with {} in their EQ slot. Projects you already have are not changed.",
                    p.default_eq_name()
                ),
                p.status().map(str::to_owned),
                p.problem().map(str::to_owned),
            )
        };
        let t = tokens();
        let eq_name = bundled.as_deref().unwrap_or("the bundled EQ");

        let toggle = switch(
            "settings-new-channel-eq",
            SWITCH,
            on,
            switch_enabled,
            scope,
            move |_, cx| {
                edit(cx, move |p, prefs, core| {
                    let _ = p.set_new_channel_eq(!on, prefs, core);
                });
            },
        );
        let picker = self.eq_picker(&face, items, on, scope, cx);

        let mut body = div().flex().flex_col().gap(px(6.)).p_4();
        for &format in platform_formats() {
            let on = AppState::global(cx).read(cx).plugins.format_on(format);
            let (id, label) = format_switch(format);
            let me = cx.entity().downgrade();
            body = body.child(switch(id, label, on, true, scope, move |_, cx| {
                AppState::global(cx).update(cx, |s, cx| {
                    s.set_plugin_format_on(format, !on);
                    cx.notify();
                });
                // The EQ picker's effects too.
                me.update(cx, |t, cx| t.read_eqs(cx)).ok();
            }));
        }
        // B-021: the Plugin Manager opens from here too (the Window menu
        // keeps its entry); the label is the window's own title.
        let manager = button(vizdaw_app::plugin_manager::TITLE, true, scope, |_, cx| {
            crate::plugin_manager_window::open_plugin_manager(cx);
        });
        body = body
            .child(caption(FORMATS_CAPTION, scope))
            .child(div().flex().flex_row().child(manager))
            .child(div().h(px(1.)).my(px(6.)).flex_none().bg(t.separator));
        body = body.child(toggle).child(form_row(PICKER, picker, scope));
        if let Some(n) = note {
            body = body.child(
                div()
                    .text_color(rgb(t.state_warning))
                    .child(text(&n, scope)),
            );
        }
        body = body.child(caption(&caption_text, scope));
        if MULTIQ_INSTALL_OFFERED {
            let me = cx.entity().downgrade();
            let handle = window.window_handle();
            let install = button(
                &format!("Install {eq_name} for other apps"),
                can_install && !self.installing,
                scope,
                move |_, cx| {
                    me.update(cx, |t, cx| t.install_multiq(false, handle, cx))
                        .ok();
                },
            );

            body = body
                .child(div().flex().flex_row().child(install))
                .child(caption(
                    "Copies the Audio Unit to your Components folder, so projects you take to other apps keep their EQ settings.",
                    scope,
                ));
        }
        if MULTIQ_INSTALL_OFFERED && bundled.is_none() {
            body = body.child(
                div()
                    .text_color(rgb(t.state_warning))
                    .child(text(NO_BUNDLED_EQ, scope)),
            );
        }
        if let Some(s) = status {
            body = body.child(div().text_color(rgb(t.text_primary)).child(text(&s, scope)));
        }
        if let Some(p) = Self::problem_line(problem, scope) {
            body = body.child(p);
        }
        body.into_any_element()
    }
}
