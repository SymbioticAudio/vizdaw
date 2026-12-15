# Co-Producer gap slice: design

Date: 2026-12-14. Branch `co-producer-gaps`, from `next` (d701e21d). Release 27.2.0.

Source of the gaps: the read-only audit at
`~/workspace/sdd-archive/co-producer-audit-2026-12-12/REPORT.md` (outside the
repo; its gap list is restated below, so the builder does not need it).
Parent design: `docs/superpowers/specs/2026-11-14-co-producer-design.md`.

## 1. Intent

Co-Producer is the app's built-in assistant, which reaches the song only
through registry commands on its own socket. Every change it proposes is
tried on a copy of the song, and the differences show on VizDAW's own
approval sheet. The composer says yes before anything that touches their
work lands.

The audit found that a large part of the app is out of its reach:

- About 50 change and remove commands exist in the registry, but no
  Co-Producer path reaches them, because each needs a hand-written preview
  branch and none was written ("cluster A").
- About 30 features have no command at all, or no read-back
  (H1–H10, M1–M12, L1–L8 below).

The owner's rule since 2026-12-12 is that every feature gets Co-Producer
commands. This slice closes the whole backlog at once (the owner chose
everything in one slice, 2026-12-13), and rebuilds the approval path so that
future features get Co-Producer support almost for free.

Release gate B2 is lifted (owner 2026-12-12). Co-Producer may write, move and
delete MIDI notes and controllers, under the approval rules in §5.3.

## 2. Goals

1. Every registry `change` or `remove` command is reachable by Co-Producer,
   with a preview. The only exceptions are commands on an explicit,
   reasoned exclusion list (§6). A test enforces this, so the next feature
   cannot slip through.
2. The preview and the real run use the same translation from command to
   model edits, so the approval sheet shows exactly what will happen.
3. One rule decides whether an item asks, from what changes and who owns it
   (§5). The cross-cutting safety rules that exist today keep working.
4. The new commands and read-backs for H1–H10, M1–M12 and L1–L8 (§7).
5. The composer can see at a glance which tracks are Co-Producer's (§8).

## 3. Non-goals

These stay excluded, as in the parent design and the audit's §1:

- Recording: `transport.record`, `record.*`, record arm.
- Commands that delete or overwrite files: `media.compact`,
  `region.reload_external`, `keys.*`, `file.close`, `file.save_as`.
- App-wide settings: `audio.set`, themes, layout,
  `plugins.new_channel_eq`, `plugins.install_multiq`, `plugins.default_eq`,
  and the Settings window panes (L6). The editing preferences (nudge
  amount, crossfade length) are covered instead by explicit parameters on
  the commands that use them.
- Per-user layout: Customize Transport Bar (L8).
- Co-Producer's own switch and the approval answer (`settings.co_producer`,
  `settings.co_producer_answer`).
- Clicking, dragging or typing into windows, plug-in editor windows, and
  listening to audio.
- `track.make_mine`. Only the composer takes a track over.
- Commands that act on "whatever is selected" or "at the playhead", in their
  selection forms (§5.4).

## 4. Anti-goals: failures even if it "works"

- An item that changes the composer's work lands without a yes.
- The approval sheet says one thing and the apply does another.
- A previously asking case stops asking, for example solo, silencing a bus
  the composer's tracks feed, or Undo of the composer's step.
- The track mark looks like an offline block or an automation lane.
- Vendor, DAW or brand names in repo or UI text
  (`crates/core-control/tests/names.rs`).

## 5. Approach and core design

### 5.1 Approaches considered (owner picked 1, 2026-12-14)

1. **One shared path for every command (chosen).** One lookup turns a
   Co-Producer command into model edits. Preview and apply both use it. The
   sheet reads the before/after difference, and one ownership rule decides
   whether each item asks.
   - Pro: about 80 commands share one path; new features plug in with one
     table entry.
   - Con: the first stretch rebuilds the path before gaps close.
2. **Command by command, as today.** One hand-written branch per command in
   `preview_items`.
   - Pro: fast start, nothing existing changes.
   - Con: about 80 more branches, each able to get the ask rule wrong.
3. **Shared path for new commands only.**
   - Con: two systems side by side, and the own-track rule built twice.

### 5.2 One translator

Today `core-ffi/src/co_producer.rs::preview_items` matches on the command id
and calls one of several translators: `chores::command_for`,
`mixer_chores::commands_for`, `creative::commands_for`, `fixes_command`,
`track_command`, `colour_command` and `loop_range_command`. The real run
reaches the same translators only for some groups (for example
`session.rs:4918` for chores).

New shape:

- **One table** maps every Co-Producer-reachable change or remove id to a
  translator `fn(&Document, &[(String, ArgValue)], &dyn PluginLookup) ->
  Result<Vec<core_model::command::Command>, VizError>`. The existing
  translators move behind it unchanged.
- **The preview** runs the translated commands on the history clone (as now,
  through `run`, which keeps `check_placement`). It then diffs with
  `diff::describe_with` and applies the ask rule (§5.3).
- **The real run** of a command on the Co-Producer socket executes the same
  translated commands. A test per table entry checks that the preview
  clone's document equals the document after the real run, from the same
  start.
- **`PREVIEWABLE` is derived from the table**, not hand-kept. The existing
  test that pins its members becomes a test that every registry command of
  class change or remove is either in the table or on the exclusion list
  (§6) with a reason string.
- `edit.undo`, `edit.redo` and `file.save` keep their own special handling.
  They are not model edits built from arguments.

### 5.3 The ask rule

An item on the sheet asks (`composers_work`) unless everything it changes
is Co-Producer's. Ownership comes from the existing flags:

- `Lane.co_producer`. A track Co-Producer made and the composer has not
  taken over (Make Mine) owns its regions, events, takes, drum rows and
  automation.
- `co_producer` on strips, buses, VCAs and groups.
- Song-wide things are always the composer's: sequences that existed before
  the request, the tempo and meter maps, markers, locators, the loop and
  punch ranges, song info, click settings, media pool items and
  destinations.

Things Co-Producer adds in the plan being previewed are "added" and never
ask, as today (§12 C3).

**Content on Co-Producer's own tracks (owner 2026-12-13, refined 2026-12-14,
answer "All edits; deleting asks"):**

- Co-Producer may add, move and change notes, controllers and audio blocks
  on its own tracks without a yes. That covers `midi.write_notes`,
  `midi.move_notes`, `midi.set_notes`, `midi.write_controller`,
  `region.move`, `region.set_gain`, `region.rename`, `region.set_fades`,
  `region.split`, the `modify.*_notes` family, takes and drum rows. All of
  it can be undone.
- Deleting asks, even on its own tracks: removing notes, controller points
  or blocks (`midi.delete_notes`, `region.delete`, `drum.remove_row`,
  `track.delete_take`, a `midi.write_controller` that replaces existing
  points), and deleting a track that has content. Deleting an empty own
  track does not ask, as today. `region.trim`, which hides audio but
  removes nothing, does not ask.
- Any note, controller or block change on a composer's track asks.

This replaces Ruling 3 ("every note change is the composer's work") for own
tracks. Plan 8b Ruling 2 (a removal is the composer's work) stays for
removals. The plan names each existing test whose expectation changes.

**Cross-cutting rules kept, now applied to the whole diff instead of inside
single branches:**

- Any solo change asks, whoever's strip it is (plan 8d).
- Muting, setting to −∞, or re-routing a Co-Producer bus that the
  composer's tracks feed asks (`cut_lines`, plan 8e 6c).
- Routing a track or send into a strip that is not Co-Producer's asks
  (`into_composers_strip`, 8d routing).
- A Built-in Synth sound change always asks: the sound is shared.
- Undo of Co-Producer's step needs no yes. Redo needs none only when all
  it does is add. Everything else asks (Ruling 7, P4).
- `file.save` always asks.
- A new bus with a send from the composer's strip, or a new group or VCA
  with `strips`, is a change (`effective_class`).
- Plug-in enable or disable (L3) always asks: it reloads plug-ins in every
  open project.

These rules live as named functions over (before, after, commands), each
with its existing tests carried over.

### 5.4 Explicit targets instead of selection and playhead

Commands that act on the selection or the playhead stay as they are for the
composer's menus and keys. For Co-Producer, each gets an explicit form that
names its targets: track (`seq`, `lane`), note range (`start`, `end`, optional
`pitches`), event ids, or a tick. The sheet then shows exactly what will
change, and the composer clicking around cannot change it before the yes.

The explicit forms:

- `modify.*` panel commands → the `*_notes` family (H9).
- `editors.nudge_*` → `midi.move_notes` and `region.move`.
- `region.fade_in_to_cursor` and `fade_out_from_cursor` → `region.set_fades`.
- `editors.insert_event` → `midi.write_notes` and `midi.write_controller`.

The selection forms go on the exclusion list, each pointing at its
replacement. The registry's `modify.again`, `modify.template` and
`modify.exact_mode` (panel memory) and `modify.select_by_rule` are excluded
too.

`selection.set` (M1) is added anyway, as class read. It only shows the
composer what Co-Producer is talking about, and no Co-Producer change
depends on it.

## 6. Exclusion list

A constant next to the table: id → reason. It starts with §3's ids, the
selection and playhead forms from §5.4, and `track.make_mine`. The
coverage test (§5.2) fails on any change or remove command that is in
neither.

## 7. Commands and read-backs

Names follow the registry style: `<group>.<verb>`, integer ids `seq`,
`lane`, `strip`, `event`, dB as text. Where a parameter list below is
partial, the builder completes it in the same style. All change and remove
commands go in the table.

**Cluster A becomes previewable through the table:**

- `file.project_settings`, `media.convert`, `media.relink`, `media.rename`
- `sequence.make_reference`
- `drum.add_row`, `drum.split_row`, `drum.remove_row`
- `region.normalize`, `region.remove_fades`, `region.crossfade`,
  `region.remove_crossfade`
- `lane.set_input`, `lane.set_monitor`, `lane.set_input_fx`, `lane.set_mpe`,
  `lane.track_synth`
- `destination.set_return_latency`, `destination.set_midi_mix` (H10),
  `destination.set_mpe`, `destination.add_midi`, `destination.edit_midi`
- `track.choose_take`, `track.rename_take`, `track.delete_take` (M8)
- `locator.set_0` to `locator.set_9` (locators, punch and overdub are
  window state, not song model: they get described previews per §12 C1,
  always ask, and take an explicit `tick`, not the playhead)

The selection and cursor forms are excluded (§5.4). `media.convert` writes
new files beside the originals; the builder checks that it overwrites
nothing, or else excludes it with that reason.

**High**

- **H1** `track.set_flags` (`seq`, `lane`, `mute`, `solo`), change. No
  `arm`. Solo asks per §5.3.
- **H2** Region edits:
  - `region.set_gain` (`event`, `gain_db`)
  - `region.rename` (`event`, `name`)
  - `region.move` (`event`, `tick`, optional `lane`)
  - `region.trim` (`event`, `start_frames`, `length_frames`)
  - `region.split` (`event`, `tick`)
  - `region.delete` (`event`), remove
  - `region.set_fades` (`event`, `fade_in_ms`, `fade_out_ms`)

  Read-back `state.get regions` (`seq`, optional `lane`): `event`, `name`,
  `media`, `tick`, `length`, `source_offset`, `gain_db`, fades, and the
  reference target for reference blocks (M4, M11).
- **H3** MIDI:
  - `midi.write_notes` (`seq`, `lane`, `notes` as `tick:pitch:length:velocity;…`)
  - `midi.delete_notes` (`seq`, `lane`, `start`, `end`, optional `pitches`), remove
  - `midi.move_notes` (`seq`, `lane`, `start`, `end`, `ticks`, optional `semitones`)
  - `midi.set_notes` (same range; optional `length`, `velocity`, `mute`, `channel`)
  - `midi.write_controller` (`seq`, `lane`, `kind` one of cc, bend,
    pressure or program, `number`, `points` as `tick:value;…`)

  `co_producer.midi_notes` gains `kinds` (notes, cc, bend, pressure,
  program) and per-event `channel`, `mute` and per-note values.
  `REFUSED_IN_26` is emptied: `file.import_midi` onto a new track is an add,
  onto an existing track a change; `track.duplicate` is an add.
- **H4** Sequences:
  - `sequence.new` (`name`, `template` one of empty, drum_kit or
    same_tracks, optional `from`), add
  - `sequence.duplicate` (`seq`), add
  - `sequence.rename` (`seq`, `name`)
  - `sequence.delete` (`seq`), remove; the preview lists references that go
    with it.
- **H5** Tempo, meter and markers:
  - `transport.set_tempo` (`seq`, `index`, `bpm`, optional `tick`, optional
    `shape`, so a point can be re-shaped without restating its bpm; this
    also fixes the automation slice's backlog item)
  - `transport.set_meter` (`seq`, `index`, `meter`)
  - `transport.remove_tempo` and `transport.remove_meter` (`seq`, `index`)
  - `marker.move` (`seq`, `index`, `tick`)

  Read-back: `tempo` (`tick`, `bpm`, `shape`) and `meter` (`tick`, `meter`)
  arrays on `state.get document` sequences.
- **H6** `mixer.rename_strip` (`strip`, `name`).
- **H7** `mixer.set_sidechain` (`slot`, `source` strip id or `none`).
  `slot_json` gains `sidechain` and `has_sidechain_input`.
- **H8** `strip_json` and `show_mixer` gain `instrument` (as `slot_json`),
  `free_outputs` and `solo_muted`.
- **H9** Modify, explicit targets:
  - `modify.move_notes` (note-target params, `ticks`)
  - `modify.length_notes` (`op` one of set, add, scale or legato, `amount`)
  - `modify.humanize_notes` (`timing_ticks`, `velocity`, `seed`)
  - `modify.thin_notes`
  - `groove` (offsets text) on `modify.quantize_notes`
  - `release`, `limit` and `compress` on `modify.velocity_notes`

  Note deletion is `midi.delete_notes`. `scale_time` and `trim_start` wait.
- **H10** `destination.set_midi_mix`, through the table.

**Medium**

- **M1** `selection.set` (`seq`, `lanes`, `start`, `end`, `events`), read.
- **M2** View-only commands become class read: `ui.view_arrange`,
  `ui.view_mix`, `editors.piano_roll|list|strip_chart|drum_grid|audio_editor`
  and their `_window` forms, `editors.close_detail`, `window.mixer`,
  `window.media_pool`, `window.song_notes`. New `sequence.show` (`seq`),
  read. Themes, panes and layout stay refused.
- **M3** `file.set_song_info` (the 13 optional text fields), change.
  `state.get project` gains `song_info`.
- **M4** `state.get document` gains, per sequence: the tempo and meter maps,
  `comment`, `key_slot`, and the punch range and locators. Per lane:
  `play_quantize` and `play_shift`. Regions come through `state.get
  regions` (H2), controllers through `midi_notes` (H3).
- **M5** `plugins.rescan` (`scope` all or new), class read: it changes no
  song. `co_producer.plugins` rows gain `status` and `blocklisted`.
- **M6** `media.remove` (`media`), remove; the preview lists the regions
  that use it. `media.users` (`media`), read.
- **M7** `lane.set_destination` (`seq`, `lane`, `destination` id or
  `none`), change. Input and monitor come through cluster A.
- **M8** Takes, through cluster A.
- **M9** `mixer.set_eq` accepts `plugin` = `none` to remove the EQ.
  `mixer.replace_insert` (`slot`, `plugin`) keeps the slot's position.
- **M10** `drum.rename_row`, `lane.set_play_quantize` (`seq`, `lane`,
  `grid`) and `lane.set_play_shift` (`seq`, `lane`, `ticks`). Rows also come
  through cluster A.
- **M11** `sequence.set_reference` (`event`, the sheet's parameters),
  `sequence.make_private_copy` (`event`), `sequence.flatten` (`event`) and
  `sequence.re_point` (`event`, `target`).
- **M12** `file.import_stems` (`path`), `file.import_dawproject` and
  `file.import_aaf` become class add; they never touch the open song.
  `file.open` and `file.open_copy` stay refused.

**Low**

- **L1** `transport.set_click` (`on`, `level_db`, `mode`), and
  `transport.set_overdub` and `transport.set_punch` (`start`, `end`).
- **L2** `locator.set` (`index`, `tick`) and `locator.clear` (`index`).
- **L3** `plugins.set_enabled` (`plugin`, `on`). It always asks (§5.3).
- **L4** Through cluster A.
- **L5** `surface.unlearn`, `surface.add` and `surface.remove` get
  described previews (§12 C1) and always ask, because they are the
  composer's hardware. `surface.learn` (it waits for hardware) and
  `surface.inject` stay out.
- **L6** Excluded (§3).
- **L7** `sequence.set_comment` (`seq`, `text`) and `sequence.set_key_slot`
  (`seq`, `slot` or `none`).
- **L8** Excluded (§3).

**Sheet wording.** `core-model/src/diff.rs` gains descriptions for
everything newly reachable: regions (gain, name, position, trim, fades,
split, deleted), track mute and solo, takes, sequences, tempo, meter and
marker entries, song info, drum rows, references, media items,
destinations, lane input, monitor, destination and play settings, click,
locators, surfaces and controller events (for example "8 controller points
added (CC 1)"). The style is the existing one: plain words, no ids.

## 8. Track mark (owner 2026-12-14: A + C1 + D)

For a track whose `Lane.co_producer` is true, and for a strip, bus or VCA
whose `co_producer` is true:

- **A. Header and strip.** An accent-coloured edge, 4 points wide, down the
  left of the track header. The existing small badge after the name becomes
  a label: the Co-Producer icon plus the text "Co-Producer" on an
  accent-filled pill. The mixer strip gets the same edge and label, also
  when the strip has its own colour. The colour bar keeps the strip's
  colour.
- **C1. Row wash.** The track's row, both header and arrange lane behind
  the blocks, gets a flat accent wash, with a 1-point accent line along its
  top and bottom.
  - No texture: diagonal hatching already means offline media.
  - The wash is faint enough that block colours read unchanged in every
    one of the six themes.
  - The track's automation lanes keep the plain background and carry only
    the left edge, so they still look like lanes (ghost blocks plus a
    line), not a second track.
- **D. Explanation.** Pointing at the label shows "Made by Co-Producer",
  then "Co-Producer can edit this track without asking; it asks before
  deleting anything. Choose Make Mine to take it over." The
  screen-reader label says the same (owner 2026-12-14).

All colours come from the theme's accent token. "Make Mine" clears the flag,
and with it the mark.

## 9. Constraints

- Naming rule (`crates/core-control/tests/names.rs`): no vendor, DAW or
  brand names in code, docs or UI text.
- `cargo fmt --check` passes before every push. CI runs macOS, Linux and
  Windows.
- Release gate B2 is lifted. `REFUSED_IN_26` is emptied, or removed if
  nothing else needs it.
- The parent design's approval sheet, tokens and one-time take
  (`co_producer_preview`, `co_producer_take`) stay as they are. Only how
  the items are built changes.
- Every existing Co-Producer test keeps passing. A changed expectation is
  allowed only where §5.3 deliberately changes the rule (Ruling 3 notes on
  own tracks), and the plan names each such test.
- Proptest regression files are never overwritten or deleted.

## 10. Testing

- Coverage: every change or remove registry command is in the table or on
  the exclusion list.
- Preview equals apply: for each table entry, from a fixture song, the
  preview clone's document equals the real run's document.
- The ask rule: one test per row of §5.3, including every kept
  cross-cutting rule and the own-track rules (adding, moving or changing
  notes, controllers or blocks on an own track passes; deleting them, or
  any change on a composer's track, asks).
- Read-backs: JSON shape tests for each new field and target.
- Track mark: GPUI tests that a Co-Producer lane paints the edge, the wash
  and the label; that its automation lanes paint only the edge; that a
  composer's lane paints none; and that Make Mine removes them. The
  accessibility label is checked by name.
- Manual checks for the owner in `docs/testing/manual-checks.md`: the mark
  in two themes, and one approval sheet each for regions, notes and
  sequences.

## 11. Left to the builder

- Where the table and the exclusion list live (the registry crate or
  core-ffi), and the translator signature details.
- Parameter details not fixed in §7, in registry style.
- Whether each new command maps onto an existing `core_model` command or
  needs a new one.
- Sheet wording within the existing style.
- The wash's exact alpha per theme, within "block colours read unchanged".
- Task order, with one exception: the shared path (§5.2–5.3) comes first,
  with all existing previews moved onto it and their tests green, before
  any new command.

## 12. Calls made after the builder check (controller's calls, for the owner to check)

- **C1. Commands that are not pure model edits get their own preview
  branch**, as `edit.undo` and `file.save` do. The branch describes the
  outcome in words, without running it, and always asks:
  - `media.convert`, `media.relink` and `file.project_settings` (these
    start background jobs that write files);
  - `region.normalize` (it measures audio outside the lock);
  - `plugins.set_enabled` (app-wide);
  - `surface.add`, `surface.remove` and `surface.unlearn` (hardware).

  `surface.learn` waits for a hardware message, so it goes on the
  exclusion list. These branches are listed by name, and the "preview
  equals apply" test skips only them.
- **C2. The real run keeps the app's per-command handlers.**
  `command_in` in `vizdaw-gpui/src/control/co_producer.rs` keeps doing the
  engine sync, the busy guards, the jobs and the "Co-Producer: " undo
  label. Each handler's model-edit part calls the table's translator, so
  the preview and the apply share it. The "preview equals apply" test runs
  where `command_in` is reachable (the vizdaw-gpui control tests). EQ
  arming (`bundled::arm`) stays on both sides.
- **C3. "Added" is measured per preview**, as today: against the song just
  before that plan runs. Something Co-Producer made in an earlier,
  already-approved step of the same request is judged by its owner flag,
  like everything else. No request-start snapshot is kept.
- **C4. Copies of the composer's material stay the composer's.**
  `track.duplicate` of a composer's track, `sequence.duplicate`,
  `sequence.new` with `same_tracks`, and `sequence.make_private_copy` copy
  the source's owner flags. They do not set `co_producer`, so later edits
  to the copy ask, and the copy has no mark.
  - Lanes and strips Co-Producer creates from nothing get
    `co_producer = true`, as now. That includes `file.import_midi` onto a
    new track.
  - Sequences carry no owner flag. Every sequence-level item (rename,
    delete, comment, key slot) asks. (`sequence.new` is an add, so it never
    shares a preview plan with these.)
- **C5. The class changes in M2, M5, M12 and L5 apply to Co-Producer only**,
  through `effective_class`. The registry class, and with it how vizctl and
  other control clients are admitted, stays as it is.
- **C6. Ruling 7 (Undo and Redo) stays exactly as it is.** The note rule in
  §5.3 does not change the Redo check.
