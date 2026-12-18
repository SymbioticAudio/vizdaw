# Mixer channel menu slice (2026-12-16)

Design: `.superpowers/sdd/2026-12-16-mixer-channel-menu/approved-design.md`
(owner-approved). One task per design point. Execution order is 5, 1, 2,
3, 4, 6: the commands come first, as the menu, the bar button and the keys
all run them.

## One implementation

The five selection operations (Group, Ungroup, New VCA from Selection,
Assign to VCA, Remove from VCA) live once, in vizdaw-app:
`vizdaw_app::mixer::selection` holds `MixerOp` (moved from
`vizdaw_gpui::menus`, re-exported there) and `run_op(op, doc)` (the body
of today's `menus::run_mixer_item`). Everything calls it:

- the channel name menu (a `MixerMenuItem { op }` action),
- the bar's Add VCA button (`RunCommand("mixer.new_vca")`),
- a key or any menu-path run of `mixer.new_group`, `mixer.delete_group`
  and `mixer.new_vca` (`commands::perform_from_menu`),
- the VCA picker's picks (`MixerMenuItem`).

The registered commands are the existing `mixer.new_group` (Group),
`mixer.delete_group` (Ungroup), `mixer.new_vca` (New VCA from Selection),
`mixer.assign_vca` (Assign to VCA) and `mixer.unassign_vca` (Remove from
VCA). Co-Producer already covers all five (tools `mixer_new_group`,
`mixer_new_vca`; `change` for the other three), so no new IDs.

## Task 5 — the commands (design point 5)

- `CommandSpec` gains `help: &'static str` (empty by default;
  `commands.list` gives `help` only when it is set). The five get help.
- `perform_from_menu` runs Group, Ungroup, New VCA through `run_op`; a
  key's Assign/Remove from VCA answers `dialog_required` "Assign to VCA" /
  "Remove from VCA" (nothing selected: the status "Select strips in the
  mixer first.").
- The document window opens the VCA picker on that dialog: a small menu
  under the first selected strip's name in the window's shown mixer
  (Window, else View, else Pane); with no mixer shown, the status line
  says so.

Tests:
- core-control `tests/commands.rs`:
  `the_mixer_selection_commands_have_help` — each of the five has
  non-empty help, is in the Mixer group, has no default key, and
  `command_json` carries `help`; a command without help has no `help` key.
- vizdaw-app `tests/mixer_groups.rs`:
  `a_key_ungroups_the_selections_group` — selection [5,6] in group 7:
  `perform_from_menu("mixer.delete_group")` sends `mixer.delete_group`
  with group 7; with no common group it sends nothing.
  `keys_assign_and_remove_ask_for_the_vca_picker` — both answer
  `DialogRequired` with dialog "Assign to VCA" / "Remove from VCA", send
  nothing; with no selection the status is `NO_STRIPS_SELECTED`.
  `a_refused_key_group_is_the_menus_alert` — a refused `run_mixer` on a
  key's Group shows the alert "Group Failed" (the menu's).
  Existing `keys_fill_the_selection` and
  `keys_fill_only_strips_the_mixer_still_has` stay green.
- vizdaw-gpui `tests/mixer_groups.rs` (GUI):
  `a_key_bound_to_assign_to_vca_opens_the_picker_at_the_channel` — bind
  a key to `mixer.assign_vca`, select Audio 1, press it: menu items
  "VCA 1", "New VCA" appear; picking VCA 1 sends `mixer.assign_vca`
  with strips "5".
  `a_key_bound_to_group_groups_the_selection` — key → `mixer.new_group`
  with the selection.

## Task 1 — the channel name menu (design point 1)

Below Rename… / Colour ▸: ── Group, Ungroup ── New VCA from Selection,
Assign to VCA ▸ (VCAs, ──, New VCA), Remove from VCA ▸ (not on master).
A right-click on a strip outside the selection selects it first; the
items then act on the selection through `MixerMenuItem` → `run_op`.

Tests (vizdaw-gpui `tests/mixer.rs`):
- `the_strip_menu_has_the_swift_items` updated to the new order.
- `a_right_click_outside_the_selection_selects_the_strip` — selection
  {5}; right-click Audio 2 → selection {6}; right-click inside a {5,6}
  selection keeps {5,6}.
- `the_strip_menu_groups_and_assigns_its_strips` updated: Ungroup sends
  `mixer.delete_group`; New VCA from Selection sends `mixer.new_vca` with
  the selection; Assign/Remove as before.

## Task 2 — Add VCA on the mixer bar (design point 2)

"Add VCA" (`ADD_VCA`) between Add Bus and Add Track; runs
`RunCommand("mixer.new_vca")`.

Tests (`tests/mixer.rs`): `add_vca_sits_after_add_bus_and_makes_a_vca` —
button order Add Bus, Add VCA, Add Track; a click with Audio 1 selected
sends `mixer.new_vca` with strips "5"; with none, no strips.

## Task 3 — no Mixer menu (design point 3)

`menu("Mixer", …)`, `mixer_items` and `ItemSpec::Mixer` go.

Tests (`tests/menus.rs`): `there_is_no_mixer_menu` — no menu titled
"Mixer" in `menu_model` with or without a document;
`the_mixer_menu_follows_the_selection_groups_and_vcas` removed (its rules
move to the channel menu's tests and the app's `run_op`).

## Task 4 — the floating Mixer window has no transport bar (design point 4)

`render_mixer` draws no transport bar; the bar's fields, popover and
menus are not followed there. Its key context is unchanged, so the
transport keys still work.

Tests (`tests/mixer.rs`):
`the_mixer_window_has_no_transport_bar` — no "Play"/"Stop"/"Record"
buttons in the Mixer window's elements; space in the Mixer window
starts the transport (the fake's `play` call). Tests that drove the bar
in the Mixer window move to the document window or go.

## Task 6 — every menu item and button runs a command (design point 6)

- Registry elements may carry the command they run
  (`RegistryScope::command_control`, `Registry::command_of`).
  `MenuEntry::command(title, id, pick)` records it for popup items.
- Test `tests/command_rule.rs`:
  `every_menu_item_runs_a_registered_command` — every item of
  `menu_model` (with a document) is a registry command or in
  `MENU_EXCEPTIONS`.
  `every_button_and_menu_item_drawn_runs_a_registered_command` — the
  Arrange view, the Mix view with the channel menu open, and the Mixer
  window: each `button` and `menuitem` either names a registry command or
  its label is in `CONTROL_EXCEPTIONS`.
- The audit (`audit.md`): each menu-only or mouse-only action, where it
  lives, and what command it would become. Nothing converted.

## Checks

`cargo fmt --check`, clippy, and per crate: core-control, vizdaw-gpui,
vizdaw-app, vizdaw-mcp, core-ffi.
