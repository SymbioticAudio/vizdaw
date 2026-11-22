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
