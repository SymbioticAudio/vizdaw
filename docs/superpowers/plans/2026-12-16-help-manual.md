# Help + Manual Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship the user manual inside VizDAW: a Help menu (Search…, VizDAW Manual, Keyboard Shortcuts), a manual window with live search and Show ›, a Keyboard Shortcuts window from the current bindings, all as registered bindable commands, with tests that keep the manual and the registry in step.

**Architecture:** `core_control::manual` embeds `docs/manual/*.md` with `include_str!`, parses front matter and a small Markdown subset into blocks and sections, and searches them. `vizdaw-app` holds the window models (`manual_view`, `shortcuts`); `vizdaw-gpui` draws the two windows, the Help menu, Show › and the Settings › Keys selection; the control channel answers the new `help.*`/`keys.edit` commands and a `manual.search` verb that the MCP server exposes to Co-Producer as `search_manual`.

**Tech Stack:** Rust (edition per workspace), GPUI (zed rev f4fe0be), serde_json; no new crates.

**Spec:** `docs/superpowers/specs/2026-12-16-help-manual-design.md` (rulings 1–16; the owner's approved design is `.superpowers/help-design-approved.md`).

## Global Constraints

- No vendor, DAW or brand names in repo text or UI (licence notices exempt); the list is `crates/core-control/tests/names.rs` `NAMES`; plug-ins are "plug-in" in new copy (existing UI names like "Plugin Manager" stay as they are).
- Before every commit: `~/.cargo/bin/cargo fmt --check` and `~/.cargo/bin/cargo clippy --workspace --all-targets -- -D warnings` (CI stops at fmt first).
- Never override `split-debuginfo` (workspace `Cargo.toml` sets `packed`).
- Subagents never launch the GUI app, and never run the app against the real home. In-process GPUI tests (`TestAppContext`) are fine; `vizctl/tests/e2e_gpui.rs` tests are `#[ignore]`d and run only by the controller.
- Never `git stash`. Never edit `docs/testing/bugs.md`. Never commit `icons/svg/glyph-*`, `glyphs.json`, `coverage.md` (icon coverage), `roles.json`. (`docs/manual/COVERAGE.md` is already tracked and is edited here.)
- Every edit that changes a project is one undo step. Help changes no project; `help.*` and `keys.edit` must leave every open song's undo stack unchanged.
- Keys are shown from the live `Keymap` (`AppState.keys.keymap()`, which includes the user's keys file and Settings › Keys edits) through `vizdaw_gpui::menus::key_text(id, keymap, cfg!(target_os = "macos"))` — never from `CommandSpec.shortcut`.
- Embedded manual must work offline on macOS, Windows and Linux: `include_str!` only, no runtime file reads, no network.
- New command IDs, titles, keys and classes exactly as spec ruling 5: `help.search` (Help, "Search…", `⇧⌘/`, `query?`, read, `yields: true`), `help.manual` (Help, "VizDAW Manual", `page?`, read), `help.shortcuts` (Help, "Keyboard Shortcuts", read), `help.show` (Help, key-only, "Show Command", `command`, read), `help.print_shortcuts` (Help, key-only, "Print Keyboard Shortcuts…", refused), `keys.edit` (Key Bindings, key-only, "Edit Key in Settings…", `command`, refused). All `document: false`, all with non-empty `help`.
- No-key marker in the Shortcuts window and cheat sheet: `—` (U+2014).
- Commit messages: conventional (`feat(help): …`, `test(manual): …`, `docs(manual): …`), ending with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7`.
- Do not push.

## Review Focus

1. **A user who rebinds a key** (keys file or Settings › Keys) then opens Help: search results, `[[cmd:]]` links and the Shortcuts window must show the new key, and a command the user unbound shows `—`, not its default. Tests: Task 7 `search_results_show_the_users_key`, Task 10 `an_unbound_command_shows_a_dash`.
2. **Odd search input** — empty, whitespace only, a 1 000-char paste, regex/Markdown characters (`*`, `[`, `(`), non-ASCII (`é`, `→`), a match inside `**bold**` or a `[[cmd:]]` reference: never a panic, excerpts never cut a UTF-8 char, never show raw `**` or `[[cmd:`. Tests: Task 3 `odd_queries_never_panic_and_excerpts_are_clean`.
3. **Show › for a command that cannot run now** (document command with no song open, a disabled menu item, a key-only command with no key, a planned id): it must point, not run, and say something useful. Tests: Task 9 `show_without_a_document_uses_the_menu_copy`, `show_of_a_key_only_command_says_where_its_key_is`.
4. **Windows opened twice / closed mid-action** — Help ▸ Search… while the Manual window is open reuses it (one per app) and focuses the field; closing the Manual window while a flash or menu copy is pending leaves no stale handle. Tests: Task 7 `opening_twice_keeps_one_window`, Task 9 `flash_after_the_window_closed_is_a_no_op`.
5. **⇧⌘/ actually reaches VizDAW** on each platform (shifted punctuation may arrive as `cmd-?`), and a user whose keys file already gives ⇧⌘/ to another command keeps it. Tests: Task 8 `help_search_key_binds_as_delivered`, Task 4 `a_users_shift_cmd_slash_wins_over_help_search`.

---

### Task 1: The embedded manual model

**Files:**
- Create: `crates/core-control/src/manual.rs`
- Modify: `crates/core-control/src/lib.rs` (add `pub mod manual;`)
- Test: `crates/core-control/tests/manual.rs`

**Interfaces:**
- Produces (all in `core_control::manual`):
  - `pub const SOURCES: &[(&str, &str)]` — `(file name, include_str!("../../../docs/manual/<file>"))` for every `docs/manual/*.md` except `COVERAGE.md`, alphabetical.
  - `pub enum Status { Current, Upcoming }`
  - `pub struct FrontMatter { pub title: String, pub topic: String, pub status: Status, pub commands: Vec<String>, pub planned_commands: Vec<String> }`
  - `pub fn front_matter(text: &str) -> Result<(FrontMatter, &str), String>` — returns the body after the closing `---`. Accepts `key: value` and `key: [a, b]`; unknown keys are an error naming the key.
  - `pub enum Inline { Text(String), Bold(String), Italic(String), Code(String), Link { text: String, target: String }, Cmd(String) }`
  - `pub enum Block { Heading { level: u8, text: String, anchor: String }, Para(Vec<Inline>), Bullet(Vec<Inline>), Numbered { n: u32, inlines: Vec<Inline> } }`
  - `pub fn blocks(body: &str) -> Vec<Block>` — consecutive non-blank lines of one paragraph join with a space; `- ` bullet, `N. ` numbered.
  - `pub fn inlines(line: &str) -> Vec<Inline>`; `pub fn plain(inlines: &[Inline], title_of: impl Fn(&str) -> Option<String>) -> String` (Cmd → command title, else its id).
  - `pub fn anchor(heading: &str) -> String` (spec ruling 13).
  - `pub struct Section { pub heading: String, pub anchor: String, pub blocks: Vec<Block>, pub text: String, pub commands: Vec<String> }` — the intro before the first `##` is a section whose heading is the page title and anchor `""`; `text` is plain text (Cmd as registry title); `commands` are its `[[cmd:]]` ids in order.
  - `pub struct Page { pub slug: &'static str, pub meta: FrontMatter, pub sections: Vec<Section> }`
  - `pub fn pages() -> &'static [Page]` (built once, `OnceLock`, panics on a malformed page — Task 2's tests make that impossible to ship); `pub fn page(slug: &str) -> Option<&'static Page>`; `pub fn reading_order() -> Vec<&'static Page>` (`index` first, then the order of `index.md`'s links); `pub fn section_for_command(id: &str) -> Option<(&'static Page, &'static Section)>` (first page in reading order whose `commands` holds `id`, the first section there with `[[cmd:id]]`, else its intro).

- [ ] **Step 1: Write the failing tests** in `crates/core-control/tests/manual.rs`:
  - `sources_match_the_manual_folder` — the sorted `*.md` names in `docs/manual/` minus `COVERAGE.md` equal `SOURCES` names.
  - `front_matter_reads_lists_and_status` — on `docs/manual/midi-regions.md`'s text: `title == "MIDI Regions and the Split Tool"`, `status == Status::Upcoming`, `planned_commands == ["region.join","region.mute","region.loop","region.create"]`; on `themes.md`: `commands == ["ui.theme"]`, `status == Status::Current`.
  - `front_matter_refuses_unknown_keys_and_missing_fence` — `"---\ntitle: X\nfoo: y\n---\n"` → `Err` containing `"foo"`; text without a leading `---` → `Err`.
  - `inlines_split_markup` — `inlines("**Add Bus** adds a [bus](mixer.md) with [[cmd:mixer.new_bus]] and `x`")` equals `[Bold("Add Bus"), Text(" adds a "), Link{text:"bus",target:"mixer.md"}, Text(" with "), Cmd("mixer.new_bus"), Text(" and "), Code("x")]`.
  - `anchors_follow_ruling_13` — `anchor("Faders, knobs and level boxes") == "faders-knobs-and-level-boxes"`, `anchor("M S R I") == "m-s-r-i"`.
  - `mixer_page_has_its_sections` — `page("mixer")` sections’ headings start `["The Mixer", "Where the mixer is", "The mixer bar", …]`; the "Where the mixer is" section's `commands == ["window.mixer"]` and its `text` contains `"Mixer"` and no `"[[cmd:"`.
  - `reading_order_follows_the_index` — first three slugs `["index", "getting-started", "songs-and-files"]`; `reading_order().len() == SOURCES.len()`.
  - `section_for_command_finds_the_mixer` — `section_for_command("window.mixer")` → page `"mixer"`, anchor `"where-the-mixer-is"`.

- [ ] **Step 2: Run them to verify they fail**
  Run: `~/.cargo/bin/cargo test -p core-control --test manual`
  Expected: FAIL — `core_control::manual` does not exist.

- [ ] **Step 3: Implement `crates/core-control/src/manual.rs`** with the interfaces above. Hand parser, no new dependency. `**`, `*`, `` ` ``, `[t](x)`, `[[cmd:id]]` only; anything unmatched stays `Text`.

- [ ] **Step 4: Run the tests to verify they pass**
  Run: `~/.cargo/bin/cargo test -p core-control --test manual`
  Expected: PASS (8 tests).

- [ ] **Step 5: fmt, clippy, commit**
  ```bash
  ~/.cargo/bin/cargo fmt --check && ~/.cargo/bin/cargo clippy -p core-control --all-targets -- -D warnings
  git add crates/core-control/src/manual.rs crates/core-control/src/lib.rs crates/core-control/tests/manual.rs
  git commit -m "feat(manual): embed the manual pages and parse them into sections"
  ```

### Task 2: Manual integrity tests, banned names, refresh for #71

**Files:**
- Create: `crates/core-control/tests/manual_coverage.rs`
- Modify: `crates/core-control/tests/names.rs` (new test)
- Modify: `docs/manual/mixer-channel-menu.md`, `docs/manual/groups-and-vcas.md`, `docs/manual/mixer.md`, `docs/manual/index.md`, `docs/manual/COVERAGE.md` (spec ruling 12)

**Interfaces:**
- Consumes: Task 1 `manual::{pages, Page, Section, Block, Inline, Status, SOURCES}`; `registry::{COMMANDS, find}`.

- [ ] **Step 1: Write the failing tests** in `manual_coverage.rs` (each failure message lists every offender, not the first):
  - `every_registry_command_has_a_manual_entry` — every `COMMANDS[i].id` is in some page's `meta.commands`.
  - `manual_command_ids_are_registered` — every id in any `meta.commands` and every `Inline::Cmd` in any block is `registry::find(id).is_some()`.
  - `planned_ids_are_not_registered_yet` — every `meta.planned_commands` id has `registry::find(id).is_none()`; message: `"<id> is registered now: move it from planned_commands to commands in <page>.md"`.
  - `listed_commands_are_referenced_in_the_body` — every `meta.commands` id appears as `Inline::Cmd` somewhere in that page.
  - `relative_links_resolve` — every `Inline::Link` target not starting with `http` is `<slug>.md` or `<slug>.md#<anchor>` naming an existing page (and section anchor).
  - `upcoming_pages_say_so_in_the_index` — for each `Status::Upcoming` page, `index.md` has its link followed by `*(upcoming)*`; for current pages it does not.
  - In `names.rs`: `no_manual_text_names_a_third_party_product` — scan every line of every `SOURCES` text with `third_party_name`; assert no hits (format `"<file>:<line>: <name>"`).

- [ ] **Step 2: Run them**
  Run: `~/.cargo/bin/cargo test -p core-control --test manual_coverage --test names`
  Expected: `upcoming_pages_say_so_in_the_index` passes today, all coverage tests pass (the draft covers 300/300); if any fail, fix the page, not the test. Then make the ruling-12 edits below and expect the doc assertions in Step 3 to hold.

- [ ] **Step 3: Refresh the pages for the merged mixer channel menu (#71)**
  - `mixer-channel-menu.md`: drop `status: upcoming`; present tense; remove the "Until then…" fallback paragraph.
  - `groups-and-vcas.md`: every "Mixer ▸ …" path becomes the strip name menu item or the mixer bar's **Add VCA** button; drop the "being replaced" note.
  - `mixer.md`: the Mixer window has no transport bar of its own (press Space there to play).
  - `index.md`: remove `*(upcoming)*` from item 23. `COVERAGE.md`: no row changes.
  Add to `manual_coverage.rs`: `no_page_mentions_the_removed_mixer_menu` — no page text contains `"Mixer ▸"` or `"Mixer menu"` except `mixer-channel-menu.md`'s one sentence saying it was removed (allow-list that file).

- [ ] **Step 4: Run all core-control manual tests**
  Run: `~/.cargo/bin/cargo test -p core-control --test manual --test manual_coverage --test names`
  Expected: PASS.

- [ ] **Step 5: fmt, clippy, commit**
  ```bash
  git add crates/core-control/tests/manual_coverage.rs crates/core-control/tests/names.rs docs/manual/
  git commit -m "test(manual): registry coverage, ids, links and names checked against the manual"
  ```

### Task 3: Manual search

**Files:**
- Modify: `crates/core-control/src/manual.rs`
- Test: `crates/core-control/tests/manual_search.rs`

**Interfaces:**
- Produces:
  - `pub const QUERY_MAX: usize = 200;` `pub const EXCERPT_CHARS: usize = 140;` `pub const LIMIT_MAX: usize = 50;`
  - `pub struct Hit { pub page: &'static str, pub page_title: &'static str, pub section: &'static str, pub anchor: &'static str, pub excerpt: String, pub command: Option<&'static str>, pub upcoming: bool }`
  - `pub fn search(query: &str, limit: usize) -> Vec<Hit>` — query trimmed and cut to `QUERY_MAX` chars; empty → `[]`; terms = whitespace split, case-insensitive (Unicode `to_lowercase`), every term must occur in the section's heading, page title, `text`, or the title/id of one of its `commands` (AND). Score: 3 all terms in heading or page title, 2 a command title matches, 1 body only; ties keep reading order. `limit` clamped to `1..=LIMIT_MAX`. One hit per section. The intro section (anchor `""`) is searched too.
  - Excerpt: from `text`, a window of at most `EXCERPT_CHARS` chars around the first term's first match, cut at word boundaries on char boundaries, `…` at a cut end; a heading-only match uses the section's first sentence.
  - `command`: the first of the section's `commands` whose title or id matches a term, else the section's first command, else `None`.

- [ ] **Step 1: Write the failing tests**
  - `split_finds_the_region_section_with_its_command` — `search("split", 10)` non-empty; some hit has `command == Some("region.split")` (documented in `audio-regions.md` and `midi-regions.md`); every excerpt contains (case-insensitively) `"split"`.
  - `all_terms_must_match` — `search("mixer sends", 20)` every hit's section text+heading contains both words; `search("mixer zzzqqq", 20).is_empty()`.
  - `heading_matches_rank_first` — `search("Sends", 5)[0].section == "Sends"` and `.page == "mixer"`.
  - `excerpts_are_short_and_marked` — for `search("fader", 50)`: every `excerpt.chars().count() <= EXCERPT_CHARS + 2`; an excerpt cut at either end starts/ends with `…`.
  - `upcoming_hits_say_so` — some hit of `search("split tool", 10)` has `page == "midi-regions"` and `upcoming == true`.
  - `odd_queries_never_panic_and_excerpts_are_clean` — for `["", "   ", &"a".repeat(1000), "*", "[[cmd:", "(", "é", "→", "**bold**"]`: no panic; every excerpt has no `"**"` and no `"[[cmd:"`; `search("", 10).is_empty()`; `search("   ", 10).is_empty()`.
  - `limit_is_clamped` — `search("the", 0).len() == 1`; `search("the", 1000).len() <= LIMIT_MAX`.

- [ ] **Step 2: Run to verify they fail**
  Run: `~/.cargo/bin/cargo test -p core-control --test manual_search` — Expected: FAIL (`search` missing).

- [ ] **Step 3: Implement `search`** per the interface.

- [ ] **Step 4: Run to verify they pass** — same command; Expected: PASS (7 tests).

- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(manual): search the manual by section with excerpts"`

### Task 4: The Help commands in the registry, and their manual page

**Files:**
- Modify: `crates/core-control/src/registry.rs` (six entries after `window.song_notes`; `keys.edit` after `keys.reset`; params consts `HELP_SEARCH_PARAMS`, `HELP_MANUAL_PARAMS`, `COMMAND_ID_PARAMS`)
- Create: `docs/manual/help.md` (front matter `title: Help and the Manual`, `topic: help`, `commands: [help.search, help.manual, help.shortcuts, help.show, help.print_shortcuts, keys.edit]`)
- Modify: `crates/core-control/src/manual.rs` (`SOURCES` gains `help.md`), `docs/manual/index.md` (item 31 under "Setup, sharing and help"), `docs/manual/settings-and-keys.md` (its "Keyboard Shortcuts" section links `[[cmd:help.shortcuts]]` and `help.md`), `docs/manual/COVERAGE.md` (6 rows; header counts 306/306)
- Test: `crates/core-control/tests/commands.rs`, `crates/core-control/tests/bindings.rs`

**Interfaces:**
- Produces: the six registry entries of Global Constraints. Params: `help.search` `query` (Text, optional, help "Words to search the manual for (typed into its search field)."); `help.manual` `page` (Text, optional, help "A manual page, such as mixer, or mixer#sends."); `help.show` / `keys.edit` `command` (Text, required, help "A command ID from commands.list."). `validate_args` refuses: `command` not `registry::find`-able → `params` error `no command "<id>" (see commands.list)`; `page` whose part before `#` is not `manual::page`-able, or whose anchor no section has → `params` error `no manual page "<page>"`; `query` longer than `manual::QUERY_MAX`.
- `help` texts: help.search "Opens the manual's search, with the words typed when given."; help.manual "Opens the VizDAW Manual, at a page or section when given."; help.shortcuts "Opens Keyboard Shortcuts: every command and its key as you have set them."; help.show "Points at a command in the app: opens its menu with it highlighted, or flashes its button."; help.print_shortcuts "Opens the keyboard shortcuts as a page to print or save as PDF."; keys.edit "Opens Settings › Keys with this command selected."

- [ ] **Step 1: Write the failing tests**
  - `commands.rs::the_help_commands_are_registered_as_designed` — for each of the six: `find(id)` is `Some`, `menu`, `title`, `shortcut`, `menu_item`, `document == false`, `class` and non-empty `help` equal the Global Constraints values; `help.search.yields == true`.
  - `commands.rs::help_params_are_checked` — `validate_args(find("help.show"), {"command":"nope.x"})` is `Err` with message containing `no command "nope.x"`; `{"command":"window.mixer"}` is `Ok`; `help.manual {"page":"mixer#sends"}` Ok, `{"page":"mixer#nope"}` and `{"page":"nope"}` Err containing `no manual page`; `help.search {"query": "a".repeat(201)}` Err.
  - `bindings.rs::help_search_key_is_free` — `Keymap::default().holder(Chord::parse("⇧⌘/").unwrap(), KeyContext::Global) == Some("help.search")`; no other `COMMANDS` entry's `default_chords` contains that chord; `RESERVED` has no `("/", SHIFT|COMMAND, _)`.
  - `bindings.rs::a_users_shift_cmd_slash_wins_over_help_search` — `Keymap::from_json(COMMANDS, r#"{"vizdaw_keys":1,"bindings":{"transport.play_stop":["⇧⌘/"]}}"#)` → `holder(⇧⌘/) == Some("transport.play_stop")`, `chords("help.search").is_empty()`, skipped list empty.
  - Task 2's `every_registry_command_has_a_manual_entry` and `listed_commands_are_referenced_in_the_body` now cover the six (they fail until `help.md` exists).

- [ ] **Step 2: Run to verify they fail**
  Run: `~/.cargo/bin/cargo test -p core-control --test commands --test bindings --test manual_coverage`
  Expected: FAIL (unknown ids).

- [ ] **Step 3: Add the registry entries and the params checks; write `docs/manual/help.md`** — sections: "Search the manual" (Help ▸ Search…, ⇧⌘/; results, excerpt, key, Show ›, Return), "Read the manual", "Keyboard Shortcuts" (grouping, search, Edit in Settings ›, Print or Save as PDF…, manual links), "Show ›" (menu highlighted; on macOS a copy of the menu under the button; or the button flashes), "Co-Producer and the manual" (it can search the manual and point at commands). Each listed id as `[[cmd:id]]`. No banned names.

- [ ] **Step 4: Run to verify they pass**
  Run: `~/.cargo/bin/cargo test -p core-control`
  Expected: PASS (whole crate; existing commands/list tests updated only where they count commands).

- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(help): register the Help commands and document them"`

### Task 5: `manual.search` on the control channel

**Files:**
- Modify: `crates/core-control/src/request.rs` (`COMMAND_NAMES` gains `"manual.search"`; parse; `Command::ManualSearch { query: String, limit: u32 }`)
- Modify: `crates/core-control/src/co_producer.rs` (`admit` allows `Command::ManualSearch { .. }`; module doc's verb list mentions it)
- Modify: `crates/vizdaw-gpui/src/control.rs` (answer it)
- Modify: `crates/core-ffi/src/control.rs` only if its exhaustive `match` over `Command` needs an arm (answer `unavailable`)
- Test: `crates/core-control/tests/protocol.rs`, `crates/core-control/tests/co_producer.rs`, `crates/vizdaw-gpui/tests/control.rs`

**Interfaces:**
- Consumes: Task 3 `manual::{search, Hit, QUERY_MAX, LIMIT_MAX}`; `menus::key_text`.
- Produces: request `{"command":"manual.search","params":{"query":<string ≤200>,"limit"?:1..=50 (default 10)}}`; reply
  `{"results":[{"page","title","section","anchor","excerpt","upcoming","command":null|{"id","title","keys":<string|null>}}]}` where `title` is the page title and `keys` is `key_text` over the app's live keymap.

- [ ] **Step 1: Write the failing tests**
  - `protocol.rs::manual_search_parses` — `{"query":"split"}` → `ManualSearch{query:"split",limit:10}`; `{"query":"x","limit":51}` and `{"limit":5}` (no query) and `{"query":"x","extra":1}` → `invalid_params`.
  - `co_producer.rs::the_gate_admits_manual_search` — `admit` of `ManualSearch` is `Ok(())` with and without an open request.
  - `vizdaw-gpui/tests/control.rs::manual_search_answers_with_current_keys` — with the app's keymap rebinding `window.mixer` to `⌃⌥M` (assert first it is free by default; the same precondition holds wherever later tasks use `⌃⌥M`), `manual.search {"query":"mixer window"}` has a result whose `command.id == "window.mixer"` and `command.keys == "⌃⌥M"`; `{"query":""}` → `results == []`.

- [ ] **Step 2: Run to verify they fail**
  Run: `~/.cargo/bin/cargo test -p core-control --test protocol --test co_producer && ~/.cargo/bin/cargo test -p vizdaw-gpui --test control manual_search`
  Expected: FAIL.

- [ ] **Step 3: Implement** the parse arm, the gate arm, and the app's answer (a read of `AppState`, no document needed).

- [ ] **Step 4: Run to verify they pass** — same commands; Expected: PASS.

- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(control): manual.search answers from the embedded manual with current keys"`

### Task 6: Co-Producer's `search_manual` tool

**Files:**
- Modify: `crates/vizdaw-mcp/src/tools.rs` (`pub const SEARCH_MANUAL: &str = "search_manual";` tool JSON; `INSTRUCTIONS` gains one sentence; text formatter `manual_text(result: &Value) -> String`)
- Modify: `crates/vizdaw-mcp/src/lib.rs` (dispatch → `self.app.call("manual.search", params)`)
- Test: `crates/vizdaw-mcp/src/tools.rs` `#[cfg(test)]` and `crates/vizdaw-mcp/tests/server.rs`

**Interfaces:**
- Consumes: Task 5's verb and reply.
- Produces: tool `search_manual` — input `{query: string 1..=200 (required), limit?: integer 1..=50}`, `annotations: {"readOnlyHint": true}`, description "Search VizDAW's user manual, as shipped with this version. Each result is a manual section with a short excerpt and, when it has one, the command and the key the composer has set for it. Use it to answer how to do something in VizDAW; then help_show can point at the command on the composer's screen. Changes nothing." Text answer, one line per result: `<page title> › <section>: <excerpt>` then ` — <command title> (<keys>)` when a command has keys, ` — <command title> (no key)` when it has none; no results → `No manual section matches "<query>".`
- `INSTRUCTIONS` addition: "When the composer asks how to do something in VizDAW, search the manual with search_manual and answer from it; offer help_show to point at the command."

- [ ] **Step 1: Write the failing tests**
  - `tools.rs::search_manual_tool_is_read_only` — tool list from `tools_json(&list_json())` has `search_manual` with `readOnlyHint == true` and `required == ["query"]`; also tools `help_search`, `help_manual`, `help_shortcuts`, `help_show` exist (read class), and `help_print_shortcuts` and `keys_edit` do not.
  - `tools.rs::manual_text_formats_results` — on a reply with one hit (`command.keys: "⌥⌘M"`) and one with `command: null`: the first line starts with `"The Mixer › Where the mixer is: "` and ends with `" — Mixer (⌥⌘M)"`; the second starts with `"Themes › Choose a theme: "` and has no ` — `; empty results → `No manual section matches "zz".`
  - `server.rs::search_manual_calls_the_app` — with the test app fake, calling the tool sends `manual.search` with `{"query":"split","limit":10}`.
  - `names.rs` already scans `vizdaw-mcp/src` literals: no new hit.

- [ ] **Step 2: Run to verify they fail** — `~/.cargo/bin/cargo test -p vizdaw-mcp` — FAIL.
- [ ] **Step 3: Implement** the tool, dispatch and formatter.
- [ ] **Step 4: Run to verify they pass** — `~/.cargo/bin/cargo test -p vizdaw-mcp && ~/.cargo/bin/cargo test -p core-control --test names` — PASS.
- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(co-producer): search_manual tool over the shipped manual"`

### Task 7: The VizDAW Manual window (reading and search)

**Files:**
- Create: `crates/vizdaw-app/src/manual_view.rs` (+ `pub mod manual_view;` in `lib.rs`)
- Create: `crates/vizdaw-gpui/src/manual_window.rs` (+ `pub mod manual_window;` in `lib.rs`)
- Modify: `crates/vizdaw-gpui/src/app_state.rs` (`WindowKind::Manual` named `"manual"`; field `manual_window: Option<WindowHandle<ManualWindow>>`)
- Modify: `crates/vizdaw-gpui/src/control.rs` (`app_wide` runs `help.manual` and `help.search`; `state.get windows` lists the Manual window like the Plugin Manager; `manager_window` generalised to `app_window` so `ui.tree`/`ui.click`/`ui.key` reach it)
- Test: `crates/vizdaw-app/tests/manual_view.rs`, `crates/vizdaw-gpui/tests/manual_window.rs`

**Interfaces:**
- Consumes: Tasks 1, 3; `menus::key_text`; `licences_window.rs` / `plugin_manager_window.rs` as the window pattern (one per app, `SettingsWindow` key context so no document key acts, ⌘W closes); `text_input::TextInput` for the field.
- Produces:
  - `vizdaw_app::manual_view::ManualModel { pub query: String, pub results: Vec<manual::Hit>, pub selected: usize, pub page: &'static str, pub anchor: String }` with `new() -> Self` (page `"index"`), `set_query(&mut self, q: &str)` (re-runs `search(q, 20)`, `selected = 0`), `move_selection(&mut self, delta: i32)` (clamped), `open_selected(&mut self) -> bool` (sets `page`/`anchor` from the hit, clears nothing), `open(&mut self, page: &str, anchor: &str) -> Result<(), String>`.
  - `vizdaw_gpui::manual_window::{ManualWindow, open_manual(page: Option<&str>, cx: &mut App), open_search(query: Option<&str>, cx: &mut App), open_window(cx: &App) -> Option<WindowHandle<ManualWindow>>}`; constants `TITLE = "VizDAW Manual"`, `SEARCH = "Search the manual"` (field label), `SHOW = "Show ›"`, `UPCOMING = "Upcoming"`.
  - Layout: left, the search field over the page list (reading order; upcoming pages tagged) or, while the field has text, the results (heading `page › section`, excerpt, key chip from `key_text`, `Show ›` button recorded `button` "Show ›" with `Does::Command("help.show")`); right, the page drawn from `Block`s, scrolled to `anchor`. `Inline::Cmd(id)` draws the command's title as a link plus its key chip, recorded `link` with label = title and `Does::Command("help.show")`; `Inline::Link` opens that page/anchor. Return in the field = `open_selected`; ↑/↓ = `move_selection`.

- [ ] **Step 1: Write the failing tests**
  - `manual_view.rs::typing_searches_and_return_opens` — `set_query("sends")` → `results[0].section == "Sends"`; `open_selected()` → `page == "mixer"`, `anchor == "sends"`; `move_selection(-5)` keeps `selected == 0`.
  - `manual_view.rs::open_refuses_unknown_pages` — `open("nope","")` is `Err`.
  - `manual_window.rs::help_manual_opens_at_a_section` — run `help.manual {"page":"mixer#sends"}` through the channel: `state.get windows` has `kind == "manual"`, title `"VizDAW Manual"`; `ui.tree` of it has a heading `"Sends"`.
  - `manual_window.rs::help_search_focuses_the_field_with_the_query` — `help.search {"query":"split"}` → the field is `focused` with value `"split"`; results show and each has a `Show ›` button.
  - `manual_window.rs::search_results_show_the_users_key` — rebind `window.mixer` to `⌃⌥M` in `AppState.keys`; search "mixer window": the row for `window.mixer` shows `⌃⌥M`, not `⌥⌘M`.
  - `manual_window.rs::opening_twice_keeps_one_window` — `help.manual` then `help.search` → one `manual` window; the field focused.
  - `manual_window.rs::help_changes_no_song` — with a demo song open, run every `help.manual`/`help.search` above; the song's undo title and dirty flag are unchanged.

- [ ] **Step 2: Run to verify they fail**
  Run: `~/.cargo/bin/cargo test -p vizdaw-app --test manual_view && ~/.cargo/bin/cargo test -p vizdaw-gpui --test manual_window` — FAIL.
- [ ] **Step 3: Implement** the model, the window, the `WindowKind`, the control routing.
- [ ] **Step 4: Run to verify they pass** — same commands — PASS.
- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(help): the VizDAW Manual window with live search"`

### Task 8: The Help menu and its keys

**Files:**
- Modify: `crates/vizdaw-gpui/src/menus.rs` (Help menu last: `help.search`, `help.manual`, separator, `help.shortcuts`, built like the Plugin Manager item: enabled with no document; actions `OpenHelpSearch`, `OpenManual`, `OpenShortcuts` in `action_for`; their keymap chords bound with no context via `fixed_keys`, plus the `delivered` form if the platform reports shifted `/` as `?`)
- Modify: `crates/vizdaw-gpui/src/lib.rs` (`cx.on_action` for the three → `open_search(None)`, `open_manual(None)`, `open_shortcuts` — the last one a stub opening nothing until Task 10, which replaces it)
- Modify: `crates/vizdaw-gpui/tests/command_rule.rs` (no new exceptions; add the Manual window to the windows whose controls are checked)
- Test: `crates/vizdaw-gpui/tests/menus.rs`

**Interfaces:**
- Consumes: Task 4 ids; Task 7 `open_search`, `open_manual`.
- Produces: `MenuModel.menus.last().title == "Help"`; actions `menus::{OpenHelpSearch, OpenManual, OpenShortcuts}`.

- [ ] **Step 1: Write the failing tests**
  - `menus.rs::the_help_menu_is_last_and_enabled_without_a_document` — `menu_model(None, &Keymap::default())`: last menu `"Help"`, items `[Command help.search "Search…" keys "⇧⌘/" enabled, Command help.manual enabled, Separator, Command help.shortcuts enabled]`.
  - `menus.rs::the_help_menu_shows_the_users_keys` — keymap from JSON binding `help.manual` to `⌃⌥H` (assert first that `Keymap::default().holder(⌃⌥H, Global)` is `None`; pick another free chord if not): its item's `keys == Some("⌃⌥H")`.
  - `menus.rs::help_search_key_binds_as_delivered` — `bindings(&Keymap::default())` has a binding for `OpenHelpSearch` with no context whose keystroke is `cmd-shift-/` on macOS (`ctrl-shift-/` elsewhere); if GPUI reports it as `cmd-?`, a second binding with that keystroke exists. Dispatching that keystroke in a test window with no document opens the Manual window with the field focused.
  - `command_rule.rs` existing `every_menu_item_runs_a_registered_command` passes with the Help menu; new `every_manual_window_control_runs_a_registered_command`.

- [ ] **Step 2: Run to verify they fail** — `~/.cargo/bin/cargo test -p vizdaw-gpui --test menus --test command_rule` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run to verify they pass** — same — PASS; also `~/.cargo/bin/cargo test -p vizdaw-gpui --test keys --test settings_keys` stays green (the Keys tab now lists a "Help" group).
- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(help): Help menu with Search…, VizDAW Manual and Keyboard Shortcuts"`

### Task 9: Show › (`help.show`)

**Files:**
- Create: `crates/vizdaw-gpui/src/help_show.rs`
- Modify: `crates/vizdaw-gpui/src/menus.rs` (`pub fn find_item(model: &MenuModel, id: &str) -> Option<ItemPath>`)
- Modify: `crates/vizdaw-gpui/src/menu_bar.rs` (`open_highlighted(&mut self, path: &ItemPath)`, `highlighted(&self) -> Option<&ItemPath>`; the highlighted row records `selected: true`; any click, key or Escape clears it)
- Modify: `crates/vizdaw-gpui/src/registry.rs` (`pub fn doing(&self, id: &str) -> Option<&Element>` — the first element whose `does` is `Command(id)` and that is visible)
- Modify: `crates/vizdaw-gpui/src/shell.rs` (DocumentWindow draws a flash overlay; records role `highlight`, label = command title, while it lasts)
- Modify: `crates/vizdaw-gpui/src/manual_window.rs` (Show › and `[[cmd:]]` links run `help.show`; the macOS/no-window menu copy via `cascade_menu` anchored under the button; a status line)
- Modify: `crates/vizdaw-gpui/src/control.rs` (`app_wide` runs `help.show`)
- Test: `crates/vizdaw-gpui/tests/help_show.rs`

**Interfaces:**
- Consumes: Task 4 `help.show {command}`; Task 7 window; `cascade_menu::CascadeEntry`.
- Produces:
  - `pub struct ItemPath { pub menu: usize, pub rows: Vec<usize>, pub titles: Vec<String> }` (`titles` = menu title then item titles, e.g. `["Window","Mixer"]`).
  - `pub enum ShowOutcome { Menu(ItemPath), MenuCopy(ItemPath), Flash { title: String }, NoPlace(String) }`; `pub fn show_command(id: &str, cx: &mut App) -> ShowOutcome` (spec ruling 7 order; `Menu` only off macOS with a front document window; `MenuCopy` otherwise when a menu item exists).
  - `pub const FLASH_MS: u64 = 1500;`
  - Copy: `NoPlace` text `"<Title> has no menu item or button. Its key is <keys>."` or `"<Title> has no menu item or button. Give it a key in Settings › Keys."`.
  - The channel answers `help.show` with `{"command":"help.show","shown":"menu"|"menu_copy"|"flash"|"none","path":[…]|null,"status":<NoPlace text>|null}`.

- [ ] **Step 1: Write the failing tests** (in-process; platform branches via `cfg!(target_os = "macos")`)
  - `find_item_walks_submenus` — `find_item(&menu_model(Some(&demo), &km), "window.mixer")` → titles `["Window","Mixer"]`; a Modify submenu item → three titles; `"help.show"` → `None`.
  - `show_opens_the_menu_with_the_item_highlighted` — demo open; `help.show {"command":"window.mixer"}`: off macOS → `shown == "menu"`, the document window's `ui.tree` has `menu` "Window" open and `menuitem` "Mixer" `selected`; on macOS → `shown == "menu_copy"`, the Manual window's tree has `menuitem` "Mixer" `selected` and a label "Window ▸ Mixer".
  - `show_flashes_an_on_screen_control` — pick a command with `menu_item == false` that the Arrange/Mix view records via `Does::Command` (choose one from `command_rule.rs`'s recorded set, e.g. `mixer.new_vca` on the mixer bar's Add VCA): `shown == "flash"`, the document window's tree has a `highlight` node labelled with its title; after advancing the clock `FLASH_MS + 100` it is gone.
  - `show_of_a_key_only_command_says_where_its_key_is` — `media.compact` (key-only, no default key; if the demo layout draws a control doing it, use another `menu_item == false` command the test asserts `Registry::doing` misses): bind it to a free chord `K` in the app's keymap → `shown == "none"`, status `"Compact Media has no menu item or button. Its key is K."`; unbind it → `"Compact Media has no menu item or button. Give it a key in Settings › Keys."`
  - `show_without_a_document_uses_the_menu_copy` — no document: `help.show window.mixer` → `"menu_copy"` on every platform.
  - `flash_after_the_window_closed_is_a_no_op` — start a flash, close the document window, advance the clock: no panic, no error.
  - `show_changes_no_song` — undo title and dirty flag unchanged after each of the above with a demo song.

- [ ] **Step 2: Run to verify they fail** — `~/.cargo/bin/cargo test -p vizdaw-gpui --test help_show` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run to verify they pass** — same, then `--test menus --test command_rule` — PASS.
- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(help): Show › opens the menu at the command or flashes its button"`

### Task 10: The Keyboard Shortcuts window

**Files:**
- Create: `crates/vizdaw-app/src/shortcuts.rs` (+ `pub mod shortcuts;`)
- Create: `crates/vizdaw-gpui/src/shortcuts_window.rs` (+ module; replaces Task 8's stub action)
- Modify: `crates/vizdaw-gpui/src/app_state.rs` (`WindowKind::Shortcuts` named `"shortcuts"`; `shortcuts_window` field), `crates/vizdaw-gpui/src/control.rs` (`app_wide` runs `help.shortcuts`; windows list; `app_window` reaches it), `crates/vizdaw-gpui/tests/command_rule.rs` (check its controls)
- Test: `crates/vizdaw-app/tests/shortcuts.rs`, `crates/vizdaw-gpui/tests/shortcuts_window.rs`

**Interfaces:**
- Consumes: `Keymap::table()`, Task 1 `section_for_command`, `menus::key_text`.
- Produces:
  - `pub const NO_KEY: &str = "—";`
  - `pub struct ShortcutRow { pub id: &'static str, pub title: &'static str, pub keys: Option<String>, pub manual: Option<(&'static str, &'static str)> }` (page slug, anchor)
  - `pub struct ShortcutGroup { pub menu: &'static str, pub rows: Vec<ShortcutRow> }`
  - `pub fn groups(table: &'static [CommandSpec], keys_of: impl Fn(&str) -> Option<String>, filter: &str) -> Vec<ShortcutGroup>` — groups in first-appearance order of `CommandSpec.menu` (as Settings › Keys), every command (menu item or not), filter matches title, id, menu or key text case-insensitively; empty groups dropped.
  - Window: title `"Keyboard Shortcuts"`; top bar: search field (label `"Search shortcuts"`), button `"Edit in Settings ›"` (`Does::Command("keys.edit")`), button `"Print or Save as PDF…"` (`Does::Command("help.print_shortcuts")`); rows selectable (`selected`), each with its key text or `NO_KEY` and a `"Manual"` link (`Does::Command("help.manual")`) when `manual` is `Some`. Rows rebuild when the keymap changes (observe `AppState`).

- [ ] **Step 1: Write the failing tests**
  - `shortcuts.rs::every_command_is_listed_by_menu` — `groups(COMMANDS, |id| …default…, "")` row count `== COMMANDS.len()`; group order starts `["File", "Media", "Edit", "Window", …]` as `COMMANDS` first-appearance; `transport.play_stop` row keys `Some("Space")`.
  - `shortcuts.rs::an_unbound_command_shows_a_dash` — `keys_of` returning `None` for `window.mixer` → its row `keys == None` (the window draws `NO_KEY`).
  - `shortcuts.rs::filter_matches_title_id_and_key` — filter `"⌥⌘M"` → only `window.mixer`; filter `"split"` → every row title or id contains "split"; filter `"zzz"` → `[]`.
  - `shortcuts.rs::rows_link_to_their_manual_section` — `window.mixer` row `manual == Some(("mixer","where-the-mixer-is"))`.
  - `shortcuts_window.rs::help_shortcuts_opens_one_window` — `help.shortcuts` twice → one `kind == "shortcuts"` window.
  - `shortcuts_window.rs::the_window_follows_the_users_keys` — after a Settings › Keys rebinding of `window.mixer` to `⌃⌥M` (through `KeyBindings` + `menus::rebind`), the open window's row shows `⌃⌥M` without reopening.
  - `shortcuts_window.rs::typing_filters_the_list` — `ui.key {"text":"mixer"}` into the field → every row label contains "Mixer"/"mixer".
  - `shortcuts_window.rs::a_manual_link_opens_the_section` — click the `window.mixer` row's "Manual" → Manual window at `mixer#where-the-mixer-is`.

- [ ] **Step 2: Run to verify they fail** — `~/.cargo/bin/cargo test -p vizdaw-app --test shortcuts && ~/.cargo/bin/cargo test -p vizdaw-gpui --test shortcuts_window` — FAIL.
- [ ] **Step 3: Implement** (the two buttons may run their commands' Task 11/12 handlers; until then `keys.edit` opens Settings › Keys without a selection and `help.print_shortcuts` answers `unavailable` "Not ready yet.").
- [ ] **Step 4: Run to verify they pass** — same, plus `--test command_rule` — PASS.
- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(help): Keyboard Shortcuts window from the current bindings"`

### Task 11: Edit in Settings › (`keys.edit`)

**Files:**
- Modify: `crates/vizdaw-gpui/src/settings_window/keys.rs` (selected row state `selected_key: Option<&'static str>`; the row records `selected`; scroll it into view through a `ScrollHandle`)
- Modify: `crates/vizdaw-gpui/src/settings_window/mod.rs` (`pub fn open_settings_keys_at(id: &str, cx: &mut App)`)
- Modify: `crates/vizdaw-gpui/src/control.rs` (`app_wide` runs `keys.edit`), `crates/vizdaw-gpui/src/shortcuts_window.rs` (button → selected row's id, or opens Keys with none)
- Test: `crates/vizdaw-gpui/tests/settings_keys.rs`

**Interfaces:**
- Consumes: Task 4 `keys.edit {command}`, Task 10 window.
- Produces: `open_settings_keys_at`; `SettingsWindow::selected_key(&self) -> Option<&'static str>`.

- [ ] **Step 1: Write the failing tests**
  - `keys_edit_opens_keys_with_the_row_selected` — `keys.edit {"command":"track.delete"}` → Settings open on Keys; `selected_key() == Some("track.delete")`; that row's element is `selected` and inside the list's visible part (`Registry::visible_part` is `Some`).
  - `keys_edit_with_settings_open_on_another_tab_switches_to_keys` — Settings on Appearance first → after `keys.edit` it is on Keys with the row selected.
  - `edit_in_settings_uses_the_selected_shortcut_row` — Shortcuts window: click the `window.mixer` row, then "Edit in Settings ›" → `selected_key() == Some("window.mixer")`; with no row selected → Keys opens, `selected_key() == None`.
  - `keys_edit_records_nothing` — the keymap and prefs are unchanged (no recording starts).

- [ ] **Step 2: Run to verify they fail** — `~/.cargo/bin/cargo test -p vizdaw-gpui --test settings_keys keys_edit` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run to verify they pass** — `~/.cargo/bin/cargo test -p vizdaw-gpui --test settings_keys --test shortcuts_window` — PASS.
- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(help): Edit in Settings opens Keys at the command"`

### Task 12: Print or Save as PDF (`help.print_shortcuts`)

**Files:**
- Modify: `crates/vizdaw-app/src/shortcuts.rs` (`pub fn cheat_sheet_html(groups: &[ShortcutGroup], version: &str) -> String`; `pub fn cheat_sheet_path(dir: &Path) -> PathBuf`)
- Modify: `crates/vizdaw-gpui/src/shortcuts_window.rs`, `crates/vizdaw-gpui/src/control.rs` (`app_wide` runs `help.print_shortcuts`)
- Create global: `vizdaw_gpui::shortcuts_window::Opener(pub Rc<dyn Fn(&Path, &mut App)>)` — default `cx.open_url(&format!("file://{}", path))` (Windows: `file:///C:/…` with forward slashes); tests install their own.
- Test: `crates/vizdaw-app/tests/shortcuts.rs`, `crates/vizdaw-gpui/tests/shortcuts_window.rs`, `crates/core-control/tests/names.rs` (nothing new: the HTML template is a literal in `vizdaw-app`; add `vizdaw-app/src/shortcuts.rs` to the scanned files of `no_refusal_text_names_a_third_party_product` only if it is not already scanned)

**Interfaces:**
- Consumes: Task 10 `groups`.
- Produces: HTML: `<!DOCTYPE html>`, `<title>VizDAW Keyboard Shortcuts</title>`, one `<h2>` per group, a two-column table per group (title, key or `—`), a `@media print` stylesheet, `<script>window.onload=()=>window.print()</script>`, every text HTML-escaped, UTF-8 `<meta charset>`. Path: `<dir>/vizdaw-shortcuts-<unix millis>-<pid>.html`, created with `create_new` (never overwrites); `dir` is `std::env::temp_dir()` in the app, a temp dir in tests.

- [ ] **Step 1: Write the failing tests**
  - `shortcuts.rs::cheat_sheet_lists_every_group_and_escapes` — html contains `<h2>Transport</h2>`, a row with `Play` and `Space`, `—` for an unbound row, `window.print()`; a title containing `<&>` (test group) appears as `&lt;&amp;&gt;`.
  - `shortcuts.rs::cheat_sheet_path_never_overwrites` — two calls with the same dir give different paths; writing uses `create_new`.
  - `shortcuts_window.rs::print_writes_the_sheet_and_opens_it` — with a test `Opener` capturing the path and a temp dir: click "Print or Save as PDF…" → the opener got one `.html` path inside the temp dir, the file exists and contains the user's current key for a rebound command.
  - `shortcuts_window.rs::print_refused_for_co_producer` — `commands.list` gives `help.print_shortcuts` class `refused`.

- [ ] **Step 2: Run to verify they fail** — `~/.cargo/bin/cargo test -p vizdaw-app --test shortcuts && ~/.cargo/bin/cargo test -p vizdaw-gpui --test shortcuts_window print` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run to verify they pass** — same — PASS.
- [ ] **Step 5: fmt, clippy, commit** — `git commit -m "feat(help): print or save the keyboard shortcuts as PDF through the browser"`

### Task 13: End-to-end and the manual check list

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (new `#[ignore = "needs a window server and VIZDAW_E2E_APP"]` tests)
- Modify: `docs/testing/manual-checks.md` (new rows after the last M-number, and Windows rows "As M…"; not `bugs.md`)

**Interfaces:**
- Consumes: everything above via the channel: `command.run help.*`, `state.get windows` (`kind` `"manual"`/`"shortcuts"`), `ui.tree`, `ui.key`, `ui.click`, `manual.search`.

- [ ] **Step 1: Write the e2e tests** (implementer writes and compiles them only; `~/.cargo/bin/cargo test -p vizctl --test e2e_gpui --no-run`)
  - `gpui_help_windows_open_from_their_commands` — demo; `help.manual`, `help.search`, `help.shortcuts` → `state.get windows` has kinds `manual` and `shortcuts`, titles "VizDAW Manual" and "Keyboard Shortcuts".
  - `gpui_help_search_types_and_opens_a_section` — `help.search`; `ui.key {"window": manual, "text": "sends"}`; `wait_in_tree` for a result labelled `The Mixer › Sends`; `ui.key {"key":"return"}` → the page heading "Sends" is in the tree.
  - `gpui_help_show_points_at_the_mixer_item` — search "mixer window", click the result's `Show ›`; macOS: a `menuitem` "Mixer" `selected` in the Manual window's tree; Linux/Windows: the document window's tree has `menu` "Window" open and `menuitem` "Mixer" `selected`.
  - `gpui_shortcuts_filter_and_edit_in_settings` — `help.shortcuts`; type "mixer"; every row label holds "Mixer"; click the `window.mixer` row and "Edit in Settings ›" → no error, Settings opened (the window count grows by one).
  - `gpui_manual_search_over_the_channel` — `manual.search {"query":"split"}` → non-empty `results`, each with `page`, `excerpt`.
- [ ] **Step 2: Add manual checks** — Help menu on each platform (⇧⌘/ / Ctrl+Shift+/ opens search, including with focus in a text field and with no song open); macOS: whether AppKit adds its own search field to Help (spec ruling 11) and that it doesn't swallow ⇧⌘/; Show › for a menu item, a mixer-bar button, a key-only command; Print or Save as PDF opens the browser's print dialog and saves a PDF on macOS, Windows and Linux; a user keys file's binding shows in search, links and Shortcuts.
- [ ] **Step 3: Controller runs** (not a subagent): macOS `scripts/make-gpui-app.sh` then `VIZDAW_E2E_APP=target/VizDAW-GPUI.app ~/.cargo/bin/cargo test -p vizctl --test e2e_gpui gpui_help -- --ignored --nocapture` and `… gpui_manual_search -- --ignored`; Linux box under `xvfb-run -a` per the file header. Expected: PASS.
- [ ] **Step 4: Full verification** — `~/.cargo/bin/cargo fmt --check && ~/.cargo/bin/cargo clippy --workspace --all-targets -- -D warnings && ~/.cargo/bin/cargo test --workspace` — PASS.
- [ ] **Step 5: Commit** — `git commit -m "test(e2e): Help windows, search and Show over the channel"` (and `docs(testing): …` for the check rows).
