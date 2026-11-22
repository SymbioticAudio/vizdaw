# GPUI Spike Report (27.1.0 phase 0)

Date: 2026-11-21. Plan: `docs/superpowers/plans/2026-11-20-gpui-spike.md`. Spec: `2026-11-20-cross-platform-27-1-design.md` §7. Code and detailed notes: `spikes/gpui-spike/` (README "Findings").

## Verdict: provisional GO

Every hard check that could be run passed, with one partial: on Linux (X11 through XWayland) checks 3 and 4 pass, and check 1 passes for embedding and closing but not for moving and minimizing with the main window (the editor is its own top-level window; see below). On macOS, check 3 passes. Mac checks 1 and 4 (and 5's keyboard part) were not run: the Mac's screen was locked for the whole session, so no window could take focus or present frames. Those runs are the last gate: if they pass, GO stands; if not, bring the Tauri fallback to the owner.

## Pin

`gpui = "=0.2.2"` (crates.io) with `runtime_shaders`, plus two local patches needed on Linux (below). **Phase 2 should pin a GPUI main revision instead**: main already has the X11 window-handle fix and AccessKit (27.2), and has split the platforms into `gpui_macos`, `gpui_linux`, `gpui_windows` crates.

## Results

| Check | macOS | Linux X11 (XWayland) | Linux native Wayland |
|---|---|---|---|
| 1 Plug-in editor in a window tied to the GPUI window | built (CLAP Multi-Q and AU AUDelay in an `addChildWindow` child); **not run** (screen locked) | **partial**: loopino and u-he Diva embed; closing the main window closes both, exit 0. Not done: move/minimize with the main window (no `WM_TRANSIENT_FOR`); knobs not tried (no eyes on screen) | not possible: CLAP has no embedded-Wayland API |
| 2 Screen reader (reported) | no accessibility tree in 0.2.2: only the native menus are visible to VoiceOver | — | — |
| 3 Control channel `tree` / `click` / `state` | **pass** (incl. `no_element`, 200 calls) | **pass** | **pass** |
| 4 64 meters + playhead at 60 fps | **not run** (screen locked) | **pass** (render-callback rate; on-screen presentation not seen): ~165 fps, p50 6.06 ms, p99 6.37 ms, 0 % over 16.7 ms | 2 frames then idle (frame callbacks; visibility unconfirmed) |
| 5 Text, menus, shortcuts | menus render natively; typing/shortcuts covered by headless tests, **not run live** | no menus shown (GPUI draws none on Linux) | same |

## What phase 2 must plan for

1. **Pin GPUI main** (X11 `window_handle` fix; `xattr` build break on Linux in 0.2.2). Release builds precompile Metal shaders (CI installs the Metal Toolchain).
2. **Text input component**: GPUI has none; the spike adapts GPUI's example. VizDAW needs a full one (IME, selection, undo, number fields).
3. **Shortcut contexts**: single-key shortcuts must carry `!TextInput`, or typing in a field triggers them (proved by test).
4. **Element registry**: GPUI has no accessibility tree, so every control records role, label and bounds while drawing (spike: zero-size `canvas` overlay). The spike hard-codes element paths and presses by label; phase 2 derives paths from the view tree and dispatches clicks through hit-testing so enabled state and layout changes are respected. Cap control calls handled per frame so a burst cannot stall drawing. The control channel uses it now; AccessKit can be fed from it for 27.2. Point clicks (`click X Y`) need hit-testing the registry.
5. **Linux menus**: an in-window menu bar.
6. **Linux plug-in editors**: one GPUI window per editor with the plug-in embedded through its X11 ID; the Linux app runs GPUI under XWayland (only XWayland inside a KDE Wayland session was tested, not a pure X11 session). The editor window needs `WM_TRANSIENT_FOR` set to the main window (through X11 directly; GPUI has no API) so it moves and minimizes with it, and an `on_window_should_close` handler that closes the editor before GPUI destroys its X11 window (otherwise the plug-in's next X call hits BadWindow and Xlib exits the process). On quit, close every editor before windows are torn down. CLAP X11 sizes are physical pixels: call `gui.set_scale` with the window's scale and convert to points. core-host needs CLAP `timer-support` (and likely `posix-fd-support`) on Linux; DPF-based plug-ins refuse to open without it.
7. **Mac plug-in editors**: child `NSWindow` via `addChildWindow:ordered:`; editors close before their parent (`on_window_should_close`).
8. **Launching for tests on macOS**: a shell-launched binary cannot take focus on macOS 14+; the dev loop needs an `.app` wrapper (`scripts/bundle-mac.sh`).

## Kept from the spike

- `core-host`: `clap::editor_api()` (Cocoa on macOS, X11 on Linux) and the X11 parent path (commit 909a0933). Everything under `spikes/` stays throwaway.

## Accessibility (27.2)

0.2.2 exposes nothing inside the window. Main depends on AccessKit; alternatively feed AccessKit from the element registry through `accesskit_macos` / `accesskit_unix`.
