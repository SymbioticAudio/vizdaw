# Co-Producer Gap Slice Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every registry change or remove command reaches Co-Producer through one shared translator table, with a preview that equals the apply, one ask rule, the H/M/L commands and read-backs, and a visible mark on Co-Producer's tracks and strips.

**Architecture:** core-control keeps the id lists the socket gate needs (`TRANSLATED`, `OWN_BRANCHES`, `EXCLUDED`, `PENDING`, `TARGETS`); `PREVIEWABLE` is derived from them. core-ffi holds the table (`translate::TABLE`, id → translator over `&Document`), which both `co_producer::preview_items` (on the history clone) and `Session::run_translated` (the real step) call; the app's per-command handlers keep their guards and route their model edit through it (spec §12 C2). One ask module (`co_producer_ask`) turns the diff into sheet rows, with today's cross-cutting rules as named functions.

**Tech Stack:** Rust 2024 workspace; core-model (document, commands, diff), core-control (registry, gate), core-ffi (Session, uniffi), vizdaw-app (command handlers, `DocSession`), vizdaw-gpui (GPUI views, control channel), vizdaw-mcp.

**Spec:** `docs/superpowers/specs/2026-12-14-co-producer-gaps-design.md` (binding). Read §5 and §12 before any task.

## Global Constraints

- No vendor, DAW or brand names in repo or UI text (crates/core-control/tests/names.rs). Plug-ins are "plug-in A/B/C/D".
- `cargo fmt --check` before every commit.
- Never overwrite or delete `.proptest-regressions` files.
- Never use `git stash`.
- Subagents: no GUI app launches, never run auval, never launch the app against the real home directory.
- Don't edit docs/testing/bugs.md.
- Do not override split-debuginfo (keep the repo's "packed").
- Never read ~/workspace/Suno2Logic.
- Don't touch LICENSE.
- Environment: `export PATH="$HOME/.cargo/bin:$PATH"`. Build and test only the crates a task touches (`-p <crate>`), never the whole workspace; run `du -sh target/debug` after a task's last build.
- Every task ends with `cargo fmt --check` and `cargo clippy -p <touched crates> --all-targets -- -D warnings`, both clean, before its commit.
- Every existing Co-Producer test keeps passing. A test's expectation may change only where its task names that test (spec §9).
- Sheet wording (spec §7): plain words, no ids, names through `core_model::diff::shown_name`.
- Ids in registry style: `seq`, `lane`, `strip`, `event`, `slot`, `media`, `dest`; dB as text (`"-3"`, `"-inf"`); ticks as integers at 15 360 per quarter note; note velocity 1–127 (scaled with `vizdaw_ffi::input::upscale_velocity`).
- A command that creates ids predicts them from `doc.counters()`, as `mixer_chores::instrument_commands` does.
- A translator never panics on hostile args: an unknown id, a wrong kind of event or track, or an out-of-range value is `VizError::Model` with words naming the parameter.
- A test body written here as a comment (`{ /* … */ }` or `// …` lines) is that test's specification, not its code: the implementer writes real setup and assertions that can fail. A reviewer rejects an empty or assert-free test.
- Ledger tests that pin counts: `core-control/tests/commands.rs::the_registry_has_unique_ids_and_answers_dialogs_by_parameter` and `core-control/tests/co_producer.rs::every_command_has_the_spec_class` (`COMMANDS.len()`, and the latter's `READ`/`ADD`/`CHANGE`/`REMOVE`/`SPEC_REFUSED` lists), `creative_commands_have_their_class` (`PREVIEWABLE.len()`) and `mixer_commands_have_their_class` (`MIXER_IDS.len()`). Every task that adds a registry command, a `TRANSLATED` or `OWN_BRANCHES` id, or a `MIXER_IDS` id bumps these counts, adds the id to its class list and appends "<task> adds <ids>" to the reason text; these changes count as named. New commands are key-only (no menu item), so the menus test stays as it is.

## Review Focus

1. **The composer clicks around between preview and yes.** Explicit targets mean the apply still hits exactly what the sheet listed; the parity test changes the selection between preview and apply (Task 2, `selection_between_preview_and_apply_changes_nothing`).
2. **Content leaves a track indirectly.** `region.move` of an own block onto a composer's track, or `media.remove` of media used only on own tracks, removes something from a track and must ask (Task 7 `moving_an_own_region_onto_a_composers_track_asks`, Task 15 `removing_media_used_on_own_tracks_asks`).
3. **A target that matches nothing.** `midi.delete_notes` or `midi.set_notes` over an empty range previews no item, applies no step, and shows no "other changes" line (Task 8 `an_empty_note_range_changes_nothing`).
4. **A stale or wrong-kind id.** A note id given to `region.*`, a region id given to a take command, a deleted event id: refused with words, nothing changes, no panic (`*_refuse_hostile_input` in Tasks 6–16).
5. **Hostile names.** A region, strip, take, sequence or media name with control characters or 500 characters shows safely on the sheet (Task 20 `new_names_show_safely`).

---

### Task 1: The shared table, the gate's lists and the coverage test

Moves every existing preview onto one table. Behaviour does not change: each entry carries a temporary `legacy` tag that reproduces today's per-group ask logic until Task 3.

**Files:**
- Modify: `crates/core-control/src/co_producer.rs` (lists, `PREVIEWABLE`, `admit_planned` target checks)
- Create: `crates/core-ffi/src/translate.rs`, `crates/core-ffi/src/translate/args.rs`, `crates/core-ffi/src/translate/basic.rs`
- Modify: `crates/core-ffi/src/lib.rs` (`pub mod translate;`), `crates/core-ffi/src/co_producer.rs` (`preview_items`; move `track_command`, `colour_command`, `loop_range_command`, `fixes_command` into `translate/basic.rs`)
- Test: `crates/core-control/tests/co_producer.rs`, `crates/core-ffi/tests/co_producer.rs`

**Interfaces:**
- Produces (core-control `co_producer`):
  - `pub const TRANSLATED: &[&str]`: the ids the core-ffi table holds. Starts as today's `PREVIEWABLE` minus `edit.undo`, `edit.redo`, `file.save`.
  - `pub const OWN_BRANCHES: &[&str] = &["edit.undo", "edit.redo", "file.save"];` (Task 17 adds the §12 C1 and layout branches.)
  - `pub const EXCLUDED: &[(&str, &str)]`: id → reason, never empty text.
  - `pub const PENDING: &[&str]`: change/remove ids a later task of this slice translates. Task 17 empties it and deletes it.
  - `pub fn excluded_reason(id: &str) -> Option<&'static str>`
  - `pub static PREVIEWABLE: std::sync::LazyLock<Vec<&'static str>>` = `TRANSLATED` then `OWN_BRANCHES`. Existing `.contains`, `.len`, `.to_vec` uses keep compiling; the one array pin does not (see Step 4).
  - `pub struct Target { pub id: &'static str, pub params: &'static [&'static str], pub message: &'static str }` and `pub const TARGETS: &[Target]`. Today's `admit_planned` arms move here with their exact messages: `track.rename`/`track.delete`/`lane.set_output` → `["seq","lane"]`, "name the track's `seq` and `lane`"; `region.set_fade_shape` → `["seq","lane","event"]`, "name the region's `seq`, `lane` and `event`"; the loop range pair → `["seq"]`, "name the sequence's `seq`"; the inserts → `["seq","tick"]`, "name the sequence's `seq` and the `tick`". `admit_planned` refuses with `ControlError::params(id, message)` when any listed param is missing.
- Produces (core-ffi `translate`):
  - `pub type Translator = fn(&Document, &str, &[(String, ArgValue)], &dyn PluginLookup) -> Result<Vec<Command>, VizError>;` (`PluginLookup` is `crate::mixer_chores::PluginLookup`; `id` is passed so the existing group translators move unchanged.)
  - `pub enum LegacyAsk { Own, Composers, Mixer, Creative, Fixes }` (deleted in Task 3)
  - `pub struct Entry { pub id: &'static str, pub translate: Translator, pub arm_eq: bool, pub legacy: LegacyAsk }`
  - `pub const TABLE: &[Entry]`
  - `pub fn entry(id: &str) -> Option<&'static Entry>`
  - `pub fn translate(doc: &Document, id: &str, args: &[(String, ArgValue)], host: &dyn PluginLookup) -> Result<Vec<Command>, VizError>`: unknown id is `Model` "Co-Producer cannot preview <id> yet.". A translator with nothing to do returns an empty Vec (today's `fixes_command` `None`).
  - `translate/args.rs`: `pub(crate) fn need_id(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<u64, VizError>`, `opt_id`, `need_int -> i64`, `opt_int`, `need_text -> &str`, `opt_text`, `opt_flag -> Option<bool>`, `opt_db(id, args, name) -> Result<Option<f64>, VizError>` (accepts `-inf`), `id_list(id, args, name) -> Result<Vec<u64>, VizError>` (wraps `core_control::co_producer::id_list`). Later tasks use only these to read args.

- [ ] **Step 1: Write the failing tests**

In `crates/core-control/tests/co_producer.rs`:

```rust
#[test]
fn every_change_or_remove_command_is_translated_branched_excluded_or_pending() {
    use core_control::co_producer::{OWN_BRANCHES, PENDING, TRANSLATED, excluded_reason};
    for c in COMMANDS {
        let k = [c.class, effective_class(c, &[])];
        if !k.iter().any(|k| matches!(k, Class::Change | Class::Remove)) {
            continue;
        }
        let homes = [
            TRANSLATED.contains(&c.id),
            OWN_BRANCHES.contains(&c.id),
            excluded_reason(c.id).is_some(),
            PENDING.contains(&c.id),
        ];
        assert_eq!(homes.iter().filter(|h| **h).count(), 1, "{}", c.id);
    }
}

#[test]
fn the_exclusion_list_names_real_commands_with_reasons() {
    for (id, why) in co_producer::EXCLUDED {
        assert!(registry::find(id).is_some(), "{id}");
        assert!(why.len() >= 12, "{id}: give a reason");
        assert!(!co_producer::TRANSLATED.contains(id), "{id}");
    }
}

#[test]
fn previewable_is_the_table_and_the_branches() {
    let mut want: Vec<&str> = co_producer::TRANSLATED.to_vec();
    want.extend(co_producer::OWN_BRANCHES);
    assert_eq!(*PREVIEWABLE, want);
}
```

In `crates/core-ffi/tests/co_producer.rs`:

```rust
#[test]
fn the_table_is_the_gates_translated_list() {
    use std::collections::BTreeSet;
    let ids: Vec<&str> = vizdaw_ffi::translate::TABLE.iter().map(|e| e.id).collect();
    let set: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(set.len(), ids.len(), "an id twice");
    let want: BTreeSet<&str> = core_control::co_producer::TRANSLATED.iter().copied().collect();
    assert_eq!(set, want);
}
```

`EXCLUDED` starts with (reasons in this spirit, each pointing at its replacement where one exists):
`editors.insert_event` ("acts at the list editor's cursor: use midi.write_notes or midi.write_controller"); `editors.nudge_earlier|later|up|down` ("nudges the selection: use midi.move_notes or region.move"); `modify.transpose|quantize|change|move` ("modifies the selection: use the matching modify.*_notes command"); `modify.again`, `modify.template`, `modify.exact_mode` ("panel memory, not an edit of named notes"); `modify.select_by_rule` ("changes what is selected, not named notes"); `region.fade_in_to_cursor`, `region.fade_out_from_cursor` ("fades the selection to the playhead: use region.set_fades"); `locator.set_0`…`locator.set_9` ("sets a locator at the playhead: use locator.set"); `locator.clear_0`…`locator.clear_9` ("use locator.clear"); `automation.gesture` ("a live control gesture: use automation.write"); `automation.mode.off|read|touch|latch|write|trim` ("sets the selected strips' mode: use automation.set_mode"); `automation.suspend` ("app-wide: suspends automation in every open song"); `track.make_mine`, `mixer.make_mine` ("only the composer takes a track over"); and the §3 ids present in the registry: `transport.record`, `record.keep_pass`, `record.discard_pass`, `record.set`, `record.recover`, `media.compact`, `region.reload_external`, `keys.save`, `keys.load`, `keys.reset`, `file.close`, `file.save_as`, `audio.set`, `ui.theme`, `plugins.new_channel_eq`, `plugins.install_multiq`, `plugins.default_eq`, `ui.customize_transport`, `ui.set_transport_bar`, `ui.reset_transport_bar`, `settings.co_producer`, `settings.co_producer_answer`, `surface.inject`.

`PENDING` starts with: `file.project_settings`, `media.convert`, `media.relink`, `media.rename`, `sequence.make_reference`, `drum.add_row`, `drum.split_row`, `drum.remove_row`, `region.normalize`, `region.remove_fades`, `region.crossfade`, `region.remove_crossfade`, `lane.set_input`, `lane.set_monitor`, `lane.set_input_fx`, `lane.set_mpe`, `lane.track_synth`, `destination.set_return_latency`, `destination.set_midi_mix`, `destination.set_mpe`, `destination.add_midi`, `destination.edit_midi`, `track.choose_take`, `track.rename_take`, `track.delete_take`, `automation.set_mode`.

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p core-control --test co_producer every_change_or_remove previewable_is the_exclusion_list` and `cargo test -p core-ffi --test co_producer the_table_is`
Expected: compile errors (`TRANSLATED`, `translate` not found).

- [ ] **Step 3: Implement the lists, the table and the table-driven preview**

`TABLE` entries: the chores (`chores::command_for`, wrapped to a one-element Vec; `legacy: Composers`), the mixer and group ids (`mixer_chores::commands_for`; `arm_eq: true`; `legacy: Mixer`), `automation.write`/`automation.set_shape` (`creative::commands_for`; `legacy: Creative`), the three fixes (`basic::fixes`; `legacy: Fixes`), `track.rename`/`track.delete`/`mixer.set_colour` (`legacy: Own`), the loop range pair (`legacy: Composers`).

`preview_items` becomes: for each planned command, `OWN_BRANCHES` ids keep their present code (undo, redo, save); every other id calls `translate::translate(h.doc(), id, &p.args, host)` (arming the clone first when `entry.arm_eq`), runs each command with `run`, and builds rows by `entry.legacy` with today's per-group code moved verbatim into one `fn legacy_rows(kind: LegacyAsk, before: &Document, after: &Document, cmds: &[Command], host: &dyn PluginLookup) -> Vec<ChangeItemRow>`.

- [ ] **Step 4: Run the tests and the existing Co-Producer suites**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test co_producer --test chores --test mixer_chores --test creative --test fixes_preview --test bus_silence --test co_producer_copies`
Expected: all PASS. One changed test, by name: `crates/core-control/tests/co_producer.rs::chore_commands_have_their_class` pins `PREVIEWABLE` as an array in today's order (undo, redo and save at positions 3–5), which the derived order changes and which does not compile against a `LazyLock`; delete that `assert_eq!(PREVIEWABLE, &[..])` pin (the new `previewable_is_the_table_and_the_branches` replaces it) and keep the rest of the test. `the_filtered_list_has_classes` still passes (it sorts before comparing).

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-ffi --all-targets -- -D warnings
git add crates/core-control crates/core-ffi
git commit -m "feat(co-producer): one translator table behind every preview"
```

### Task 2: The real run through the table, the fixture and the parity harness

**Files:**
- Create: `crates/core-ffi/src/session/translated.rs` (`mod translated;` in `session.rs`), `crates/core-ffi/src/co_producer_fixture.rs` (`#[doc(hidden)] pub mod co_producer_fixture;` in `lib.rs`)
- Modify: `crates/core-ffi/src/translate.rs` (`step_label`), `crates/core-ffi/src/co_producer.rs` (`preview_document`), `crates/core-ffi/src/session.rs` (`run_chore` builds through `translate::translate`), `crates/core-ffi/src/session/co_producer_mixer.rs` (`run_mixer_edit`, both builds), `crates/core-ffi/src/session/co_producer_creative.rs` (`run_creative`), `crates/core-ffi/src/session/fixes.rs` (`set_builtin_sound`)
- Modify: `crates/vizdaw-app/src/session.rs` (trait method + impl), `crates/vizdaw-app/src/testing.rs` (`FakeSession`), `crates/vizdaw-app/src/commands.rs` (`run_in` dispatch; `run_track` explicit form), `crates/vizdaw-app/src/region_commands.rs` (`run_set_fade_shape` explicit form), `crates/vizdaw-app/src/track_routing.rs` (`lane.set_output` explicit form)
- Create: `crates/vizdaw-app/src/translated_commands.rs`
- Test: `crates/vizdaw-gpui/tests/co_producer_parity.rs` (new), `crates/vizdaw-app/tests/co_producer_commands.rs`

**Interfaces:**
- Consumes: `translate::{translate, entry, Entry}`, `core_control::co_producer::{TRANSLATED, OWN_BRANCHES}` (Task 1).
- Produces:
  - `impl Session { pub fn run_translated(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError> }` (uniffi-exported): validates with `co_producer::validated`, refuses ids not in `TABLE`, `Busy` while an edit is open (`edit_open_busy()`) or, for content edits, while recording (`records_busy`), builds through `translate::translate` under the lock, arms the EQ when `entry.arm_eq`, runs all commands as one step labelled `translate::step_label`, then does what `run_mixer_edit` does after a step: `reload_host`, `mark`, `release_vanished`, `resync_plugin_automation`, `send_mix_changes`. Mixer ids keep going through `run_mixer` (it already captures removed plug-ins and sends `set_param` first); `run_mixer_edit` builds with `translate::translate`.
  - `pub fn step_label(doc: &Document, id: &str, cmds: &[Command]) -> String` in `translate`: `chores::label` for chore ids, `mixer_chores::step_label(doc, id, title, cmds)` for mixer and group ids (`title` from `core_control::registry::find(id)`), else `cmds[0].label(doc)`; `""` cannot happen (an empty Vec makes no step and returns the snapshot unchanged).
  - `pub fn preview_document(history: &History, package: Option<&Path>, plan: &[Planned], host: &dyn PluginLookup) -> Result<(Vec<ChangeItemRow>, Document), VizError>` in `co_producer`; `preview_items` calls it and drops the document.
  - `impl Session { #[doc(hidden)] pub fn debug_preview_document_json(&self, plan: Vec<PlannedRow>) -> Result<String, VizError> }`: the clone's document as `debug_document_json` writes it; changes nothing, makes no token.
  - `DocSession::run_translated(&self, id: String, args: Vec<ControlArg>) -> Result<DocSnapshot, VizError>`; `FakeSession` pushes `"run_translated(<id>)"` to `calls` and `(id, args)` to `rec.translated: Vec<(String, Vec<ControlArg>)>`, then answers `command_result`.
  - `crates/vizdaw-app/src/translated_commands.rs`: `pub const IDS: &[&str]` (new commands only; empty now, each later task appends) and `pub fn run(id: &str, args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<Ran, ControlError>` (`check_names`, `wait_refusal`, then `doc.session().run_translated(id, control_args(args))` through `doc.apply_result`); `pub fn explicit(id: &str, args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<Ran, ControlError>` is the same body for an existing handler's explicit-target form. `run_in` checks `translated_commands::IDS` first.
  - `co_producer_fixture`: `pub struct Fixture { pub seq: u64, pub composers_audio: u64, pub composers_region: u64, pub composers_midi: u64, pub own_midi: u64, pub own_audio: u64, pub own_region: u64, pub composers_strip: u64, pub own_bus: u64 }` and `pub fn build() -> Result<(Arc<Session>, Fixture), VizError>`: from `Session::new_demo_audio()`, a composer's audio track with one region, a composer's MIDI track with 4 notes, then inside a Co-Producer request (begin, enter, leave, end): an instrument track with 4 notes, an audio track with one region, and a bus that `composers_strip` sends to. Later tasks add fields; none removes one.
  - `co_producer_fixture::cases(fx: &Fixture) -> Vec<(&'static str, Vec<PlannedRow>)>`: one planned command per `TRANSLATED` id, the single home of every case. The gpui parity harness and Task 20 both call it; neither rebuilds plans. Every later task appends its ids' cases here.
  - Parity harness in `co_producer_parity.rs`: `struct Parity { session: Arc<vizdaw_ffi::Session>, fx: Fixture, co: FakeCalls, doc: DocId }`; `fn parity(cx: &mut TestAppContext) -> Parity` (the store's demo factory hands out the fixture's session; Co-Producer switched on and a request begun as `co_producer_channel.rs::bare` does; copy `FakeCalls` from `co_producer_channel.rs:75`); `fn same(cx: &mut TestAppContext, p: &Parity, id: &str, plan: serde_json::Value)` (`id` names the case in failure messages): takes `debug_preview_document_json`, sends `co_producer.preview` then `co_producer.apply` on the Co-Producer source, allows the sheet when it opens, and asserts `p.session.debug_document_json()` equals the preview's document; `fn cases(fx: &Fixture) -> Vec<(&'static str, serde_json::Value)>` maps `co_producer_fixture::cases` to the preview's JSON plan (no plan is written in this file).

- [ ] **Step 1: Write the failing tests**

```rust
#[gpui::test]
fn the_parity_cases_cover_the_table(cx: &mut TestAppContext) {
    let p = parity(cx);
    let ids: std::collections::BTreeSet<&str> = cases(&p.fx).iter().map(|(id, _)| *id).collect();
    let want: std::collections::BTreeSet<&str> =
        core_control::co_producer::TRANSLATED.iter().copied().collect();
    assert_eq!(ids, want);
}

#[gpui::test]
fn every_table_entry_previews_what_it_applies(cx: &mut TestAppContext) {
    for (id, plan) in cases(&parity(cx).fx) {
        let p = parity(cx); // a fresh song per case; fixture ids are the same each time
        same(cx, &p, id, plan);
    }
}

#[gpui::test]
fn selection_between_preview_and_apply_changes_nothing(cx: &mut TestAppContext) {
    // Preview region.set_fade_shape with seq/lane/event naming
    // fx.composers_region; then, through state edits, select fx.own_region
    // (and, in a second run, nothing); then apply: the document is the
    // preview's, the named region got the shape and the selected one did
    // not (the command's menu form acts on the selection).
}
```

In `crates/vizdaw-app/tests/co_producer_commands.rs`: `explicit_forms_run_through_the_table` — on a `FakeSession`, `commands::run("region.set_fade_shape", seq/lane/event/fade/shape)`, `run("lane.set_output", seq/lane/output)` and `run("track.rename", seq/lane/name)` each log `run_translated(<id>)`; the same commands without `seq`/`lane` keep their present menu path (no `run_translated` call).

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p vizdaw-gpui --test co_producer_parity` and `cargo test -p vizdaw-app --test co_producer_commands explicit_forms`
Expected: compile errors (`run_translated`, `co_producer_fixture` not found).

- [ ] **Step 3: Implement as the Interfaces block says**

Explicit-target rule for existing handlers: when every param in the command's `TARGETS` row is given, the handler's model edit is `translated_commands::explicit`; otherwise its menu path is untouched. Undo labels must stay as today (`step_label` gives the same label `Session::edit` gives the same model command).

- [ ] **Step 4: Run the tests and the suites they touch**

Run: `cargo test -p vizdaw-gpui --test co_producer_parity --test co_producer_channel --test control` then `cargo test -p vizdaw-app --test co_producer_commands --test region_commands --test track_routing --test mixer_commands --test creative` then `cargo test -p core-ffi --test chores --test mixer_chores --test creative --test fixes_preview`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates/core-ffi crates/vizdaw-app crates/vizdaw-gpui
git commit -m "feat(co-producer): the real run shares the table; parity harness"
```

### Task 3: The ask rule

**Files:**
- Create: `crates/core-ffi/src/co_producer_ask.rs` (`pub mod co_producer_ask;` in `lib.rs`)
- Modify: `crates/core-ffi/src/co_producer.rs` (move `solo_changes`, `vca_solo_changed`, `cut_lines`, `with_cut_lines`, `feeders`, `names_text`, `into_composers_strip` into the ask module; delete `rows`, `own_rows`, `mixer_rows`, `legacy_rows`), `crates/core-ffi/src/translate.rs` (delete `LegacyAsk` and `Entry::legacy`)
- Modify: `crates/core-model/src/diff.rs` (`tracks`: ownership by what is removed; lane solo part)
- Test: `crates/core-ffi/tests/co_producer_ask.rs` (new), `crates/core-ffi/tests/chores.rs`, `crates/core-model/tests/diff.rs`

**Interfaces:**
- Consumes: `translate::translate`, `co_producer_fixture::build` (Tasks 1–2).
- Produces:
  - `pub struct Step<'a> { pub before: &'a Document, pub after: &'a Document, pub cmds: &'a [Command] }`
  - `pub fn decide(step: &Step<'_>, items: Vec<ChangeItem>, host: &dyn PluginLookup) -> Vec<ChangeItemRow>`: `base_rule`, then each of `RULES` in order.
  - `pub fn base_rule(items: Vec<ChangeItem>) -> Vec<ChangeItemRow>`: `composers_work = i.change != "added" && !i.co_producers`.
  - `pub type Rule = fn(&Step<'_>, &mut Vec<ChangeItemRow>);` and `pub const RULES: &[(&str, Rule)]` with these named functions, each carrying today's code and words:
    - `solo_rule`: strip solo changes, VCA solo changes, `WriteAutomation` to a `StripSolo` target, and (new) a lane solo change all ask, with today's lines "soloed: other tracks are silent while it's on" / "unsoloed: other tracks play again".
    - `bus_cut_rule`: `cut_lines` + `with_cut_lines`.
    - `feeds_composers_bus_rule`: when `mixer_chores::feeds_composers_bus(before, after)`, every row but "added" asks.
    - `into_composers_strip_rule`: any `LaneCmd::SetOutput` into a strip that is not Co-Producer's makes its track's row ask.
    - `synth_sound_rule`: the "Built-in Synth" sound item always asks.
  - `diff::tracks` ownership: a track item's `co_producers` is `old.co_producer && !removes(old, new)`, where `pub(crate) fn removes(old: &Lane, new: &Lane) -> bool` is true when an event id of any take of `old` is missing from `new`, a take is gone, or a drum row is gone. Changed notes no longer clear it (this replaces Ruling 3 for own tracks, spec §5.3).
  - Sequence-level items (tempo, meter, markers, loop range, comment, key slot, rename, delete) are always `co_producers: false`, so they always ask (spec §12 C4: sequences carry no owner flag).
- Unchanged: `edit.undo`/`edit.redo` (Ruling 7, spec §12 C6) and `file.save` keep their branches; `effective_class` stays in the gate.

- [ ] **Step 1: Write the failing tests (one per §5.3 row, on `co_producer_fixture::build()`)**

```rust
#[test]
fn adding_moving_and_changing_notes_on_an_own_track_needs_no_yes() {
    // modify.transpose_notes, modify.quantize_notes, modify.velocity_notes on fx.own_midi
    let p = preview(&s, transpose(fx.seq, fx.own_midi, 2));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert_eq!(p.items[0].change, "4 notes changed (pitch)");
    assert!(!p.items[0].composers_work);
}

#[test]
fn the_same_note_change_on_a_composers_track_asks() {
    let p = preview(&s, transpose(fx.seq, fx.composers_midi, 2));
    assert!(p.needs_yes && p.items.iter().all(|i| i.composers_work), "{p:?}");
}

#[test]
fn deleting_a_filled_own_track_asks_and_an_empty_one_does_not() { /* as previews_spare_co_producers_own_things */ }

#[test]
fn song_wide_items_always_ask() {
    // marker.rename, transport.set_loop_range, transport.insert_tempo on fx.seq
    for plan in [marker_rename(..), loop_range(..), insert_tempo(..)] {
        let p = preview(&s, plan);
        assert!(p.needs_yes && p.items.iter().all(|i| i.composers_work), "{p:?}");
    }
}

#[test]
fn the_named_rules_are_carried_over() {
    let names: Vec<&str> = vizdaw_ffi::co_producer_ask::RULES.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["solo", "bus_cut", "feeds_composers_bus", "into_composers_strip", "synth_sound"]);
}
```

Plus one unit test per named rule in `co_producer_ask.rs` (`solo_rule_asks_for_a_lane_solo`, `bus_cut_rule_adds_the_line`, …) on `core_engine::fixtures::Builder` documents.

In `crates/core-model/tests/diff.rs`: `an_own_tracks_changed_notes_are_its_own` — on `acting` + `notes(&d, bass.0, 4)`, a `SetVelocity` of all four gives `vec![ours("Track 3, Bass (Co-Producer)", "4 notes changed (velocity)")]`; deleting one by id and inserting another (same count) gives `item(..)`, not `ours(..)`.

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p core-ffi --test co_producer_ask` and `cargo test -p core-model --test diff an_own_tracks_changed_notes`
Expected: FAIL (own-track note changes ask today; `co_producer_ask` missing).

- [ ] **Step 3: Implement `co_producer_ask` and the diff ownership; `preview_items` calls `decide` for every table entry**

- [ ] **Step 4: Update the one existing test whose expectation §5.3 changes, then run everything**

Changed expectation, by name: `crates/core-ffi/tests/chores.rs::previews_match_what_the_apply_does` — the `modify.transpose_notes` and `modify.velocity_notes` plans act only on Co-Producer's track `ours`; they now preview with `needs_yes == false` and every item `composers_work == false`. The `modify.quantize_notes` plan (on `a` and `ours`) and both marker plans still ask. Assert per plan instead of the blanket `assert!(p.needs_yes)`.

Run: `cargo test -p core-ffi --test co_producer_ask --test co_producer --test chores --test mixer_chores --test creative --test fixes_preview --test bus_silence --test co_producer_copies` then `cargo test -p core-model --test diff` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS; no other expectation changed.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-model -p core-ffi --all-targets -- -D warnings
git add crates/core-model crates/core-ffi
git commit -m "feat(co-producer): one ask rule with the cross-cutting rules named"
```

### Task 4: Gate classes: release gate B2 lifted, and the Co-Producer-only classes

**Files:**
- Modify: `crates/core-control/src/co_producer.rs` (`effective_class`, delete `REFUSED_IN_26`, `list_json` filter, module docs), `crates/vizdaw-app/src/co_producer/commands.rs` (doc comment naming `REFUSED_IN_26`; `refused_in_26` renamed)
- Test: `crates/core-control/tests/co_producer.rs`, `crates/vizdaw-app/tests/co_producer_commands.rs`

**Interfaces:**
- Produces: `effective_class(spec, args)` with these Co-Producer-only classes (spec §12 C5; the registry class stays):
  - `file.import_midi` with `lane` → `Change` (and `TRANSLATED` gains it in Task 8; until then it is in `PENDING`); without → `Add`.
  - `track.duplicate` → `Add`.
  - M2 view-only → `Read`: `ui.view_arrange`, `ui.view_mix`, `editors.piano_roll`, `editors.list`, `editors.strip_chart`, `editors.drum_grid`, `editors.audio_editor`, their `_window` forms, `editors.close_detail`, `window.mixer`, `window.media_pool`, `window.song_notes`.
  - M12 → `Add`: `file.import_stems`, `file.import_dawproject`, `file.import_aaf`. (`file.open`, `file.open_copy` stay refused.)
  - L5 → `Change`: `surface.add`, `surface.remove`, `surface.unlearn` (into `PENDING`), `surface.learn` (into `EXCLUDED`: "waits for a hardware message; nothing to preview"). `surface.inject` stays refused.
  - `media.import` with `lane` stays `Refused`; the bus/group/VCA rules stay.
- vizdaw-app's `refused_in_26` helper (`co_producer/commands.rs:66`) is renamed `refused_for_co_producer` (same body over `effective_class`); its doc comment drops B2.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn b2_is_lifted() {
    let f = |id| registry::find(id).unwrap();
    assert_eq!(effective_class(f("track.duplicate"), &[]), Class::Add);
    assert_eq!(effective_class(f("file.import_midi"), &[]), Class::Add);
    assert_eq!(
        effective_class(f("file.import_midi"), &[("lane".into(), ArgValue::Int(2))]),
        Class::Change
    );
}

#[test]
fn co_producer_only_classes_leave_the_registry_alone() {
    for (id, want) in [("ui.view_mix", Class::Read), ("window.song_notes", Class::Read),
                       ("file.import_stems", Class::Add), ("surface.add", Class::Change)] {
        let spec = registry::find(id).unwrap();
        assert_eq!(effective_class(spec, &[]), want, "{id}");
        assert_eq!(spec.class, Class::Refused, "{id}: the registry class stays");
    }
}
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p core-control --test co_producer b2_is_lifted co_producer_only_classes`
Expected: FAIL.

- [ ] **Step 3: Implement `effective_class`; delete `REFUSED_IN_26`**

- [ ] **Step 4: Update the tests whose expectations this task changes, by name, then run**

In `crates/core-control/tests/co_producer.rs`:
- `co_producer_cannot_import_stems`: `file.import_stems` is now listed with class `"add"`, and `command.run` admits it; rename it `co_producer_imports_stems_as_an_add`.
- `track_duplicate_is_refused`: becomes `track_duplicate_is_an_add` (admitted on `command.run`, listed as `"add"`).
- `no_add_command_writes_notes`: drop the `REFUSED_IN_26` arm and the closing loop; `NOTELESS_ADDS` gains `file.import_aaf`, `file.import_dawproject`, `file.import_midi`, `file.import_stems`, `track.duplicate` (kept sorted); rename it `every_add_is_classified`.
- `the_filtered_list_has_classes`: filter by `effective_class(c, &[]) != Class::Refused` and compare `c["class"]` with `effective_class(spec, &[]).name()`.
- `co_producer_writes_no_notes`: delete (B2 lifted); Task 8 adds `co_producer_writes_notes_only_through_a_preview`.
- `NOTELESS_ADDS` is renamed `CLASSIFIED_ADDS`; its doc comment names the adds that copy notes (`file.import_midi`, `track.duplicate`; Task 10 adds `sequence.duplicate` and `sequence.new`).

In `crates/vizdaw-app/tests/co_producer_commands.rs`:
- `co_producer_import_onto_a_track_is_refused`: only the `media.import`-with-`lane` cases stay refused; `file.import_midi` with `lane` is now a change (`changes_work` true); `file.import_midi` with `new_project` and both `track.duplicate` forms are adds (neither refused nor `changes_work`). Rename it `co_producer_import_classes`.

Run: `cargo test -p core-control --test co_producer` and `cargo test -p vizdaw-app --test co_producer_commands`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p vizdaw-app --all-targets -- -D warnings
git add crates/core-control crates/vizdaw-app
git commit -m "feat(co-producer): lift B2; Co-Producer-only classes through effective_class"
```

### Task 5: Copies of the composer's material stay the composer's (spec §12 C4)

**Files:**
- Modify: `crates/core-model/src/command/mod.rs` (`Report.copied`), `crates/core-model/src/command/lane.rs` (`Duplicate`), `crates/core-model/src/command/sequence.rs` (`Duplicate`), `crates/core-model/src/command/reference.rs` (`MakePrivateCopy`), `crates/core-model/src/marks.rs`, `crates/core-model/src/history.rs` (pass the report's copies to `settle`)
- Test: `crates/core-model/tests/copies.rs`, `crates/core-ffi/tests/co_producer_ask.rs`

**Interfaces:**
- Produces:
  - `Report { pub copied: Vec<(AnyId, AnyId)>, .. }`: (source, copy) for each lane and strip a command copies.
  - `pub fn settle(before: &Document, after: &mut Document, acting: bool, copied: &[(AnyId, AnyId)])`: a new lane or strip listed as a copy takes its source's `co_producer` flag (and so gets no " (Co-Producer)" suffix unless the source had one); everything else as today. All callers pass `&report.copied` (hand steps pass it too).
  - Lanes and strips Co-Producer makes from nothing keep `co_producer = true`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn an_acting_duplicate_of_a_composers_track_stays_the_composers() {
    // History::set_acting(true); LaneCmd::Duplicate of "Lead Vox"
    let copy = /* the new lane */;
    assert!(!copy.co_producer);
    assert!(!copy.name.ends_with(core_model::marks::SUFFIX));
}

#[test]
fn an_acting_duplicate_of_an_own_track_is_its_own() { /* source marked → copy marked */ }

#[test]
fn a_duplicated_sequence_keeps_each_lanes_owner() { /* SequenceCmd::Duplicate, acting */ }
```

In `co_producer_ask.rs`: `editing_a_copy_of_the_composers_track_asks` — `track.duplicate` of `fx.composers_midi` by `command.run`-equivalent session call inside a request, then `modify.transpose_notes` on the copy previews with `needs_yes`.

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p core-model --test copies` and `cargo test -p core-ffi --test co_producer_ask editing_a_copy`
Expected: FAIL (copies are marked today).

- [ ] **Step 3: Implement `Report.copied` and the new `settle`**

- [ ] **Step 4: Run**

Run: `cargo test -p core-model --test copies --test history --test co_producer_requests --test diff` then `cargo test -p core-ffi --test co_producer --test co_producer_ask --test tracks`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-model -p core-ffi --all-targets -- -D warnings
git add crates/core-model crates/core-ffi
git commit -m "feat(model): copies keep their source's owner flag"
```

### Task 6: Track and strip edits (H1, H6, M7, M10 play settings)

Same shape for every new command in Tasks 6–16: a registry entry (class as listed, params in registry style), the id in `TRANSLATED`, a `TABLE` entry, a `TARGETS` row for its required targets, the id in `vizdaw-app::translated_commands::IDS` (or the existing handler's explicit form routed through `translated_commands::explicit`), diff wording, a parity case in `co_producer_fixture::cases` (so "parity cases" in Tasks 6–16 means that file, and `crates/core-ffi/src/co_producer_fixture.rs` is touched by each), an ask test where the rule bites, and a `*_refuse_hostile_input` test.

**Files:**
- Modify: `crates/core-control/src/registry.rs`, `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/translate.rs`
- Create: `crates/core-ffi/src/translate/lanes.rs`
- Modify: `crates/core-model/src/diff.rs` (track parts), `crates/vizdaw-app/src/translated_commands.rs`
- Test: `crates/core-ffi/tests/co_producer_ask.rs`, `crates/core-ffi/tests/translate_lanes.rs` (new), `crates/vizdaw-gpui/tests/co_producer_parity.rs`, `crates/core-model/tests/diff.rs`

**Interfaces:**
- Commands (all `Change`):
  - `track.set_flags` (`seq`, `lane`, `mute` flag optional, `solo` flag optional; no `arm`) → `LaneCmd::SetFlags { mute, solo, arm: None }`; at least one of `mute`/`solo`.
  - `mixer.rename_strip` (`strip`, `name`) → `MixerCmd::RenameStrip`; the master is refused ("The master can't be renamed.").
  - `lane.set_destination` (`seq`, `lane`, `destination` int or `none`) → `LaneCmd::SetDest`; an audio track is refused ("Only a MIDI or instrument track has a MIDI destination.").
  - `lane.set_play_quantize` (`seq`, `lane`, `grid` choice off|1/4|1/8|1/16|1/32|1/8t|1/16t) → `LaneCmd::SetPlayQuantize`.
  - `lane.set_play_shift` (`seq`, `lane`, `ticks` −15360..=15360) → `LaneCmd::SetPlayShift`.
- Translators in `translate/lanes.rs`: `pub(crate) fn set_flags(..) -> ..`, `rename_strip`, `set_destination`, `set_play_quantize`, `set_play_shift`, each a `Translator`.
- Diff (track item parts): the lane solo part comes from Task 3 (consumed, not re-added); new here: `"MIDI destination <a> → <b>"`, `"play quantize off → 1/16"`, `"play shift 0 → 120 ticks"`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn soloing_any_track_asks_and_muting_an_own_track_does_not() {
    let p = preview(&s, flags(fx.seq, fx.own_midi, None, Some(true)));
    assert!(p.needs_yes);
    assert!(p.items.iter().any(|i| i.change == "soloed: other tracks are silent while it's on"));
    let p = preview(&s, flags(fx.seq, fx.own_midi, Some(true), None));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items[0].change, "muted");
}

#[test]
fn renaming_a_composers_strip_asks() { /* mixer.rename_strip fx.composers_strip */ }

#[test]
fn lane_edits_refuse_hostile_input() {
    // unknown seq/lane, an audio track for lane.set_destination, ticks out of range,
    // no mute and no solo: each Model, debug_document_json unchanged.
}
```

Parity cases for the five ids.

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p core-ffi --test co_producer_ask soloing renaming` and `cargo test -p core-ffi --test translate_lanes`
Expected: FAIL (unknown ids).

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer --test commands` then `cargo test -p core-ffi --test translate_lanes --test co_producer_ask` then `cargo test -p core-model --test diff` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): track flags, strip rename, MIDI destination and play settings"
```

### Task 7: Region edits (H2)

**Files:**
- Modify: `crates/core-control/src/registry.rs`, `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/translate.rs`
- Create: `crates/core-ffi/src/translate/regions.rs`
- Modify: `crates/core-model/src/diff.rs`, `crates/vizdaw-app/src/translated_commands.rs`
- Test: `crates/core-ffi/tests/translate_regions.rs` (new), `crates/core-ffi/tests/co_producer_ask.rs`, `crates/core-model/tests/diff.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs` (the fixture gains `own_audio_2: u64`, a second empty Co-Producer audio track)

**Interfaces:**
- Commands (`event` is the region's id; its track and sequence are found from it):
  - `region.set_gain` (`event`, `gain_db` text) → `AudioCmd::SetGain`
  - `region.rename` (`event`, `name`; empty clears) → `AudioCmd::SetName`
  - `region.move` (`event`, `tick`, optional `lane` in the same sequence) → `EventCmd::Move { delta, to_lane }`
  - `region.trim` (`event`, `start_frames`, `length_frames`, absolute in the media) → `AudioCmd::Trim { front_frames, back_frames }` as deltas
  - `region.split` (`event`, `tick`) → `AudioCmd::Split`
  - `region.delete` (`event`), class `Remove` → `EventCmd::Delete`
  - `region.set_fades` (`event`, optional `fade_in_ms`, optional `fade_out_ms`, at least one) → `AudioCmd::SetFades`, shapes kept
- A non-audio event is `Model` "`event` must be an audio region".
- Translators: `pub(crate) fn set_gain`, `rename`, `move_region`, `trim`, `split`, `delete`, `set_fades` in `translate/regions.rs`.
- Diff: a region's part on its track's item names it by its name, else its media's name: `region "Gtr" gain 0.0 dB → −3.0 dB`, `region "Gtr" renamed to "Lead"`, `region "Gtr" moved to 5.1.0`, `region "Gtr" trimmed`, `region "Gtr" fade in 0 ms → 10 ms`, `region "Gtr" split at 3.1.0`, `region "Gtr" deleted`. Counts stay ("1 region → 2 regions").

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn own_region_edits_need_no_yes_and_deleting_asks() {
    for plan in [gain(fx.own_region, "-3"), rename(fx.own_region, "Lead"), move_to(fx.own_region, 61_440),
                 trim(fx.own_region, 0, 2_400), split(fx.own_region, 30_720), fades(fx.own_region, 10, 0)] {
        let p = preview(&s, plan);
        assert!(!p.needs_yes, "{p:?}");
    }
    let p = preview(&s, delete(fx.own_region));
    assert!(p.needs_yes && p.items[0].composers_work);
}

#[test]
fn moving_an_own_region_onto_a_composers_track_asks() {
    let p = preview(&s, move_to_lane(fx.own_region, 0, fx.composers_audio));
    assert!(p.needs_yes, "{p:?}");
    // Accepted (pre-flight F8): a move onto another own track also asks,
    // since the region leaves its source track (`removes`); backlog item.
    assert!(preview(&s, move_to_lane(fx.own_region, 0, fx.own_audio_2)).needs_yes);
}

#[test]
fn any_region_edit_on_a_composers_track_asks() { /* each of the seven on fx.composers_region */ }

#[test]
fn region_edits_refuse_hostile_input() {
    // a note id, a missing id, a split outside the region, a trim past the media,
    // a lane of another sequence, gain_db "loud": Model, document unchanged.
}
```

Diff test `region_edits_are_track_parts` asserting the strings above.

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p core-ffi --test translate_regions` and `cargo test -p core-model --test diff region_edits_are_track_parts`
Expected: FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test translate_regions --test co_producer_ask --test regions` then `cargo test -p core-model --test diff` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): region edits by event"
```

### Task 8: MIDI writes (H3) and MIDI import onto a track

**Files:**
- Modify: `crates/core-control/src/registry.rs`, `crates/core-control/src/co_producer.rs` (move `file.import_midi` from `PENDING` to `TRANSLATED`), `crates/core-ffi/src/translate.rs`
- Create: `crates/core-ffi/src/translate/midi.rs`
- Modify: `crates/core-model/src/diff.rs` (`changed_notes` gains mute and channel; controller parts), `crates/vizdaw-app/src/translated_commands.rs`, `crates/vizdaw-app/src/interchange_commands.rs` (or wherever `file.import_midi` runs: its `lane` form through `translated_commands::explicit`)
- Test: `crates/core-ffi/tests/translate_midi.rs` (new), `crates/core-ffi/tests/co_producer_ask.rs`, `crates/core-control/tests/co_producer.rs`, `crates/core-model/tests/diff.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- Commands (on `seq`, `lane`; the active take; a MIDI or instrument track only):
  - `midi.write_notes` (`notes` = `tick:pitch:length:velocity;…`, at most 4096) → `EventCmd::Insert`; class `Change`.
  - `midi.delete_notes` (`start`, `end`, optional `pitches` = `60,62`), class `Remove` → `EventCmd::Delete` of the notes starting in `[start, end)`.
  - `midi.move_notes` (`start`, `end`, `ticks`, optional `semitones`, optional `pitches`) → `EventCmd::Nudge`.
  - `midi.set_notes` (`start`, `end`, optional `pitches`; optional `length`, `velocity`, `mute`, `channel` 1–16; at least one) → `SetDuration` / `SetVelocity` / `SetMute` / `SetGroupChannel` as given.
  - `midi.write_controller` (`kind` choice cc|bend|pressure|program, `number` 0–127 for cc, `points` = `tick:value;…`) → `Delete` of that kind's existing points in the points' tick span, then `Insert`.
  - `file.import_midi` with `lane` → the file's notes as `EventCmd::Insert` at `tick` (parse with the importer the app's `file.import_midi` uses).
- `pub(crate) fn parse_notes(id: &str, text: &str) -> Result<Vec<EventSpec>, VizError>` and `pub(crate) fn parse_points(id: &str, kind: &str, number: Option<u8>, text: &str) -> Result<Vec<EventSpec>, VizError>` in `translate/midi.rs`; `pub(crate) fn notes_in(doc, seq, lane, start, end, pitches) -> Result<Vec<EventId>, VizError>`.
- Diff: `changed_notes` names gain `"mute"` and `"channel"`; controller parts per kind: `"8 controller points added (CC 1)"` (spec's example), `"3 controller points removed (CC 1)"`, kinds shown `CC <n>`, `pitch bend`, `pressure`, `program`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn writing_controller_points_is_described() {
    let p = preview(&s, controller(fx.seq, fx.own_midi, "cc", Some(1), "0:10;1920:20;3840:30;5760:40;7680:50;9600:60;11520:70;13440:80"));
    assert_eq!(p.items[0].change, "8 controller points added (CC 1)");
    assert!(!p.needs_yes);
}

#[test]
fn replacing_controller_points_on_an_own_track_asks() { /* second write over the same span */ }

#[test]
fn note_writes_follow_the_ask_rule() {
    assert!(!preview(&s, write_notes(fx.seq, fx.own_midi, "0:60:3840:100")).needs_yes);
    assert!(!preview(&s, move_notes(fx.seq, fx.own_midi, 0, 61_440, 960)).needs_yes);
    assert!(!preview(&s, set_notes_velocity(fx.seq, fx.own_midi, 0, 61_440, 90)).needs_yes);
    assert!(preview(&s, delete_notes(fx.seq, fx.own_midi, 0, 61_440)).needs_yes);
    assert!(preview(&s, write_notes(fx.seq, fx.composers_midi, "0:60:3840:100")).needs_yes);
}

#[gpui::test]
fn note_moves_ignore_the_selection_between_preview_and_apply(cx: &mut TestAppContext) {
    // In co_producer_parity.rs: preview midi.move_notes on fx.own_midi
    // (range 0..61_440, ticks 960), select the notes of fx.composers_midi,
    // apply: only fx.own_midi's notes moved; the document is the preview's.
}

#[test]
fn an_empty_note_range_changes_nothing() {
    let p = preview(&s, delete_notes(fx.seq, fx.own_midi, 900_000, 900_001));
    assert!(p.items.is_empty() && !p.needs_yes, "{p:?}");
}

#[test]
fn midi_writes_refuse_hostile_input() {
    // "0:200:10:100" (pitch), "0:60:0:100" (length), "x", 4097 notes, an audio lane,
    // end before start, channel 17, cc number 128: Model, document unchanged.
}
```

In `crates/core-control/tests/co_producer.rs`: `co_producer_writes_notes_only_through_a_preview` — `command.run` of `midi.write_notes` is `NotAllowed` with "midi.write_notes changes your work: preview it with co_producer.preview and apply it with the composer's yes."; a plan of it without `lane` is `InvalidParams` naming `seq` and `lane`.

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p core-ffi --test translate_midi` and `cargo test -p core-control --test co_producer co_producer_writes_notes`
Expected: FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test translate_midi --test co_producer_ask --test notes --test events` then `cargo test -p core-model --test diff` then `cargo test -p vizdaw-gpui --test co_producer_parity --test import_midi`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): note and controller writes with approval"
```

### Task 9: Modify with explicit targets (H9)

**Files:**
- Modify: `crates/core-control/src/registry.rs`, `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/chores.rs` (`CHORE_IDS`, `note_modify`), `crates/core-ffi/src/translate.rs`, `crates/vizdaw-app/src/modify_commands.rs` (`MODIFY_COMMANDS`, `CHORES`), `crates/vizdaw-app/src/testing.rs` (fake labels)
- Test: `crates/core-ffi/tests/chores.rs`, `crates/core-ffi/tests/co_producer_ask.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- New chores (the note-target params of `modify.quantize_notes`: `seq`, `lanes`, optional `start`/`end`), all `Change`, built by `chores::command_for` into `Command::ModifyNotes`, run by `run_chore`:
  - `modify.move_notes` (`ticks`)
  - `modify.length_notes` (`op` choice set|add|scale|legato, `amount`)
  - `modify.humanize_notes` (`timing_ticks`, `velocity`, `seed`)
  - `modify.thin_notes` (optional `keep_every`, default 2)
- Extended: `modify.quantize_notes` gains optional `groove` (offsets text); `modify.velocity_notes` gains optional `release`, `limit`, `compress`. Map each onto the `core_model::modify::Modify` variant the Modify panel uses; where none exists, add the variant in `core-model/src/modify.rs` with a unit test.
- Ask: changes on own tracks free; `modify.thin_notes` removes notes, so it asks.

- [ ] **Step 1: Write the failing tests**

`modify_explicit_family_builds_the_right_commands` in `chores.rs` (one assert per new id/param on `command_for`), `modify_explicit_family_refuses_hostile_input` in `chores.rs` (unknown seq or lane, an audio lane, `op` "x", `keep_every` 0, `groove` "a,b", `limit` out of range: `Model`, document unchanged), `thinning_own_notes_asks` and `moving_own_notes_by_modify_needs_no_yes` in `co_producer_ask.rs`, parity cases for the four new ids.

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test -p core-ffi --test chores modify_explicit_family` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test chores --test co_producer_ask --test modify` then `cargo test -p core-model --test modify_notes` then `cargo test -p vizdaw-app --test modify_commands` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): explicit modify family"
```

### Task 10: Sequences (H4, L7)

**Files:**
- Modify: `crates/core-control/src/registry.rs`, `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/translate.rs`, `crates/core-ffi/src/templates.rs` (`same_tracks` reports its copies), `crates/vizdaw-app/src/translated_commands.rs`, `crates/vizdaw-app/src/sequences.rs` (adds run through the app's existing new/duplicate paths)
- Create: `crates/core-ffi/src/translate/sequences.rs`
- Modify: `crates/core-model/src/diff.rs` (`sequences`)
- Test: `crates/core-ffi/tests/translate_sequences.rs` (new), `crates/core-ffi/tests/co_producer_ask.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- Adds (class `Add`, run with `command.run`, not in the table): `sequence.new` (`name`, `template` choice empty|drum_kit|same_tracks, optional `from` seq for same_tracks) through `Session::new_sequence_from_template`; `sequence.duplicate` (`seq`). Copies keep owner flags (Task 5). `templates::build` makes `same_tracks` lanes with fresh `LaneCmd::Add`, not copies, so it pushes each (source lane, new lane) pair into the step's `Report.copied` (or passes them to `marks::settle`), and the new lanes take their source's `co_producer` flag (spec §12 C4).
- Table (`Change` unless noted): `sequence.rename` (`seq`, `name`) → `SequenceCmd::Rename`; `sequence.delete` (`seq`), `Remove` → `SequenceCmd::Delete { delete_references: true }`; `sequence.set_comment` (`seq`, `text`) → `SetComment`; `sequence.set_key_slot` (`seq`, `slot` int or `none`) → `SetKeyboardSlot`. Deleting the last sequence is refused ("A song keeps at least one sequence.").
- Diff: `Sequence 2, Verse` / `renamed to "Chorus"`, `deleted, with 3 references` (the references that go with it, spec H4), `comment changed`, `key slot none → 3`.
- Every sequence-level item asks (spec §12 C4).

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn sequence_items_always_ask() {
    for plan in [rename_seq(fx.seq, "Verse"), comment(fx.seq, "rough"), key_slot(fx.seq, Some(3))] {
        let p = preview(&s, plan);
        assert!(p.needs_yes && p.items.iter().all(|i| i.composers_work), "{p:?}");
    }
}

#[test]
fn deleting_a_sequence_lists_the_references_that_go() {
    // a second sequence referenced twice from fx.seq
    assert_eq!(p.items[0].change, "deleted, with 2 references");
}

#[test]
fn a_sequence_made_by_co_producer_is_still_asked_about() {
    // sequence.new via the session inside a request, then sequence.rename: needs_yes
}
```

Plus `sequence_commands_refuse_hostile_input`, `a_same_tracks_copy_of_the_composers_tracks_is_the_composers` (inside a request, `sequence.new` with `same_tracks` from `fx.seq`: the copies of the composer's lanes have `co_producer == false` and no suffix; the copy of `fx.own_midi` keeps `true`), and parity cases.

Changed test, by name: `crates/core-control/tests/co_producer.rs::every_add_is_classified` (Task 4's name) — `CLASSIFIED_ADDS` gains `sequence.duplicate` and `sequence.new`, kept sorted.

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test translate_sequences` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer --test commands` then `cargo test -p core-ffi --test translate_sequences --test co_producer_ask` then `cargo test -p core-model --test diff --test cmd_sequence` then `cargo test -p vizdaw-app --test sequences` then `cargo test -p vizdaw-gpui --test co_producer_parity --test sequences_pane`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): sequence commands"
```

### Task 11: Tempo, meter and markers (H5)

**Files:**
- Modify: `crates/core-control/src/registry.rs`, `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/chores.rs` (the four map edits and `marker.move` are chores, so `run_chore` and its labels serve them), `crates/core-ffi/src/translate.rs`, `crates/core-model/src/diff.rs` (`map_changes`, `markers`), `crates/vizdaw-app/src/modify_commands.rs` or the transport dispatch (route ids to `run_chore`), `crates/vizdaw-app/src/testing.rs`
- Test: `crates/core-ffi/tests/chores.rs`, `crates/core-model/tests/diff.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- `transport.set_tempo` (`seq`, `index`, optional `bpm` text, optional `tick`, optional `shape` as `automation.set_shape` spells it; at least one) → `SequenceCmd::SetTempo`; re-shapes a point without restating its bpm.
- `transport.set_meter` (`seq`, `index`, `meter` "3/4") → `SetMeter`.
- `transport.remove_tempo`, `transport.remove_meter` (`seq`, `index`), class `Remove`; index 0 is refused ("The first tempo can't be removed; change it with transport.set_tempo." / the same for meter).
- `marker.move` (`seq`, `index`, `tick`) → `SetMarkers`.
- Labels: "Change Tempo", "Change Meter", "Remove Tempo Change", "Remove Meter Change", "Move Marker".
- Diff (replaces "tempo map changed" for these cases): `tempo at 5.1.0 120 BPM → 96 BPM`, `tempo at 5.1.0 straight → s-curve`, `tempo change at 5.1.0 removed`, `meter at 9.1.0 4/4 → 3/4`, `meter change at 9.1.0 removed`; a moved marker says `moved to 9.1.0`.

- [ ] **Step 1: Write the failing tests** — `map_edits_build_from_the_song` (chores.rs, each id on `demo_song()`), `map_edits_refuse_hostile_input` (chores.rs: unknown seq, an index past the map, index 0 removals, `bpm` "fast", `meter` "3/0", no field given to `transport.set_tempo`: `Model`, document unchanged), `the_diff_names_each_map_edit` (diff.rs, the strings above), parity cases.

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test chores map_edits` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test chores --test co_producer` then `cargo test -p core-model --test diff --test tempo` then `cargo test -p vizdaw-app --test transport_commands` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS. The existing `the_diff_names_tempo_and_meter_changes` keeps passing (insert wording unchanged).

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): tempo, meter and marker edits"
```

### Task 12: Drum rows and takes (cluster A, M8, M10 row rename)

**Files:**
- Modify: `crates/core-control/src/registry.rs` (target params), `crates/core-control/src/co_producer.rs` (move the six ids from `PENDING` to `TRANSLATED`; `TARGETS` rows), `crates/core-ffi/src/translate.rs`, `crates/vizdaw-app/src/commands.rs` (`run_drum` explicit form), `crates/vizdaw-app/src/take_commands.rs` (explicit form), `crates/vizdaw-app/src/translated_commands.rs`
- Create: `crates/core-ffi/src/translate/content.rs`
- Modify: `crates/core-model/src/diff.rs`
- Test: `crates/core-ffi/tests/translate_content.rs` (new), `crates/core-ffi/tests/co_producer_ask.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`, `crates/vizdaw-app/tests/drum_commands.rs`, `crates/vizdaw-app/tests/take_commands.rs`

**Interfaces:**
- `drum.add_row`, `drum.split_row`, `drum.remove_row` gain optional `seq`, `lane` and (`split_row`, `remove_row`) `row`; `drum.add_row` gains optional `name`, `pitch`. The menu form (no targets) is unchanged; Co-Producer must name them (`TARGETS`). Model: `DrumCmd::AddRow`, `SplitRowToLane`, `RemoveRow` (`Remove`).
- New `drum.rename_row` (`seq`, `lane`, `row`, `name`) → `DrumCmd::RenameRow`.
- `track.choose_take`, `track.rename_take`, `track.delete_take` already take `seq`, `lane`, `take`: Co-Producer must name all three. Model: `LaneCmd::SetActiveTake`, `RenameTake`, `RemoveTake` (`Remove`).
- Diff (track parts): `drum row "Kick" added`, `drum row "Kick" renamed to "Kick 2"`, `drum row "Kick" moved to its own track`, `drum row "Kick" removed`, `take "Take 2" chosen`, `take "Take 2" renamed to "Best"`, `take "Take 2" deleted, with 4 notes`.
- Ask: row and take removal ask on own tracks (`removes` already sees a gone row or take). Accepted (pre-flight F8): `drum.split_row` on an own track also asks, because the row leaves the drum track; `own_rows_and_takes_change_freely_and_removals_ask` asserts `needs_yes` for it in one line. Backlog item.

- [ ] **Step 1: Write the failing tests** — `own_rows_and_takes_change_freely_and_removals_ask` (ask), `content_commands_refuse_hostile_input`, parity cases (the fixture gains `own_drum: u64` with two rows and `own_takes: u64` with two takes).

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test translate_content` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test translate_content --test co_producer_ask --test drum --test takes` then `cargo test -p vizdaw-app --test drum_commands --test take_commands` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): drum rows and takes"
```

### Task 13: Lane inputs and destinations (cluster A, H10)

**Files:**
- Modify: `crates/core-control/src/co_producer.rs` (ten ids from `PENDING` to `TRANSLATED`; `TARGETS`), `crates/core-ffi/src/translate.rs`, `crates/vizdaw-app/src/lane_inputs.rs`, `crates/vizdaw-app/src/destination_commands.rs` (explicit forms)
- Create: `crates/core-ffi/src/translate/routing.rs`
- Modify: `crates/core-model/src/diff.rs`
- Test: `crates/core-ffi/tests/translate_routing.rs` (new), `crates/core-ffi/tests/co_producer_ask.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- Lane (`seq`, `lane` required on the socket): `lane.set_input` → `LaneCmd::SetInput`; `lane.set_monitor` → `SetMonitor`; `lane.set_input_fx` → `SetInputFx`; `lane.set_mpe` → `SetMpe`; `lane.track_synth` → `TrackSynth`. Each translator reads the params the registry already defines for it and builds the command its present handler builds.
- Destinations (`dest` required): `destination.set_return_latency` → `RoutingCmd::SetReturnLatency`; `destination.set_midi_mix` → `SetMidiMix`; `destination.set_mpe` → `RoutingCmd::SetMpe`; `destination.edit_midi` → `EditDestination`; `destination.add_midi` → `AddDestination` (class stays `Change` in the registry; the predicted id from `doc.counters().dest`).
- Diff: track parts `input In 1 → In 2`, `monitor off → input`, `input effects changed`, `MPE on`/`MPE off`, `tracks its synth`; destination items thing `Destination "<name>"`, changes `return latency 0 ms → 12 ms`, `MIDI mix volume 100 → 90` (with pan and mute the same way), `MPE changed`, `added`, `edited`.
- Ask: destinations are song-wide (always ask); lane settings follow the track's owner.

- [ ] **Step 1: Write the failing tests** — `destination_edits_always_ask`, `own_lane_input_settings_need_no_yes`, `routing_commands_refuse_hostile_input`, parity cases.

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test translate_routing` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test translate_routing --test co_producer_ask --test input --test mpe --test input_fx` then `cargo test -p vizdaw-app --test lane_inputs --test destination_commands --test track_routing_mpe` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): lane inputs and destinations"
```

### Task 14: Region fades, crossfades and references (cluster A, M11)

**Files:**
- Modify: `crates/core-control/src/registry.rs`, `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/translate.rs`, `crates/core-ffi/src/translate/regions.rs`, `crates/vizdaw-app/src/region_commands.rs`, `crates/vizdaw-app/src/references.rs` (explicit forms), `crates/vizdaw-app/src/translated_commands.rs`
- Create: `crates/core-ffi/src/translate/references.rs`
- Modify: `crates/core-model/src/diff.rs`, `crates/core-model/src/command/reference.rs` (`FromRange`)
- Test: `crates/core-model/tests/cmd_reference.rs` (`from_range_equals_from_selection_over_the_same_notes`, and the document's selection is unchanged), `crates/core-ffi/tests/translate_references.rs` (new), `crates/core-ffi/tests/translate_regions.rs`, `crates/core-ffi/tests/co_producer_ask.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- `region.remove_fades` gains optional `events` (id list), `Remove` → `AudioCmd::RemoveFades`; `region.crossfade` gains optional `event` → `AudioCmd::Crossfade`; `region.remove_crossfade` gains optional `event`, `Remove` → `RemoveCrossfade`. Co-Producer must name them.
- `sequence.make_reference` gains optional `seq`, `lanes`, `start`, `end` → new `ReferenceCmd::FromRange { seq, lanes: Vec<LaneId>, range: (Tick, Tick), per_lane, round_to_bars, loop_count }`, which shares `FromSelection`'s body (the body takes lanes and range as arguments; `FromSelection` reads them from the selection and calls it). No selection-setting step is emitted; the composer's selection is neither read nor changed.
- New: `sequence.set_reference` (`event`, optional `length`, `loop_count`, `transpose`) → `ReferenceCmd::SetParams`; `sequence.make_private_copy` (`event`) → `MakePrivateCopy` (copies keep owner flags, Task 5); `sequence.flatten` (`event`) → `Flatten`; `sequence.re_point` (`event`, `target`) → `RePoint`.
- Diff (track parts): `fades removed from region "Gtr"`, `crossfade on region "Gtr" 10 ms equal power`, `crossfade removed from region "Gtr"`, `reference to "Verse" re-pointed to "Chorus"`, `reference to "Verse" made a private copy`, `reference to "Verse" flattened`, `reference to "Verse" changed (length, loop, transpose)` naming only what changed.

- [ ] **Step 1: Write the failing tests** — `reference_edits_follow_the_track_owner` (with one assertion, pre-flight F8: `sequence.flatten` of `own_reference` and `sequence.make_reference` over `fx.own_midi` ask, since content leaves the own track; backlog item), `removing_own_fades_needs_no_yes` (fades are not content), `references_refuse_hostile_input` (a region id where a reference is wanted, a target that would loop), parity cases (fixture gains `own_reference: u64`, `composers_reference: u64`, `second_seq: u64`).

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test translate_references` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test translate_references --test translate_regions --test co_producer_ask --test crossfades` then `cargo test -p core-model --test diff --test cmd_reference` then `cargo test -p vizdaw-app --test references --test region_commands` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): fades, crossfades and references by id"
```

### Task 15: Media and song-wide settings (M3, M6, L1 click, cluster A media.rename)

**Files:**
- Modify: `crates/core-control/src/registry.rs`, `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/translate.rs`, `crates/vizdaw-app/src/media_pool.rs` (explicit forms), `crates/vizdaw-app/src/translated_commands.rs`
- Create: `crates/core-ffi/src/translate/song.rs`
- Modify: `crates/core-model/src/diff.rs`
- Test: `crates/core-ffi/tests/translate_song.rs` (new), `crates/core-ffi/tests/co_producer_ask.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- `media.rename` (`media`, `name`; Co-Producer must name `media`) → `MediaCmd::Rename`.
- New `media.remove` (`media`), `Remove` → `MediaCmd::Remove` with the regions that use it deleted first (`EventCmd::Delete`).
- New `file.set_song_info` (the 13 optional text fields of `SettingsCmd::SetInfo`, at least one) → `SettingsCmd::SetInfo`.
- New `transport.set_click` (optional `on`, `level_db` text −60..0, `mode` choice play_and_record|record_only; at least one) → `SettingsCmd::SetClick` (the session's click module keeps sending it to the engine after the step).
- Diff: `Media "a.caf"` / `renamed to "Lead"`, `removed, with 2 regions`; `The song` / `song info changed (title, artist)`; `The song` / `click on → off, level −12.0 dB → −6.0 dB, mode play and record → record only`, naming only what changed.
- All of these are song-wide: they always ask.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn removing_media_used_on_own_tracks_asks() {
    let p = preview(&s, media_remove(fx.own_media));
    assert!(p.needs_yes);
    assert!(p.items.iter().any(|i| i.change == "removed, with 1 region"), "{p:?}");
}
```

Plus `song_wide_settings_always_ask`, `song_commands_refuse_hostile_input` (a missing media id, level_db "-90", no field given), parity cases (fixture gains `own_media: u64`, the media only `own_region` uses).

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test translate_song` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test translate_song --test co_producer_ask --test media_pool --test click` then `cargo test -p core-model --test diff --test song_info` then `cargo test -p vizdaw-app --test media_pool` then `cargo test -p vizdaw-gpui --test co_producer_parity`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): media, song info and click"
```

### Task 16: Mixer extras (H7, M9, automation.set_mode)

**Files:**
- Modify: `crates/core-control/src/registry.rs` (`MIXER_IDS` gains the new ids), `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/mixer_chores.rs` (`commands_for`), `crates/core-ffi/src/translate.rs`, `crates/vizdaw-app/src/mixer/commands.rs`, `crates/core-model/src/diff.rs` (sidechain part, if `sidechain_name` is not yet listed)
- Test: `crates/core-ffi/tests/mixer_chores.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- `mixer.set_sidechain` (`slot`, `source` strip id or `none`) → `MixerCmd::SetSidechain`; a slot whose plug-in has no sidechain input is refused ("That plug-in has no sidechain input.").
- `mixer.set_eq` accepts `plugin` = `none`: removes the strip's EQ (`MixerCmd::SetEq` with none).
- New `mixer.replace_insert` (`slot`, `plugin`) → remove and add at the same position (`RemoveInsert` + `AddInsert` at the slot's index, the new instance id predicted from `doc.counters()`).
- `automation.set_mode` (from `PENDING`; `strips` ids or `all`, `mode`) → `MixerCmd::SetAutomationMode` per strip; the strip items decide (`all` touches the composer's strips, so it asks).
- These run through `run_mixer`, so `MIXER_IDS` and `commands_for` own them; the table entries point at `mixer_chores::commands_for` with `arm_eq: true`.

- [ ] **Step 1: Write the failing tests** — `sidechain_eq_removal_and_replace_build_and_preview` (in `mixer_chores.rs`: commands, items, ask on composer's strip vs own bus), `mixer_extras_refuse_hostile_input` (in `mixer_chores.rs`: unknown slot or strip, a slot whose plug-in has no sidechain input, a sidechain from the strip itself, `mode` "x", `plugin` unknown: `Model`, document unchanged), `automation_mode_on_own_strips_needs_no_yes`, parity cases. `MIXER_IDS.len()` in `mixer_commands_have_their_class` rises by the new ids (ledger rule).

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test mixer_chores sidechain_eq_removal` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer` then `cargo test -p core-ffi --test mixer_chores --test automation` then `cargo test -p vizdaw-app --test mixer_commands --test mixer_slots` then `cargo test -p vizdaw-gpui --test co_producer_parity --test mixer_slots`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-model -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): sidechain, EQ removal, replace insert, automation mode"
```

### Task 17: Own branches (spec §12 C1), layout branches, and the end of `PENDING`

**Files:**
- Modify: `crates/core-control/src/registry.rs` (new `plugins.set_enabled`, `transport.set_overdub`, `transport.set_punch`, `locator.set`, `locator.clear`; `region.normalize` gains optional `events`; `media.convert`/`media.relink` targets), `crates/core-control/src/co_producer.rs` (`OWN_BRANCHES`; delete `PENDING`)
- Create: `crates/core-ffi/src/co_producer_branches.rs`
- Modify: `crates/core-ffi/src/co_producer.rs` (`preview_items` dispatches `OWN_BRANCHES` to the branches module), `crates/vizdaw-app/src/commands.rs` (`run_locator` explicit forms; overdub and punch through `TransportMarks`), `crates/vizdaw-app/src/plugin_manager.rs` (`plugins.set_enabled`, reinitialising as the Plugin Manager's toggle does), `crates/vizdaw-app/src/surface_commands.rs`
- Test: `crates/core-ffi/tests/co_producer_branches.rs` (new), `crates/core-control/tests/co_producer.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`, `crates/vizdaw-app/tests/transport_commands.rs`

**Interfaces:**
- `OWN_BRANCHES` = `edit.undo`, `edit.redo`, `file.save`, then the C1 list `media.convert`, `media.relink`, `file.project_settings`, `region.normalize`, `plugins.set_enabled`, `surface.add`, `surface.remove`, `surface.unlearn`, then the layout branches `transport.set_overdub`, `transport.set_punch`, `locator.set`, `locator.clear` (locators, punch and overdub are the window layout's `TransportMarks`, not the document, so no model translator exists for them).
- `pub fn branch_items(doc: &Document, package: Option<&Path>, p: &Planned) -> Result<Vec<ChangeItemRow>, VizError>` in `co_producer_branches`: describes the outcome without running it; every row `composers_work: true`. Words: `Media "a.caf"` / `converted to the project's format (new files beside the originals)`; `Media "a.caf"` / `relinked to <file name>`; `The song` / `project format 48 kHz 24-bit → 44.1 kHz 24-bit`; `Region "Gtr"` / `normalized to −1.0 dB`; `Plug-in "<name>"` / `turned off in every open song` (or `turned on …`); `Surface "<name>"` / `added`, `removed`, `control <n> unlearned`; `The song` / `overdub on`, `punch range set to 5.1.0 to 9.1.0`, `locator 3 set to 5.1.0`, `locator 3 cleared`.
- `media.convert`: confirm in the test that it writes only new files and replaces none (`converting_overwrites_nothing`); if it can replace a file, move it to `EXCLUDED` with that reason instead.
- New registry commands, class `Change`: `plugins.set_enabled` (`plugin`, `on`), `transport.set_overdub` (`on`), `transport.set_punch` (`start`, `end`), `locator.set` (`index` 0–9, `tick`), `locator.clear` (`index` 0–9).
- The parity test skips exactly `OWN_BRANCHES`; `the_parity_cases_cover_the_table` already compares against `TRANSLATED` only.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn branches_describe_and_always_ask() {
    for plan in [plugins_off("plug-in A"), locator_set(3, 61_440), punch(61_440, 122_880), normalize(&[fx.own_region], "-1")] {
        let p = preview(&s, plan);
        assert!(p.needs_yes && p.items.iter().all(|i| i.composers_work), "{p:?}");
        assert_eq!(s.debug_document_json(), before, "a branch runs nothing");
    }
}
```

In `crates/core-control/tests/co_producer.rs`: `nothing_is_pending` — `the coverage test` from Task 1 rewritten without `PENDING`, and `registry::find` of each `OWN_BRANCHES` id is `Some`.

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test co_producer_branches` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test co_producer --test commands` then `cargo test -p core-ffi --test co_producer_branches --test co_producer --test surfaces --test plugins` then `cargo test -p vizdaw-app --test transport_commands --test surface_commands --test plugin_manager` then `cargo test -p vizdaw-gpui --test co_producer_parity --test co_producer_channel`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): own and layout branches; every change command reachable"
```

### Task 18: Read-backs: regions, the document and the project (H2, H5, M3, M4, M11)

**Files:**
- Modify: `crates/core-control/src/request.rs` (`StateTarget::Regions`; `state.get` takes `seq` and optional `lane` with that target only), `crates/core-ffi/src/control.rs` (`StateTargetRow`, `ControlResult::Regions`, `result_json`; document and project JSON), `crates/vizdaw-gpui/src/control.rs` (the handler), `crates/vizdaw-mcp/src/tools.rs` (`STATE_TARGETS` gains `"regions"`)
- Create: `crates/core-ffi/src/regions_read.rs` (`pub fn regions_of(doc: &Document, seq: u64, lane: Option<u64>) -> Result<Vec<RegionReadRow>, VizError>`)
- Test: `crates/core-control/tests/commands.rs`, `crates/core-ffi/tests/control.rs`, `crates/vizdaw-gpui/tests/control.rs`

**Interfaces:**
- `StateTarget::Regions { seq: u64, lane: Option<u64> }` (the enum stops being `Copy` if it is; fix the uses).
- `pub struct RegionReadRow { pub event: u64, pub lane: u64, pub name: String, pub media: Option<u64>, pub tick: i64, pub length: u64, pub source_offset: u64, pub gain_db: f64, pub fade_in_ms: f64, pub fade_out_ms: f64, pub fade_in_shape: String, pub fade_out_shape: String, pub reference: Option<ReferenceReadRow> }` and `pub struct ReferenceReadRow { pub target: u64, pub target_name: String, pub length: Option<i64>, pub loop_count: String, pub transpose: i8 }` (uniffi records).
- `state.get document`, per sequence: `tempo` `[{tick, bpm, shape}]`, `meter` `[{tick, meter}]` (`"4/4"`), `comment`, `key_slot` (int or null); per lane: `play_quantize`, `play_shift`. The punch range, overdub and locators are not added here: they are one per document (the layout's `TransportMarks`), already read back as `state.get editor` → `marks` (`EditorStateRow.marks`), and core-ffi has no layout. Spec §7 M4's "per sequence punch range and locators" is met by that existing read-back (pre-flight F9).
- `state.get project` gains `song_info` (the 13 fields, empty strings when unset).

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn state_get_regions_takes_seq_and_lane() {
    let c = validate(&raw("state.get", json!({"target": "regions", "seq": 1, "lane": 2}))).unwrap();
    assert_eq!(c, Command::StateGet { target: StateTarget::Regions { seq: 1, lane: Some(2) }, window: None });
    assert!(validate(&raw("state.get", json!({"target": "mixer", "seq": 1}))).is_err());
}
```

`regions_json_has_every_field` (core-ffi control.rs: one audio region and one reference, every key present), `document_json_has_maps_and_play_settings` (and no `punch`, `overdub` or `locators` key), `project_json_has_song_info`, and a gpui `state_get_regions_answers` through the channel.

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-control --test commands state_get_regions` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test commands --test protocol --test co_producer` then `cargo test -p core-ffi --test control` then `cargo test -p vizdaw-gpui --test control` then `cargo test -p vizdaw-mcp --test server`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-ffi -p vizdaw-gpui -p vizdaw-mcp --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): regions, maps, play settings and song info read-backs"
```

### Task 19: Read-backs: notes and controllers, strips and slots, plug-ins, media users, selection and sequence show (H3, H7, H8, M1, M2, M5, M6)

**Files:**
- Modify: `crates/core-control/src/request.rs` (`CoProducerMidiNotes` gains `kinds`), `crates/core-control/src/registry.rs` (new reads `selection.set`, `sequence.show`, `media.users`, `plugins.rescan`), `crates/core-control/src/co_producer.rs` (`effective_class`: `plugins.rescan` → `Read`, registry class left as it is, per spec §12 C5)
- Modify: `crates/core-ffi/src/creative.rs` (`notes_of`), `crates/core-ffi/src/control.rs` (`slot_json`, `strip_json`, `result_json`), `crates/core-ffi/src/mixer_chores.rs` (`CoProducerPluginsRow` rows), `crates/vizdaw-app/src/commands.rs` and `crates/vizdaw-app/src/view.rs` (the new reads), `crates/vizdaw-mcp/src/lib.rs` (`show_mixer`), `crates/vizdaw-mcp/src/tools.rs` (`read_midi_notes` `kinds`)
- Test: `crates/core-ffi/tests/creative.rs`, `crates/core-ffi/tests/control.rs`, `crates/core-ffi/tests/mixer_chores.rs`, `crates/vizdaw-app/tests/co_producer_commands.rs`, `crates/vizdaw-mcp/tests/server.rs`

**Interfaces:**
- `co_producer.midi_notes` gains `kinds` (comma list of notes|cc|bend|pressure|program; default notes). `NoteRow` gains `channel: u8` (1–16), `mute: bool`, `per_note: Vec<PerNoteRow>`; `CoProducerNotesRow` gains `controllers: Vec<ControllerRow { tick: u64, kind: String, number: Option<u8>, value: u32, channel: u8 }>`. Both counted against `MAX_READ`.
- `slot_json` gains `sidechain` (strip id or null) and `has_sidechain_input` (bool).
- `strip_json` and `show_mixer` gain `instrument` (the slot JSON of the strip's instrument, as `slot_json`, or null), `free_outputs` (int), `solo_muted` (bool).
- `co_producer.plugins` rows gain `status` (`"ok"`, `"failed"`, `"not scanned"`) and `blocklisted` (bool).
- Reads, registry class `Read` except `plugins.rescan`: `selection.set` (`seq`, optional `lanes`, `start`, `end`, `events`; not an undo step, no Co-Producer change depends on it); `sequence.show` (`seq`); `media.users` (`media`) answers `{"regions": [{event, seq, lane, name}]}`; `plugins.rescan` (`scope` all|new; registry class left at the default `Refused`, `Read` for Co-Producer through `effective_class`, spec §12 C5).

- [ ] **Step 1: Write the failing tests** — `midi_notes_reads_kinds_channel_mute_and_per_note`, `slot_and_strip_json_have_the_new_fields`, `plugin_rows_have_status_and_blocklisted`, `the_new_reads_change_nothing` (each read leaves `debug_document_json` and the undo stack unchanged), `show_mixer_has_instrument_free_outputs_and_solo_muted` in `server.rs`.

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p core-ffi --test creative midi_notes_reads_kinds` → FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run**

Run: `cargo test -p core-control --test commands --test co_producer` then `cargo test -p core-ffi --test creative --test control --test mixer_chores --test selection` then `cargo test -p vizdaw-app --test co_producer_commands --test view_commands` then `cargo test -p vizdaw-mcp --test server` then `cargo test -p vizdaw-gpui --test control`
Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-ffi -p vizdaw-app -p vizdaw-gpui -p vizdaw-mcp --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): note, mixer, plug-in, media and selection read-backs"
```

### Task 20: Sheet wording sweep

**Files:**
- Modify: `crates/core-model/src/diff.rs` (only where the sweep finds a gap)
- Test: `crates/core-ffi/tests/co_producer_wording.rs` (new)

**Interfaces:**
- Consumes: `co_producer_fixture::{build, cases}` (Task 2); no plan is rebuilt here.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn every_table_entry_says_what_it_does() {
    for (id, plan) in co_producer_fixture::cases(&fx) {
        let p = s.co_producer_preview(plan).unwrap();
        assert!(!p.items.is_empty(), "{id}");
        for i in &p.items {
            assert_ne!(i.change, "other changes", "{id}");
            assert!(!i.thing.contains("ID") && !i.change.contains("ID"), "{id}: {i:?}");
        }
        s.co_producer_forget(p.token);
    }
}

#[test]
fn new_names_show_safely() {
    // region.rename, mixer.rename_strip, track.rename_take, sequence.rename, media.rename
    // with "a\u{7}b" and "x".repeat(500): the item shows shown_name's form (no control
    // character, at most 60 characters with "…").
}
```

- [ ] **Step 2: Run them** — `cargo test -p core-ffi --test co_producer_wording`. Expected: FAIL wherever a diff part is missing.

- [ ] **Step 3: Add the missing diff parts in `diff.rs`, in the existing style**

- [ ] **Step 4: Run** — `cargo test -p core-ffi --test co_producer_wording --test co_producer_ask` then `cargo test -p core-model --test diff`. Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-model -p core-ffi --all-targets -- -D warnings
git add crates
git commit -m "test(co-producer): every preview says what it does"
```

### Task 21: Track mark, header and strip: the edge, the label and its explanation (spec §8 A, D)

**Files:**
- Modify: `crates/vizdaw-gpui/src/co_producer_badge.rs` (becomes the label), `crates/vizdaw-gpui/src/track_headers.rs` (~1180–1205: edge and label), `crates/vizdaw-gpui/src/mixer_view.rs` (~3040–3050 and the strip body: edge and label), `crates/vizdaw-gpui/src/vca_strip.rs` (a VCA's `co_producer`)
- Test: `crates/vizdaw-gpui/tests/co_producer_badge.rs`

**Interfaces:**
- In `co_producer_badge`:

```rust
/// The label's text on its pill.
pub const PILL_TEXT: &str = "Co-Producer";
/// The first line of its explanation, and its name.
pub const LABEL: &str = "Made by Co-Producer";
/// The second line.
pub const EXPLANATION: &str = "Co-Producer can edit this track without asking; it asks before deleting anything. Choose Make Mine to take it over.";
/// The accent edge down the left of a header or strip, in points.
pub const EDGE_WIDTH: f32 = 4.0;
/// What the edge is recorded as.
pub const EDGE_LABEL: &str = "Co-Producer edge";
```

  - `pub fn spoken() -> String` = `format!("{LABEL}. {EXPLANATION}")`: the label's screen-reader name.
  - `pub fn label(scope: &mut RegistryScope) -> AnyElement`: the `AppIcon::CoProducerBadge` icon plus `PILL_TEXT` on an accent-filled pill (`strip_palette::tokens().accent`, text `on_accent`); tooltip `format!("{LABEL}\n{EXPLANATION}")` through `sheet_host::with_help`; recorded as role `"image"`, label `spoken()`, value the tooltip text.
  - `pub fn edge(scope: &mut RegistryScope) -> AnyElement`: an `EDGE_WIDTH`-wide accent bar, full height, recorded as role `"image"`, label `EDGE_LABEL`.
  - `badge` and `SIDE` are removed; the strip's colour bar keeps the strip's own colour (`strip_palette::Bar::of` unchanged).

- [ ] **Step 1: Write the failing tests**

```rust
#[gpui::test]
fn a_co_producer_track_shows_the_edge_and_the_label(cx: &mut TestAppContext) {
    let mut w = setup(cx, takes_fake());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    let groove = w.row("Groove");
    let edge = w.only("image", EDGE_LABEL);
    assert!(edge.path.starts_with(&groove.path));
    assert_eq!(f32::from(edge.bounds.size.width), EDGE_WIDTH);
    assert_eq!(edge.bounds.left(), groove.bounds.left());
    let label = w.only("image", &spoken());
    assert_eq!(label.value.as_deref(), Some("Made by Co-Producer\nCo-Producer can edit this track without asking; it asks before deleting anything. Choose Make Mine to take it over."));
}

#[gpui::test]
fn a_co_producer_strip_has_the_edge_and_label_and_keeps_its_colour(cx: &mut TestAppContext) { /* coloured strip: Bar::Swatch stays */ }

#[gpui::test]
fn a_composers_track_has_no_mark(cx: &mut TestAppContext) { /* no EDGE_LABEL, no spoken() */ }

#[gpui::test]
fn make_mine_removes_the_mark(cx: &mut TestAppContext) { /* as make_mine_takes_the_badge_away */ }
```

Changed tests, by name (spec §8 replaces the badge): in `crates/vizdaw-gpui/tests/co_producer_badge.rs`, `a_co_producer_track_shows_the_badge` (its `SIDE` × `SIDE` bounds assertion) becomes `a_co_producer_track_shows_the_edge_and_the_label`; `a_co_producer_strip_shows_the_badge`, `make_mine_takes_the_badge_away`, `the_badge_draws_in_every_theme`, `the_badge_draws_the_icon` and the helper `holds_its_icon` find the label by `spoken()` instead of `LABEL` (the `SIDE` import goes), and `holds_its_icon` checks the icon inside the pill.

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p vizdaw-gpui --test co_producer_badge` → FAIL.

- [ ] **Step 3: Implement as listed** (all colours from the theme's accent token)

- [ ] **Step 4: Run** — `cargo test -p vizdaw-gpui --test co_producer_badge --test tracks --test mixer --test mixer_vca --test icons` then `cargo test -p core-control --test names`. Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p vizdaw-gpui --all-targets -- -D warnings
git add crates/vizdaw-gpui
git commit -m "feat(gpui): Co-Producer edge and label on headers and strips"
```

### Task 22: Track mark, the row wash (spec §8 C1)

**Files:**
- Create: `crates/vizdaw-gpui/src/co_producer_mark.rs` (`pub mod co_producer_mark;` in `lib.rs`)
- Modify: `crates/vizdaw-gpui/src/arrangement.rs` (row loop near the blocks, ~2320–2360; automation lanes ~2365; `colors` module ~144), `crates/vizdaw-gpui/src/track_headers.rs` (header wash; automation lane headers get only the edge)
- Test: `crates/vizdaw-gpui/tests/co_producer_badge.rs`, `crates/vizdaw-gpui/tests/arrangement.rs`

**Interfaces:**
- `pub enum MarkRow { Track, AutomationLane }`
- `pub struct MarkRects { pub edge: Rect, pub wash: Option<Rect>, pub lines: Vec<Rect> }`
- `pub fn mark_rects(row: Rect, kind: MarkRow) -> MarkRects`: `Track` gives the `EDGE_WIDTH` edge at the row's left, the wash over the whole row, and two 1-point lines (`pub const WASH_LINE: f32 = 1.0;`) along its top and bottom; `AutomationLane` gives the edge only.
- `pub fn wash_alpha(theme: &str) -> f32`: per theme id (`classic-light`, `studio-dark`, `flat`, `console`, `symbiotic`, `eg13`), each at most `0.12`; flat colour, no texture.
- `pub const WASH_LABEL: &str = "Co-Producer wash";` The arrangement paints the wash and lines before the row's blocks, and records the wash and edge through its `recorder` (role `"image"`, labels `WASH_LABEL` and `co_producer_badge::EDGE_LABEL`) before the blocks' buttons.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_track_row_gets_edge_wash_and_lines_and_a_lane_only_the_edge() {
    let row = Rect { x: 0., y: 40., width: 800., height: 60. };
    let t = mark_rects(row, MarkRow::Track);
    assert_eq!(t.edge, Rect { x: 0., y: 40., width: EDGE_WIDTH, height: 60. });
    assert_eq!(t.wash, Some(row));
    assert_eq!(t.lines, vec![Rect { x: 0., y: 40., width: 800., height: 1. }, Rect { x: 0., y: 99., width: 800., height: 1. }]);
    let l = mark_rects(row, MarkRow::AutomationLane);
    assert!(l.wash.is_none() && l.lines.is_empty());
}

#[test]
fn the_wash_is_faint_in_every_theme() {
    for id in ["classic-light", "studio-dark", "flat", "console", "symbiotic", "eg13"] {
        let a = wash_alpha(id);
        assert!(a > 0.0 && a <= 0.12, "{id}: {a}");
    }
}

#[gpui::test]
fn a_co_producer_lane_paints_the_wash_under_its_blocks(cx: &mut TestAppContext) {
    // the wash element is recorded, covers the row, and precedes the row's block buttons;
    // its automation lane records the edge and no wash; a composer's lane records neither;
    // after Make Mine both are gone.
}
```

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p vizdaw-gpui --test arrangement a_track_row_gets` → FAIL.

- [ ] **Step 3: Implement as listed** (the hatching stays offline media's only texture)

- [ ] **Step 4: Run** — `cargo test -p vizdaw-gpui --test arrangement --test arrange_lanes --test co_producer_badge --test tracks`. Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p vizdaw-gpui --all-targets -- -D warnings
git add crates/vizdaw-gpui
git commit -m "feat(gpui): Co-Producer row wash"
```

### Task 23: Co-Producer's words, recipes and the manual checks

**Files:**
- Modify: `crates/vizdaw-mcp/src/tools.rs` (`INSTRUCTIONS`, the `read_midi_notes` description, the B2 comment near line 2147), `crates/vizdaw-mcp/src/recipes.rs` (any "writes no notes" line), `crates/vizdaw-app/src/creative.rs` (module doc), `docs/testing/manual-checks.md`
- Test: `crates/vizdaw-mcp/tests/server.rs`

**Interfaces:**
- New words (replace the B2 sentence everywhere it appears):
  - In `INSTRUCTIONS` and `CREATIVE_INSTRUCTIONS`, replace "Co-Producer writes no notes: for an arpeggio, a reharmonisation or a variation, read the notes with read_midi_notes and describe the idea in chat." with "Co-Producer can write, move and delete notes and controllers through the change tool: read them first with read_midi_notes, and expect the composer's yes before anything on their tracks changes or anything is deleted."
  - The `read_midi_notes` description: "Read a track's notes, and with kinds its controllers, as start:pitch:length:velocity, in ticks at 15360 per quarter note. Changes nothing."
  - The starter description's "It writes no notes or beats." stays (the starter still writes none).
  - `INSTRUCTIONS` gains one sentence: "The punch range, overdub and locators are read with state.get editor (marks)."
- Manual checks rows (next free numbers in the table's style, status `open`): the mark in two themes (classic-light, studio-dark: edge, label, wash under the blocks, a lane only edged, hover text, Make Mine removes it); one approval sheet each for regions (gain, move, delete), notes (write, move, delete on an own track; a write on the composer's track), and sequences (rename, delete with references).

- [ ] **Step 1: Update the expectations, by name** — in `crates/vizdaw-mcp/tests/server.rs`: the `INSTRUCTIONS` (line ~147), `NOTES_DESCRIPTION` (~2815) and `CREATIVE_INSTRUCTIONS` (~2819) constants take the new words; `STARTER_DESCRIPTION` is unchanged.

- [ ] **Step 2: Run them to verify they fail** — `cargo test -p vizdaw-mcp --test server` → FAIL on the three constants.

- [ ] **Step 3: Change the words and add the manual-check rows**

- [ ] **Step 4: Run** — `cargo test -p vizdaw-mcp --test server` then `cargo test -p core-control --test names`. Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p vizdaw-mcp -p vizdaw-app --all-targets -- -D warnings
git add crates/vizdaw-mcp crates/vizdaw-app docs/testing/manual-checks.md
git commit -m "docs(co-producer): words for note writing; manual checks for the gap slice"
```
