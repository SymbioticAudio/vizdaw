# Help + manual — design (2026-12-16)

Approved by the owner on 2026-12-16 (`.superpowers/help-design-approved.md`,
verbatim decisions). This doc records the intent, the approach taken and
the rulings made while planning against the code. Plan:
`docs/superpowers/plans/2026-12-16-help-manual.md`.

## Intent

Help is a live view of the user manual. The manual is plain pages in
`docs/manual/` (drafted on this branch), kept with the code, built into
every app, readable offline on macOS, Windows and Linux. A Help menu opens
the manual, searches it as you type, and lists every keyboard shortcut as
the user has set them. From any result the user can go to the command in
the app (Show ›).

## Goals

- Help menu: Search… (⇧⌘/, Ctrl+Shift+/ elsewhere), VizDAW Manual, ──,
  Keyboard Shortcuts. All three are registered, bindable commands.
- Search: results as you type; each shows the section title, a truncated
  excerpt with the match, the command's CURRENT key (Settings › Keys,
  user keys file included) and Show ›. Return opens the section.
- Manual window: every page, in the index's order; `[[cmd:id]]` references
  are live links (title + current key, click = Show ›).
- Keyboard Shortcuts window: every command grouped by `CommandSpec.menu`,
  current key or "—", its own search, Edit in Settings › (Settings › Keys
  with that command selected), Print / Save as PDF, a manual link per line.
- Tests keep the manual honest: every registry command is in some page's
  `commands:`; every `commands:` and `[[cmd:id]]` id is registered; every
  `planned_commands:` id is not (so it moves once registered); relative
  page links and anchors resolve; the banned-names test reads every page.
- Co-Producer coverage: the manual can be searched as data, and the Help
  commands that only show things are open to Co-Producer.

## Non-goals

- The 13 UI findings in `.superpowers/manual-report.md` (offered to the
  owner separately).
- A native print dialog, user-editable manual pages, images in pages,
  translations, an online manual.
- Changing how keys are spelled off macOS app-wide (owner question Q1).

## Approaches considered

1. **Embed the Markdown and render a small subset in GPUI** (taken). The
   pages use only headings, paragraphs, `-` and `1.` lists, `**bold**`,
   `*italic*`, `` `code` ``, `[text](page.md)` links and `[[cmd:id]]` (no
   tables except COVERAGE.md, no code blocks, no images). A hand parser for
   that subset and for the front matter is small and needs no new crate.
2. Generate HTML and show it in a web view: GPUI has no web view; would
   need a platform view per OS. Rejected.
3. Open the pages in the system browser: no live command links, no current
   keys, no Show ›. Rejected (used only for printing, ruling 8).

## Rulings (made while planning)

1. **Where the manual lives.** `core_control::manual`: the pages embedded
   with `include_str!` from a hand-kept list, the front matter parser, the
   sections and the search. core-control already holds the registry, so
   the coverage tests sit beside it, and the app, the GPUI crate and the
   MCP server can all use it. A test fails when the list and
   `docs/manual/*.md` differ, so a new page cannot be forgotten.
   `include_str!` works offline on all three platforms; no build script.
2. **COVERAGE.md** is a maintainer's table, not shipped in the app; the
   tests are the authority. It gets rows for the new commands.
3. **Search and the manual are one window**, "VizDAW Manual": a search
   field over the page list. Help ▸ Search… opens it with the field focused
   (and `query` typed, when given); results replace the page list while
   the field has text. Return opens the selected result's section; ↑/↓
   move the selection.
4. **Keys are shown the way the menus show them**, through
   `menus::key_text(id, keymap, mac)` over the app's live `Keymap` (so the
   user's keys file and Settings › Keys edits show at once). Off macOS the
   app today spells keys with ⌘ glyphs everywhere; Help follows, so menus,
   Settings and Help agree. Spelling them "Ctrl+Shift+/" is owner question
   Q1, app-wide, not this slice.
5. **New commands.**

   | id | menu | title | key | params | class |
   |---|---|---|---|---|---|
   | `help.search` | Help | Search… | ⇧⌘/ | `query?` | read |
   | `help.manual` | Help | VizDAW Manual | — | `page?` | read |
   | `help.shortcuts` | Help | Keyboard Shortcuts | — | — | read |
   | `help.show` | Help (key-only) | Show Command | — | `command` | read |
   | `help.print_shortcuts` | Help (key-only) | Print Keyboard Shortcuts… | — | — | refused |
   | `keys.edit` | Key Bindings (key-only) | Edit Key in Settings… | — | `command` | refused |

   All `document: false`, with `help` text. Class: the registry precedent
   for `window.*` is refused (the default), but the owner expected Help to
   be open to Co-Producer, and `ui.tempo_lane` / `ui.automation_lane` set
   the precedent "only changes what the window shows → read". The four
   Help commands change nothing in a song, so they are read; that makes
   them Co-Producer tools automatically (`vizdaw-mcp` `command_tools`).
   Printing opens another app and `keys.edit` opens Settings, so both stay
   refused.
6. **⇧⌘/ is free**: no registry default, no `bindings::RESERVED` entry, no
   fixed key uses it. `help.search` has `yields: true` (its default came
   after users had keys files: a user's own ⇧⌘/ wins).
7. **Show ›** (`help.show {command}`) goes, in this order:
   1. the command has a menu item in the current `MenuModel` → open that
      menu with the item highlighted. Off macOS: the front document
      window's in-window menu bar opens it (MenuBar gains a highlighted
      row). On macOS GPUI has no call to open a menu-bar menu, and AppKit
      has no public one either, so VizDAW draws a copy of that menu
      (the cascade menu) under the Show › button, titled with its path
      ("Region ▸ Split at Playhead"), the item highlighted; choosing it
      runs it as the menu would. Off macOS with no document window, the
      same copy is used.
   2. else a control in the front document window recorded
      `Does::Command(id)` this frame → flash it: an outline over its
      bounds for 1.5 s, recorded in `ui.tree` as a `highlight` node
      labelled with the command's title.
   3. else the result's status line says "‹Title› has no menu item or
      button. Its key is ‹key›." or "…Give it a key in Settings › Keys."
8. **Print / Save as PDF.** GPUI has no print API on any platform.
   `help.print_shortcuts` writes a self-contained HTML cheat sheet (current
   keys, grouped, print stylesheet, calls `print()` on load) to a new file
   in the system temp folder and opens it with the system browser
   (`cx.open_url(file://…)`); the browser's print dialog prints or saves as
   PDF on macOS, Windows and Linux. Never writes over an existing file. The
   button reads "Print or Save as PDF…". A native dialog goes to the
   backlog.
9. **Co-Producer coverage.** A protocol verb `manual.search {query,
   limit?}` (both sockets; the Co-Producer gate admits it as a read),
   answered by the app with current keys, and an MCP tool `search_manual`
   so Co-Producer can answer "how do I…" from the shipped manual. Plus the
   four read Help commands as tools (ruling 5).
10. **Edit in Settings ›** acts on the Shortcuts window's selected line
    (`keys.edit {command}`): Settings opens on Keys, scrolled to that row,
    the row selected. With no line selected it opens Settings › Keys.
11. **macOS Help menu search field.** If AppKit adds its own search field
    to the menu titled "Help", it stays; VizDAW's Search… is unchanged.
12. **Manual refresh for #71.** The draft predates the merged mixer
    channel menu: `mixer-channel-menu.md` loses `status: upcoming`, the
    "Mixer ▸" paths in `groups-and-vcas.md` become the strip name menu and
    the Add VCA button, and the Mixer window has no transport bar.
13. **Anchors**: a section's anchor is its heading lower-cased, letters,
    digits and spaces kept, spaces as `-` (`Faders, knobs and level boxes`
    → `faders-knobs-and-level-boxes`). `help.manual {page: "mixer#sends"}`.
14. **Upcoming pages** are listed and searchable, tagged "Upcoming"; their
    planned ids have no Show ›.
15. **Help menu** is last, after Window, on every platform; its three items
    are enabled with or without a document, bound with no key context
    (like the Plugin Manager's ⌥⌘P), so they work in every VizDAW window.
16. **e2e tests** (`vizctl/tests/e2e_gpui.rs`) are written by implementers
    but run only by the controller: subagents never launch the GUI.

## Left to the builder

- Layout and spacing of both windows (follow the Plugin Manager window and
  the theme tokens; the owner sees them finished, not partial).
- Excerpt length within 120–160 chars; result ranking ties.
- Which existing on-screen control proves the flash path in tests.
- Whether the shifted `/` reaches GPUI as `cmd-shift-/` or `cmd-?` on each
  platform (Task 8 pins it with a test; the manual check list gets a line).
