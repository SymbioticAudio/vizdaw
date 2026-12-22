//! The Modify menu of the editors: the menu bar's Modify menu, the same
//! in every editor's bar (the button "Modify ▾") and at the pointer on a
//! right-click, in the bottom pane and in the editor windows. It acts on
//! the selected notes. In a List it leaves alone the kinds the list
//! hides.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, Pixels, Point, StatefulInteractiveElement,
    Styled, WeakEntity,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::select_modify::PanelTask;
use vizdaw_app::strip_chart::ChartSlot;

use crate::arrangement::bar_button;
use crate::cascade_menu::{CascadeEntry, cascade};
use crate::menus::{self, ItemSpec, RunCommand, RunModifyTemplate};
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;

/// The button's text, and its label: the Strip Chart's bar has a mode
/// called Modify too.
const MODIFY: &str = "Modify";
pub const LABEL: &str = "Modify Menu";
const HELP: &str = "Select by rule, transpose, quantize or change the selected notes";
const WIDTH: f32 = 76.;

/// The editor a Modify menu belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModifyIn {
    Roll,
    List,
    Chart(ChartSlot),
    Drum,
}

/// An open Modify menu: its items as they were when it opened.
#[derive(Debug, Clone)]
pub(crate) struct ModifyMenu {
    items: Vec<ItemSpec>,
    /// The pointer, for a right-click's; under the button otherwise.
    at: Option<Point<Pixels>>,
    /// The open submenu.
    path: Vec<usize>,
}

/// The bar's button, with its menu while `open`.
pub(crate) fn button(
    which: ModifyIn,
    open: Option<&ModifyMenu>,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let id = match which {
        ModifyIn::Chart(ChartSlot::Controllers) => "controllers-modify",
        _ => "editor-modify",
    };
    let face = bar_button(
        id,
        &format!("{MODIFY} \u{25be}"),
        LABEL,
        WIDTH,
        false,
        None,
        scope,
    );
    let mut face =
        crate::sheet_host::with_help(face, HELP).on_click(cx.listener(move |this, _, _, cx| {
            let open = this.modify_menu(which).is_some();
            this.close_editor_menus();
            if !open {
                this.open_modify_menu(which, None, cx);
            }
            cx.notify();
        }));
    if let Some(menu) = open {
        let view = cx.entity().downgrade();
        let entries = menu
            .items
            .iter()
            .map(|i| entry(i, which, &view))
            .collect::<Vec<_>>();
        let (opening, closing) = (view.clone(), view);
        face = face.children(cascade(
            "editor-modify-menu",
            entries,
            &menu.path,
            menu.at,
            Rc::new(move |path, _, cx| {
                opening
                    .update(cx, |v, cx| {
                        if let Some(m) = v.modify_menu(which) {
                            m.path = path;
                        }
                        cx.notify();
                    })
                    .ok();
            }),
            Rc::new(move |_, cx| {
                closing
                    .update(cx, |v, cx| {
                        *v.modify_menu(which) = None;
                        cx.notify();
                    })
                    .ok();
            }),
            &mut scope.container(),
        ));
    }
    face.flex_none().into_any_element()
}

fn entry(item: &ItemSpec, which: ModifyIn, view: &WeakEntity<DocumentWindow>) -> CascadeEntry {
    match item {
        ItemSpec::Command {
            id,
            title,
            keys,
            enabled,
            checked,
        } => {
            let (id, view) = (*id, view.clone());
            CascadeEntry::Command {
                title: title.clone(),
                keys: keys.clone(),
                checked: *checked,
                enabled: *enabled,
                lit: false,
                command: id,
                pick: Rc::new(move |window, cx| {
                    view.update(cx, |v, cx| v.pick_modify(which, id, window, cx))
                        .ok();
                }),
            }
        }
        ItemSpec::Submenu {
            title,
            enabled,
            items,
        } => CascadeEntry::Submenu {
            title: title.clone(),
            enabled: *enabled,
            help: None,
            items: items.iter().map(|i| entry(i, which, view)).collect(),
        },
        ItemSpec::Template { name, enabled } => {
            let (name, view) = (name.clone(), view.clone());
            let action = RunModifyTemplate {
                name: name.clone().into(),
            };
            CascadeEntry::item(name, move |window, cx| {
                view.update(cx, |v, cx| v.run_modify_template(&action, window, cx))
                    .ok();
            })
            .enabled(*enabled)
        }
        ItemSpec::Heading(text) => CascadeEntry::Heading(text.clone()),
        ItemSpec::Separator => CascadeEntry::Separator,
    }
}

impl DocumentWindow {
    /// `which` editor's open Modify menu.
    pub(crate) fn modify_menu(&mut self, which: ModifyIn) -> &mut Option<ModifyMenu> {
        match which {
            ModifyIn::Roll => &mut self.piano_roll.modify,
            ModifyIn::List => &mut self.list_editor.modify,
            ModifyIn::Chart(slot) => &mut self.chart_mut(slot).modify,
            ModifyIn::Drum => &mut self.drum_grid.modify,
        }
    }

    fn close_editor_menus(&mut self) {
        self.piano_roll.close_menu();
        self.list_editor.close_menu();
        self.strip_chart.close_menu();
        self.controllers_chart.close_menu();
        self.drum_grid.close_menu();
    }

    /// Opens `which` editor's Modify menu under its button, or at `at`.
    pub(crate) fn open_modify_menu(
        &mut self,
        which: ModifyIn,
        at: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        self.close_editor_menus();
        let items = {
            let s = self.app().read(cx);
            menus::modify_items(s.store.document(self.doc()), s.keys.keymap())
        };
        *self.modify_menu(which) = Some(ModifyMenu {
            items,
            at,
            path: vec![],
        });
        cx.notify();
    }

    fn pick_modify(
        &mut self,
        which: ModifyIn,
        id: &'static str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        *self.modify_menu(which) = None;
        // A list's panel leaves out the kinds the list hides.
        let task = PanelTask::ALL.into_iter().find(|t| t.command_id() == id);
        if let (ModifyIn::List, Some(task)) = (which, task) {
            let slot = self.list_editor.slot;
            let doc = self.doc();
            self.with_model(cx, |d: &mut DocumentModel| {
                let filter = d.list_filter_in(slot).view_filter();
                d.open_modify(task, filter);
            });
            cx.defer(move |cx| crate::modify_panel::open_modify_panel(doc, cx));
            return;
        }
        self.run_command(&RunCommand::new(id), window, cx);
    }
}
