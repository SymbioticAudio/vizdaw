# GPUI spike (27.1.0 phase 0)

Throwaway. Plan: `docs/superpowers/plans/2026-11-20-gpui-spike.md`; spec §7 of
`docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md`.

Run: `cargo run --release` (from this folder). Tests: `cargo test`.

## Pin

`gpui = "=0.2.2"` from crates.io, with `runtime_shaders`.

- crates.io 0.2.2 has no AccessKit. The parent editor's main branch (checked
  2026-11-21) depends on `accesskit`, but there it inherits workspace
  dependencies from the whole editor repository. Screen readers moved to 27.2
  (owner, 2026-11-20), so the spike pins the published release and revisits
  main for 27.2.
- `runtime_shaders`: the default build compiles Metal shaders at build time and
  needs Xcode's separate Metal Toolchain download (`xcodebuild
  -downloadComponent MetalToolchain`). Runtime compilation avoids that for the
  spike; a release build should precompile (download the toolchain in CI).

## Findings

### Task 1 (shell, menus, text field, shortcuts)

- GPUI has no text-field widget. `src/text_input.rs` is GPUI's own
  `examples/input.rs` (Apache-2.0) adapted. Phase 2 needs a text-input
  component of its own (or a component crate) with IME, selection, undo.
- Actions bubble from a focused child to its ancestors' key contexts. A
  single-letter shortcut bound in `"Pane"` fires while the text field inside
  the pane has focus and eats the letter. Binding it in
  `"Pane && !TextInput"` fixes it (tests/shell.rs). Phase 2 rule: every
  unmodified-key shortcut (VizDAW's P, E, U, …) carries `!TextInput`.
- `secondary-` maps to ⌘ on macOS and Ctrl on Linux, so one binding table
  serves both.

### Task 4 (control channel)

- `core_control::Server` runs unchanged inside a GPUI app (`--control PATH`),
  pumped by a 50 ms `background_executor().timer` loop that updates the
  window. `vizctl tree`, `click ID`, `state windows` work against it
  (2026-11-21, Mac, screen locked: tree, two clicks → counter 2, unknown ID
  → `no_element`, 200 back-to-back `tree` calls all answered).
- GPUI has no accessibility tree, so the registry is our own: elements record
  their bounds from a zero-size `canvas` prepaint overlay. Phase 2 needs this
  for every control (a `Recorded` wrapper), and the same records can feed
  AccessKit later (27.2).
- Click by point (`click X Y`) is not done; GPUI 0.2.2 has no public API to
  inject a mouse event into a window except the test platform. Phase 2: route
  `ui.click {point}` through hit-testing the registry instead.

### Task 5 (accessibility, reported only; screen readers are 27.2)

- The pinned GPUI 0.2.2 exposes no accessibility tree. A macOS
  accessibility walk of the spike window (2026-11-21) found the menu bar
  (native `NSMenu`: app, Edit, Pane menus with their items) and nothing inside
  the window: no buttons, text field or meters. VoiceOver can therefore read
  the menus and the window title only. (Listening with VoiceOver itself is
  parked until the Mac screen is unlocked; it cannot read elements that are not
  in the tree.)
- What closing it takes (27.2): GPUI's main branch already depends on
  AccessKit. Either move the pin to a main-branch rev once AccessKit support
  lands in a release, or feed AccessKit ourselves from the same element records
  the control channel uses (`registry.rs`: role, label, bounds, enabled),
  through `accesskit_macos` / `accesskit_unix` adapters attached to the
  window's native handle.

### Task 6 (Linux: Ubuntu 26.04, KDE Plasma 6 on Wayland, AMD RX 580, 165 Hz)

Build:
- GPUI 0.2.2 pulls `xattr 0.2.3`, which no longer builds on Linux against the
  `libc` GPUI needs (`ENOATTR` gone). Patched locally (`patches/xattr`,
  ENOATTR = ENODATA on Linux). GPUI main may have moved on; check at the pin.
- GPUI 0.2.2's `X11Window::window_handle()` is `unimplemented!()` (panics).
  Main implements it. Back-ported as `patches/gpui-x11-window-handle.patch`;
  run `scripts/vendor-gpui.sh` before building. **Phase 2 must pin a GPUI
  main rev (or a release after 0.2.2) that has it.**
- All spike tests and `core-host`'s `editor_api` test pass on Linux.

Results (2026-11-21, launched into the owner's desktop session over SSH, no
screenshots; evidence from logs, `vizctl` and the X11 window tree):

| Check | Native Wayland | X11 (XWayland, `DISPLAY=:0`) |
|---|---|---|
| 3 control channel (tree, click, state, 200 calls) | pass | pass |
| 4 frames (64 meters + playhead) | only 2 frames drawn in 8 s (see below) | pass: ~165 fps, p50 6.06 ms, p99 6.37 ms, 0 % over budget |
| 1 CLAP editor embedded | not possible (CLAP has no embedded Wayland API) | pass: loopino and u-he Diva embed as a child X window of a GPUI window, which resizes to the editor (966×570, 1200×670); closing the main window with an editor open closes both, exit 0 |
| 5 menus | GPUI stores menus but shows none on Linux | same |

- ZamEQ2 (DPF) refuses to open its editor: it requires the host's CLAP
  `timer-support` extension (`hostTimer != nullptr`). **Phase 4: core-host
  must implement `timer-support` (and likely `posix-fd-support`) on Linux.**
- Native Wayland drew 2 frames then stopped (`request_animation_frame` waits
  for the compositor's frame callback). Possibly the window was not visible
  (KDE throttles hidden surfaces); not confirmed without looking. Since CLAP
  editors need X11 anyway, the Linux app runs GPUI under XWayland
  (`WAYLAND_DISPLAY` unset) for 27.1.0.
- Linux needs an in-window menu bar (phase 2).

### Mac checks (2026-11-21, screen unlocked, miniCauldron, 60 Hz display)

- Check 5: ⌘B and `b` bump with the pane focused; typing `bob` in the field
  inserts it (counter unchanged); ⌘A then `x` replaces; Tab returns focus.
- Check 1: Multi-Q CLAP and AUDelay AU open as child windows; moving the main
  window moves both; minimizing hides all three; Multi-Q's BYPASS responds;
  closing the main window closes all three, no crash; Quit exits cleanly.
- Check 4: `dropped` (interval > 25 ms) 0.08 % without editors, 0.08–0.42 %
  with both editors open plus 300 `vizctl tree` calls. The plan's 16.7 ms
  cutoff counts vsync jitter as misses (~50 %); see the report's note.
- AU editors print two `objc` duplicate-class warnings (CoreAudioKit vs
  CoreAudioAUUI) when the AU UI loads; harmless here, worth watching.
