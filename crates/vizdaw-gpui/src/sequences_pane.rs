//! The left pane's Sequences view (Swift `SequenceSidebar`,
//! `S/SequenceSidebar.swift`): a scrolling list in two sections,
//! "Top-level" and "Used as reference", each row the sequence's name, its
//! comment, its keyboard slot and how many references use it. A click
//! shows the sequence; a double-click on the name turns it into a field
//! (Return and focus loss commit, Escape cancels). The field goes when the
//! model's rename ends from anywhere else.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use core_control::bindings::{self, Chord, KeyPlace, Keymap};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Bounds, ClickEvent, Context, Entity, Focusable,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::sequences::{NEW_SEQUENCE, Section, clash_message, key_slot_text, slot_at};
use vizdaw_ffi::SequenceTemplate;
use vizdaw_ffi::snapshot::SeqRow;

use crate::app_state::AppState;
use crate::cascade_menu::{CascadeEntry, cascade, cascade_above};
use crate::icons::{Face, icon};
use crate::media_pool::button;
use crate::registry::RegistryScope;
use crate::sheet_host::{Ask, ButtonRole, SheetButton, with_help};
use crate::shell::DocumentWindow;
use crate::text_input::{TextInput, TextInputEvent};
use crate::transport_bar::colors;
use vizdaw_app::app_icon::AppIcon;

/// The slot text's help (`S/SequenceSidebar.swift:105`).
pub const KEY_SLOT_HELP: &str = "Keyboard slot";
/// What to do about a slot whose key a command has.
pub const SLOT_CLASH_HINT: &str = "Choose another keyboard slot.";
/// The rename field's placeholder (`:81`).
pub const NAME_PLACEHOLDER: &str = "Name";

/// The "+" menu's submenu (`:60`).
pub const NEW_FROM_TEMPLATE: &str = "New from Template";
/// The template items (`:61-62`).
pub const EMPTY: &str = "Empty";
pub const DRUM_KIT: &str = "Drum Kit";

/// The chord a key press is, as `slot_at` takes it. A slot's ⌘ is Ctrl off
/// macOS (as `menus::keystroke` draws it), so there Ctrl is ⌘.
fn chord_of(k: &gpui::Keystroke, mac: bool) -> Option<Chord> {
    let m = &k.modifiers;
    let (command, control) = if mac {
        (m.platform, m.control)
    } else {
        (m.control, false)
    };
    let mods =
        u8::from(m.shift) | u8::from(control) << 1 | u8::from(m.alt) << 2 | u8::from(command) << 3;
    // A key by its name (`g`, `f5`), else a named key as GPUI spells it
    // (`enter`, `left`), the main key before the keypad's.
    Chord::of_slot(&k.key, 0)
        .map(|c| c.code)
        .or_else(|| {
            (0..=255u16).find(|&code| {
                bindings::key_name(code)
                    .filter(|n| !n.contains("Keypad"))
                    .and_then(crate::menus::gpui_key)
                    .is_some_and(|key| key == k.key)
            })
        })
        .and_then(|code| Chord::new(code, mods))
}

/// The sequence whose keyboard slot `k` presses (Swift `KeyBindings`
/// `:174-207`). `None` while a field has the keyboard and the stroke has
/// no ⌘ or ⌃, and when a command has the chord: a command wins.
pub(crate) fn slot_pressed(
    k: &gpui::Keystroke,
    d: &DocumentModel,
    keys: &Keymap,
    place: KeyPlace,
    reserve: bool,
) -> Option<u64> {
    let mac = cfg!(target_os = "macos");
    let m = &k.modifiers;
    let chorded = if mac {
        m.platform || m.control
    } else {
        m.control
    };
    if !d.transport_keys_enabled() && !chorded {
        return None;
    }
    let chord = chord_of(k, mac)?;
    let seq = slot_at(chord, &d.snapshot().sequences)?;
    keys.lookup(chord, place, reserve).is_none().then_some(seq)
}

/// A template item copying `name`'s tracks (`:65`).
pub fn same_tracks_as(name: &str) -> String {
    format!("Same Tracks as {name}")
}

/// The row menu's items (`:118-124`).
pub const RENAME: &str = "Rename";
pub const DUPLICATE: &str = "Duplicate";
pub const COMMENT: &str = "Comment\u{2026}";
pub const KEY_SLOT: &str = "Keyboard Slot\u{2026}";
pub const DELETE: &str = "Delete\u{2026}";

/// The Delete question (`:43`), its detail (`:50`) and buttons (`:47-48`).
pub const DELETE_QUESTION: &str = "Delete this sequence and every reference to it?";
pub const DELETE_DETAIL: &str =
    "Other sequences use it; their references are removed too. Undo brings both back.";
const DELETE_BUTTON: &str = "Delete";
const CANCEL_BUTTON: &str = "Cancel";

/// The use count's help (`:112`).
pub fn uses_help(n: u32) -> String {
    format!("Used by {n} reference(s)")
}

/// Why `r`'s keyboard slot does nothing: a command has its key, and a
/// command wins ([`slot_pressed`]). The sheet refuses such a slot, but a
/// song saved before the command had that key can hold one. `None` for no
/// slot and for one that works.
fn slot_problem(r: &SeqRow, keys: &Keymap) -> Option<String> {
    let slot = r.keyboard_slot.as_ref()?;
    let holder = keys.slot_clash(&slot.key, slot.modifiers & 15)?;
    Some(format!("{} {SLOT_CLASH_HINT}", clash_message(slot, holder)))
}

/// A row's value in the tree: its comment, slot (and what is wrong with
/// it) and uses, as they show.
pub fn row_value(r: &SeqRow, slot_problem: Option<&str>) -> String {
    let mut parts = vec![];
    if !r.comment.is_empty() {
        parts.push(r.comment.clone());
    }
    let slot = key_slot_text(r.keyboard_slot.as_ref());
    if !slot.is_empty() {
        parts.push(slot);
    }
    parts.extend(slot_problem.map(str::to_owned));
    if r.use_count > 0 {
        parts.push(uses_help(r.use_count));
    }
    parts.join(", ")
}

/// A row being dragged: its section and place in it.
#[derive(Clone)]
struct SeqDrag {
    section: Section,
    index: usize,
    name: String,
}

/// The picture that follows the pointer while a row is dragged.
struct DragRow(String);

impl gpui::Render for DragRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(3.))
            .text_sm()
            .bg(rgb(colors::accent()))
            .text_color(rgb(colors::on_accent()))
            .child(self.0.clone())
    }
}

/// Where a drop on row `index` lands: before the row on its upper half,
/// after it on its lower half (as SwiftUI's `onMove`).
fn drop_target(index: usize, lower_half: bool) -> usize {
    if lower_half { index + 1 } else { index }
}

/// The open rename field.
struct RenameEdit {
    seq: u64,
    field: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

/// An open menu: the "+" under its button, or a row's at the press.
struct OpenMenu {
    /// The row it is for (`None`: the "+" menu).
    seq: Option<u64>,
    at: Option<Point<Pixels>>,
    open: Vec<usize>,
}

/// The pane's state in a window.
#[derive(Default)]
pub(crate) struct PaneState {
    rename: Option<RenameEdit>,
    menu: Option<OpenMenu>,
}

impl PaneState {
    /// Whether a menu of it is open: what [`Self::close_menu`] closes.
    pub(crate) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Closes the open menu. Whether one was open.
    pub(crate) fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }
}

/// The "New from Template" submenu (`:58-70`): `sequences` are the
/// document's, in snapshot order.
fn template_entries(sequences: &[(u64, String)], me: &WeakEntity<DocumentWindow>) -> CascadeEntry {
    let make = |title: String, template: SequenceTemplate| {
        let me = me.clone();
        CascadeEntry::item(title, move |_, cx: &mut App| {
            me.update(cx, |this, cx| {
                this.with_model(cx, |d| d.new_sequence(template));
            })
            .ok();
        })
    };
    let mut items = vec![
        make(EMPTY.to_owned(), SequenceTemplate::Empty),
        make(DRUM_KIT.to_owned(), SequenceTemplate::DrumKit),
        CascadeEntry::Separator,
    ];
    for (id, name) in sequences {
        items.push(make(
            same_tracks_as(name),
            SequenceTemplate::SameLanesAs { seq: *id },
        ));
    }
    CascadeEntry::submenu(NEW_FROM_TEMPLATE, items)
}

/// The "+" menu (`:36-38`) or the row menu of `seq` (`:118-126`).
fn menu_entries(
    seq: Option<u64>,
    sequences: &[(u64, String)],
    me: &WeakEntity<DocumentWindow>,
) -> Vec<CascadeEntry> {
    let templates = template_entries(sequences, me);
    let Some(seq) = seq else {
        let make = me.clone();
        return vec![
            CascadeEntry::item(NEW_SEQUENCE, move |_, cx: &mut App| {
                make.update(cx, |this, cx| {
                    this.with_model(cx, |d| d.new_sequence(SequenceTemplate::Empty));
                })
                .ok();
            }),
            templates,
        ];
    };
    let on =
        |title: &'static str,
         run: fn(&mut DocumentWindow, u64, &mut Window, &mut Context<DocumentWindow>)| {
            let me = me.clone();
            CascadeEntry::item(title, move |window: &mut Window, cx: &mut App| {
                me.update(cx, |this, cx| run(this, seq, window, cx)).ok();
            })
        };
    vec![
        on(RENAME, |this, seq, window, cx| {
            this.begin_sequence_rename(seq, window, cx)
        }),
        on(DUPLICATE, |this, seq, _, cx| {
            this.with_model(cx, |d| d.duplicate_sequence(seq));
        }),
        on(COMMENT, crate::sheets::sequence_comment::show),
        on(KEY_SLOT, crate::sheets::key_slot::show),
        templates,
        CascadeEntry::Separator,
        on(DELETE, |this, seq, window, cx| {
            this.delete_sequence(seq, window, cx)
        }),
    ]
}

/// The menu as the cascade draws it: its backdrop closes it, a submenu
/// opens along its path.
fn draw_menu(
    menu: &OpenMenu,
    sequences: &[(u64, String)],
    me: &WeakEntity<DocumentWindow>,
    scope: &mut RegistryScope,
) -> Vec<AnyElement> {
    let (opening, closing) = (me.clone(), me.clone());
    let on_open: crate::cascade_menu::OnOpen = Rc::new(move |path, _, cx: &mut App| {
        opening
            .update(cx, |this, cx| {
                if let Some(m) = this.sequences.menu.as_mut() {
                    m.open = path;
                }
                cx.notify();
            })
            .ok();
    });
    let on_close: crate::cascade_menu::Pick = Rc::new(move |_, cx: &mut App| {
        closing
            .update(cx, |this, cx| {
                this.sequences.menu = None;
                cx.notify();
            })
            .ok();
    });
    let entries = menu_entries(menu.seq, sequences, me);
    match menu.at {
        Some(_) => cascade(
            "sequences-menu",
            entries,
            &menu.open,
            menu.at,
            on_open,
            on_close,
            scope,
        ),
        // The "+" at the foot opens upward.
        None => cascade_above(
            "sequences-menu",
            entries,
            &menu.open,
            None,
            on_open,
            on_close,
            scope,
        ),
    }
}

/// What the list draws, read from the model before drawing.
struct Shown {
    sections: [(Section, Vec<SeqRow>); 2],
    selected: Option<u64>,
    /// Every sequence, in snapshot order (the template items').
    all: Vec<(u64, String)>,
}

pub(crate) fn render(
    view: &mut DocumentWindow,
    scope: &mut RegistryScope,
    _window: &mut Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let shown = view
        .read_model(cx, |d| Shown {
            sections: [
                (Section::TopLevel, d.top_level()),
                (Section::Referenced, d.referenced()),
            ],
            selected: d.selected_seq(),
            all: d
                .snapshot()
                .sequences
                .iter()
                .map(|q| (q.id, q.name.clone()))
                .collect(),
        })
        .unwrap_or(Shown {
            sections: [(Section::TopLevel, vec![]), (Section::Referenced, vec![])],
            selected: None,
            all: vec![],
        });
    let me = cx.entity().downgrade();
    // Worked out here: a key bound in Settings changes the answer.
    let problems: HashMap<u64, String> = {
        let keys = AppState::global(cx).read(cx).keys.keymap();
        shown
            .sections
            .iter()
            .flat_map(|(_, rows)| rows)
            .filter_map(|r| Some((r.id, slot_problem(r, keys)?)))
            .collect()
    };
    let renaming = view.sequences.rename.as_ref();
    let mut list = div()
        .id("sequences")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .py(px(4.));
    for (section, rows) in &shown.sections {
        list = list.child(
            div()
                .relative()
                .px(px(8.))
                .py(px(3.))
                .text_xs()
                .text_color(rgb(colors::dim()))
                .child(section.title())
                .child(scope.control("header", section.title(), true)),
        );
        for (index, r) in rows.iter().enumerate() {
            let id = r.id;
            let section = *section;
            let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
            let painted = bounds.clone();
            let drag = SeqDrag {
                section,
                index,
                name: r.name.clone(),
            };
            let selected = shown.selected == Some(id);
            let problem = problems.get(&id).map(String::as_str);
            let field = renaming.filter(|e| e.seq == id).map(|e| &e.field);
            let mut name_col = div().flex().flex_col().flex_1().min_w_0();
            name_col = match field {
                Some(field) => {
                    let text = field.read(cx).text().to_owned();
                    name_col
                        .text_color(rgb(colors::field_text()))
                        .child(field.clone())
                        .child(scope.control_with(
                            "textfield",
                            NAME_PLACEHOLDER,
                            true,
                            Some(&text),
                            true,
                        ))
                }
                None => name_col.child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(r.name.clone()),
                ),
            };
            if !r.comment.is_empty() {
                name_col = name_col.child(
                    div()
                        .text_xs()
                        .text_color(rgb(colors::dim()))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(r.comment.clone()),
                );
            }
            let mut line = div()
                .id(("sequence", id))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(3.))
                .text_sm()
                .text_color(rgb(colors::text()))
                .cursor_pointer()
                .when(selected, |d| {
                    d.bg(rgb(colors::accent()))
                        .text_color(rgb(colors::on_accent()))
                })
                .child(name_col)
                .child(
                    gpui::canvas(move |b, _, _| painted.set(b), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_drag(drag, |d, _, _, cx| cx.new(|_| DragRow(d.name.clone())))
                .on_drop(cx.listener(move |this, d: &SeqDrag, window, cx| {
                    // Each section reorders alone (`:17,21`).
                    if d.section != section {
                        return;
                    }
                    let b = bounds.get();
                    let lower = window.mouse_position().y > b.origin.y + b.size.height / 2.;
                    let to = drop_target(index, lower);
                    let from = d.index;
                    this.with_model(cx, |m| {
                        let rows = match section {
                            Section::TopLevel => m.top_level(),
                            Section::Referenced => m.referenced(),
                        };
                        m.move_sequences(&rows, &[from], to);
                    });
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        this.end_sequence_rename(true, window, cx);
                        this.sequences.menu = Some(OpenMenu {
                            seq: Some(id),
                            at: Some(e.position),
                            open: vec![],
                        });
                        cx.notify();
                    }),
                );
            if r.keyboard_slot.is_some() {
                let slot = key_slot_text(r.keyboard_slot.as_ref());
                let help = problem.unwrap_or(KEY_SLOT_HELP).to_owned();
                let mut text = div()
                    .id(("sequence-slot", id))
                    .relative()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(3.))
                    .text_xs();
                if problem.is_some() {
                    // On the selection's colour the warning tint is hard
                    // to read: the mark alone says it there.
                    text = text
                        .when(!selected, |d| d.text_color(rgb(colors::warning())))
                        .child(icon(scope, AppIcon::Warning, 12.));
                }
                line = line.child(with_help(
                    text.child(slot.clone()).child(scope.control_with(
                        "text",
                        &slot,
                        true,
                        Some(&help),
                        false,
                    )),
                    help,
                ));
            }
            if r.use_count > 0 {
                let n = r.use_count;
                let help = uses_help(n);
                line = line.child(with_help(
                    div()
                        .id(("sequence-uses", id))
                        .relative()
                        .flex_none()
                        .px(px(6.))
                        .rounded(px(8.))
                        .bg(rgb(colors::button()))
                        .text_color(rgb(colors::text()))
                        .text_xs()
                        .child(n.to_string())
                        .child(scope.control_with(
                            "text",
                            &n.to_string(),
                            true,
                            Some(&help),
                            false,
                        )),
                    help,
                ));
            }
            line = line
                .child(scope.control_selected(
                    "row",
                    &r.name,
                    true,
                    Some(&row_value(r, problem)),
                    selected,
                ))
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    // A click inside the open field is the field's.
                    if this.sequences.rename.as_ref().is_some_and(|x| x.seq == id) {
                        return;
                    }
                    this.end_sequence_rename(true, window, cx);
                    if e.click_count() >= 2 {
                        this.begin_sequence_rename(id, window, cx);
                    } else {
                        // Showing the sequence already shown keeps the
                        // Back trail (`choose` starts it over).
                        this.with_model(cx, |d| {
                            if d.selected_seq() != Some(id) {
                                d.choose(Some(id));
                            }
                        });
                    }
                }));
            list = list.child(line);
        }
    }
    // The foot: the "+" with its menu under it (`:30-42`).
    let face = button(
        ("sequences-new", 0),
        Face::Icon(AppIcon::SequenceNew),
        NEW_SEQUENCE,
        true,
        Some(NEW_SEQUENCE),
        false,
        scope,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        let open = this
            .sequences
            .menu
            .as_ref()
            .is_some_and(|m| m.seq.is_none());
        this.sequences.menu = (!open).then_some(OpenMenu {
            seq: None,
            at: None,
            open: vec![],
        });
        cx.notify();
    }));
    let plus = view
        .sequences
        .menu
        .as_ref()
        .filter(|m| m.seq.is_none())
        .map(|m| draw_menu(m, &shown.all, &me, &mut scope.container()));
    let foot = div()
        .flex()
        .flex_row()
        .flex_none()
        .p(px(8.))
        .child(face.children(plus.into_iter().flatten()));
    let row_menu = view
        .sequences
        .menu
        .as_ref()
        .filter(|m| m.seq.is_some())
        .map(|m| draw_menu(m, &shown.all, &me, &mut scope.container()));
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(list)
        .child(foot)
        .children(row_menu.into_iter().flatten())
        .into_any_element()
}

impl DocumentWindow {
    /// Delete… on `seq`: an unused one goes at once; a used one asks
    /// first, in this window (`:43-50`).
    pub fn delete_sequence(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.with_model(cx, |d| d.request_delete(seq));
        if self
            .read_model(cx, |d| d.pending_delete())
            .flatten()
            .is_none()
        {
            return;
        }
        let answer = crate::alerts::ask(
            window.window_handle(),
            Ask {
                level: gpui::PromptLevel::Warning,
                message: DELETE_QUESTION.to_owned(),
                detail: Some(DELETE_DETAIL.to_owned()),
                buttons: vec![
                    SheetButton::new(DELETE_BUTTON, ButtonRole::Destructive),
                    SheetButton::new(CANCEL_BUTTON, ButtonRole::Cancel),
                ],
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                // Only the question for the sequence still pending acts: a
                // later Delete... replaced it, and has its own question.
                this.with_model(cx, |d| {
                    if d.pending_delete() != Some(seq) {
                        return;
                    }
                    match answer {
                        Ok(0) => d.confirm_delete(),
                        _ => d.cancel_delete(),
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    /// Starts the rename of `seq` in its row: a rename already open is
    /// committed first, then the field holds the name, focused with its
    /// text selected. The bare transport keys wait while it is typed.
    pub(crate) fn begin_sequence_rename(
        &mut self,
        seq: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_sequence_rename(true, window, cx);
        let name = self
            .read_model(cx, |d| {
                d.snapshot()
                    .sequences
                    .iter()
                    .find(|q| q.id == seq)
                    .map(|q| q.name.clone())
            })
            .flatten();
        let Some(name) = name else {
            return;
        };
        self.with_model(cx, |d| d.begin_rename(seq));
        let field = cx.new(|cx| TextInput::new(NAME_PLACEHOLDER, cx).with_text(&name));
        let focus = field.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(&field, window, |this, _, e, window, cx| match e {
                TextInputEvent::Confirm => this.end_sequence_rename(true, window, cx),
                TextInputEvent::Cancel => this.end_sequence_rename(false, window, cx),
                TextInputEvent::Tab | TextInputEvent::BackTab => {}
            }),
            // The draft follows every change, a blank one too.
            cx.observe(&field, |this, field, cx| {
                let text = field.read(cx).text().to_owned();
                this.with_model(cx, |d| d.set_rename_draft(&text));
            }),
            cx.on_blur(&focus, window, |this, window, cx| {
                this.end_sequence_rename(true, window, cx)
            }),
        ];
        window.focus(&focus, cx);
        self.sequences.rename = Some(RenameEdit {
            seq,
            field,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// Ends the open rename: commits it (a blank or unchanged name sends
    /// nothing) or cancels it. The field goes; the keyboard returns to the
    /// window unless focus moved elsewhere.
    pub(crate) fn end_sequence_rename(
        &mut self,
        commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.sequences.rename.take() else {
            return;
        };
        let focus = edit.field.focus_handle(cx);
        let text = edit.field.read(cx).text().to_owned();
        self.with_model(cx, |d| {
            if commit {
                d.set_rename_draft(&text);
                d.commit_rename();
            } else {
                d.cancel_rename();
            }
        });
        if window.focused(cx).is_none_or(|f| f == focus) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The model changed: a field whose rename the model no longer holds
    /// (committed elsewhere, or dropped by an edit) goes.
    pub(crate) fn follow_sequence_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.sequences.rename else {
            return;
        };
        let seq = edit.seq;
        let open = self
            .read_model(cx, |d| d.renaming_seq() == Some(seq))
            .unwrap_or(false);
        if !open {
            let edit = self.sequences.rename.take();
            if let Some(edit) = edit {
                let focus = edit.field.focus_handle(cx);
                if window.focused(cx).is_none_or(|f| f == focus) {
                    window.focus(&self.focus, cx);
                }
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vizdaw_ffi::snapshot::KeySlotRow;

    /// A song from before the Step Editor had keys can hold its key as a
    /// slot: there the Step Editor's command wins, elsewhere the slot.
    #[test]
    fn a_slot_gives_way_to_the_step_editors_key_in_it() {
        let mut keys = Keymap::default();
        let q = Chord::of_slot("q", 0).unwrap();
        keys.bind("pattern.toggle_step", &[q], false).unwrap();
        let fake = std::sync::Arc::new(vizdaw_app::testing::demo_fake());
        let mut d = DocumentModel::new(fake).unwrap();
        let mut s = d.snapshot().clone();
        s.version += 1;
        let seq = s.sequences[0].id;
        s.sequences[0].keyboard_slot = Some(KeySlotRow {
            key: "q".into(),
            modifiers: 0,
        });
        d.apply(s);
        let press = gpui::Keystroke::parse("q").unwrap();
        let pressed = |step_editor| {
            let place = KeyPlace {
                step_editor,
                ..KeyPlace::default()
            };
            slot_pressed(&press, &d, &keys, place, false)
        };
        assert_eq!(pressed(false), Some(seq));
        assert_eq!(pressed(true), None);
    }
}
